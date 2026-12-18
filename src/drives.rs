use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Serialize, Deserialize, Clone)]
pub struct DriveInfo {
    pub path: String,
    pub device: String,
    pub label: String,
    pub fstype: String,
    pub size: String,
    pub mounted: bool,
    pub enabled: bool,
}

pub fn real_user_home() -> PathBuf {
    if let Ok(user) = std::env::var("SUDO_USER") {
        if !user.is_empty() && user != "root" {
            if let Ok(content) = fs::read_to_string("/etc/passwd") {
                for line in content.lines() {
                    let parts: Vec<&str> = line.split(':').collect();
                    if parts.len() >= 6 && parts[0] == user {
                        return PathBuf::from(parts[5]);
                    }
                }
            }
        }
    }
    if let Ok(pkexec_uid) = std::env::var("PKEXEC_UID") {
        if let Ok(content) = fs::read_to_string("/etc/passwd") {
            for line in content.lines() {
                let parts: Vec<&str> = line.split(':').collect();
                if parts.len() >= 6 && parts[2] == pkexec_uid {
                    return PathBuf::from(parts[5]);
                }
            }
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
}

pub fn get_config_dir() -> PathBuf {
    real_user_home().join(".config").join("marias-vfio-switch")
}

pub fn get_drive_config_path() -> PathBuf {
    get_config_dir().join("drive_settings.json")
}

pub fn load_saved_drive_config() -> Vec<DriveInfo> {
    let path = get_drive_config_path();
    if let Ok(content) = fs::read_to_string(path) {
        if let Ok(drives) = serde_json::from_str::<Vec<DriveInfo>>(&content) {
            return drives;
        }
        if let Ok(paths) = serde_json::from_str::<Vec<String>>(&content) {
            return paths.into_iter().map(|p| DriveInfo {
                path: p.clone(),
                device: String::new(),
                label: String::new(),
                fstype: String::new(),
                size: String::new(),
                mounted: true,
                enabled: true,
            }).collect();
        }
    }
    Vec::new()
}

pub fn save_drive_config_internal(json_str: &str) -> Result<String, String> {
    let path = get_drive_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let drives: Vec<DriveInfo> = serde_json::from_str(json_str).map_err(|e| format!("Invalid drive JSON: {}", e))?;
    let pretty = serde_json::to_string_pretty(&drives).map_err(|e| e.to_string())?;
    fs::write(&path, pretty).map_err(|e| e.to_string())?;
    Ok("Drive configuration saved.".to_string())
}

pub fn vfio_list_drives_internal() -> Vec<DriveInfo> {
    let mut map: std::collections::HashMap<String, DriveInfo> = std::collections::HashMap::new();

    let home = real_user_home().to_string_lossy().to_string();
    if !home.is_empty() {
        map.insert(home.clone(), DriveInfo {
            path: home.clone(),
            device: String::new(),
            label: "Home Directory".to_string(),
            fstype: String::new(),
            size: String::new(),
            mounted: true,
            enabled: true,
        });
    }

    if let Ok(output) = Command::new("lsblk")
        .args(["-rn", "-o", "NAME,LABEL,FSTYPE,SIZE,MOUNTPOINT"])
        .output()
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.is_empty() {
                    continue;
                }
                let name = parts[0].to_string();
                let mut mountpoint = String::new();
                let mut size = String::new();
                let mut fstype = String::new();
                let mut label = String::new();

                if parts.len() >= 5 {
                    mountpoint = parts[parts.len() - 1].to_string();
                    size = parts[parts.len() - 2].to_string();
                    fstype = parts[parts.len() - 3].to_string();
                    label = parts[1..parts.len()-3].join(" ");
                } else if parts.len() == 4 {
                    mountpoint = parts[3].to_string();
                    size = parts[2].to_string();
                    fstype = parts[1].to_string();
                } else if parts.len() == 3 {
                    size = parts[2].to_string();
                    fstype = parts[1].to_string();
                } else if parts.len() == 2 {
                    size = parts[1].to_string();
                }

                let is_system = mountpoint == "/"
                    || mountpoint.starts_with("/boot")
                    || mountpoint == "[SWAP]"
                    || fstype == "swap"
                    || name.starts_with("loop")
                    || name.starts_with("rom")
                    || (fstype.is_empty() && mountpoint.is_empty());

                if is_system {
                    continue;
                }

                let mounted = !mountpoint.is_empty() && mountpoint != "[SWAP]";
                let path = if mounted {
                    mountpoint.clone()
                } else {
                    format!("/dev/{}", name)
                };

                let device = format!("/dev/{}", name);

                map.insert(path.clone(), DriveInfo {
                    path,
                    device,
                    label,
                    fstype,
                    size,
                    mounted,
                    enabled: mounted,
                });
            }
        }
    }

    let saved = load_saved_drive_config();
    let mut drives: Vec<DriveInfo> = Vec::new();
    let mut saved_map: std::collections::HashMap<String, DriveInfo> = std::collections::HashMap::new();
    for s in saved {
        saved_map.insert(s.path.clone(), s);
    }

    for (path, mut info) in map {
        if let Some(sv) = saved_map.get(&path) {
            info.enabled = sv.enabled;
        }
        drives.push(info);
    }

    for (path, sv) in saved_map {
        if !drives.iter().any(|d| d.path == path) {
            drives.push(sv);
        }
    }

    drives.sort_by(|a, b| a.path.cmp(&b.path));
    drives
}

pub fn scan_drives() -> Vec<DriveInfo> {
    vfio_list_drives_internal()
}


pub fn mount_or_repair_drive(device: &str) -> Result<String, String> {
    let dev = if device.starts_with("/dev/") {
        device.to_string()
    } else {
        format!("/dev/{}", device)
    };

    let output = Command::new("udisksctl")
        .args(["mount", "-b", &dev])
        .output();

    let (success, stdout, stderr) = match output {
        Ok(out) => (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string()),
        Err(e) => (false, String::new(), e.to_string()),
    };

    if success {
        return Ok(format!("Successfully mounted {} via udisksctl: {}", dev, stdout.trim()));
    }

    let combined_err = format!("{}\n{}", stdout, stderr).to_lowercase();
    if combined_err.contains("dirty") || combined_err.contains("superblock") || combined_err.contains("ntfs") {
        let fix_out = Command::new("ntfsfix")
            .args(["-d", &dev])
            .output();
        let fix_msg = match fix_out {
            Ok(o) => {
                let out_s = String::from_utf8_lossy(&o.stdout);
                let err_s = String::from_utf8_lossy(&o.stderr);
                format!("ntfsfix output: {} {}", out_s, err_s)
            }
            Err(e) => format!("ntfsfix failed to execute: {}", e),
        };

        let retry_out = Command::new("udisksctl")
            .args(["mount", "-b", &dev])
            .output();
        match retry_out {
            Ok(o) if o.status.success() => {
                return Ok(format!("Successfully repaired (ntfsfix) and mounted {}. {}", dev, fix_msg));
            }
            Ok(o) => {
                let err_retry = String::from_utf8_lossy(&o.stderr);
                return Err(format!("NTFS repair (ntfsfix) attempted ({}), but retry mount failed: {}", fix_msg, err_retry));
            }
            Err(e) => {
                return Err(format!("NTFS repair attempted ({}), but retry mount execution failed: {}", fix_msg, e));
            }
        }
    }

    let mount_out = Command::new("mount")
        .arg(&dev)
        .output();
    match mount_out {
        Ok(o) if o.status.success() => {
            Ok(format!("Successfully mounted {} via mount command.", dev))
        }
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            Err(format!("Failed to mount {} (udisksctl & mount failed): {}", dev, err))
        }
        Err(e) => {
            Err(format!("Failed to execute mount for {}: {}", dev, e))
        }
    }
}

#[allow(dead_code)]
pub fn mount_drive_internal(device: &str) -> Result<String, String> {
    mount_or_repair_drive(device)
}

pub fn fix_and_mount_all_drives() -> Result<String, String> {
    let drives = scan_drives();
    let mut reports = Vec::new();
    let mut success_count = 0;
    let mut fail_count = 0;

    for d in drives {
        if d.mounted {
            reports.push(format!("[SKIP] Drive {} ({}) is already mounted.", d.device, d.path));
            continue;
        }
        if d.device.is_empty() {
            continue;
        }
        match mount_or_repair_drive(&d.device) {
            Ok(msg) => {
                success_count += 1;
                reports.push(format!("[SUCCESS] {}: {}", d.device, msg));
            }
            Err(e) => {
                fail_count += 1;
                reports.push(format!("[FAIL] {}: {}", d.device, e));
            }
        }
    }

    if reports.is_empty() {
        Ok("No unmounted user partitions found.".to_string())
    } else {
        Ok(format!("Fix & Mount Report (Success: {}, Failed: {}):\n{}", success_count, fail_count, reports.join("\n")))
    }
}

pub fn verify_drives_mounted() -> Result<(), String> {
    let drives = load_saved_drive_config();
    if drives.is_empty() {
        return Ok(());
    }

    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();

    for d in drives {
        if !d.enabled {
            continue;
        }
        let p = Path::new(&d.path);
        let exists = p.exists();
        let is_mounted = mounts.lines().any(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            parts.len() >= 2 && parts[1] == d.path
        });

        if !exists || !is_mounted {
            return Err(format!(
                "Shared drive '{}' (device: {}) is enabled in drive_settings.json but is not currently mounted or present! Please run Fix & Mount Drives first.",
                d.path, d.device
            ));
        }
    }
    Ok(())
}

