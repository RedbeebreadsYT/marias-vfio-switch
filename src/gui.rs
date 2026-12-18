use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{display_manager, drives, generator, iommu, pci, preflight, usb};

unsafe extern "C" {
    fn geteuid() -> u32;
}


#[derive(Serialize, Clone)]
pub struct GpuReport {
    pub pci_address: String,
    pub name: String,
    pub vendor_id: String,
    pub device_id: String,
    pub class: String,
    pub driver: String,
    pub iommu_group: String,
    pub siblings: Vec<String>,
}

#[derive(Serialize, Clone)]
pub struct PrelaunchItem {
    pub level: String,
    pub message: String,
}

#[derive(Serialize, Clone)]
pub struct SystemReport {
    pub iommu_count: usize,
    pub display_manager: String,
    pub gpus: Vec<GpuReport>,
    pub preflight_checks: Vec<PrelaunchItem>,
}

#[derive(Serialize, Clone)]
pub struct VmStatus {
    pub name: String,
    pub hooks_installed: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct GpuSettings {
    pub selected_pci_addresses: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct LogSettings {
    pub enabled: bool,
    pub dir_path: String,
}

#[derive(Serialize)]
struct SimpleResponse {
    ok: bool,
    message: String,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

fn real_user_home() -> PathBuf {
    // When elevated via pkexec/sudo, keep settings in the invoking user's home.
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

fn get_config_dir() -> PathBuf {
    real_user_home().join(".config").join("marias-vfio-switch")
}

fn get_gpu_config_path() -> PathBuf {
    get_config_dir().join("gpu_settings.json")
}

fn get_log_config_path() -> PathBuf {
    get_config_dir().join("log_settings.json")
}

pub fn load_saved_gpu_config() -> Option<GpuSettings> {
    let path = get_gpu_config_path();
    let content = fs::read_to_string(path).ok()?;
    if let Ok(settings) = serde_json::from_str::<GpuSettings>(&content) {
        return Some(settings);
    }
    // Backward compat: plain array of PCI addresses
    if let Ok(addrs) = serde_json::from_str::<Vec<String>>(&content) {
        return Some(GpuSettings {
            selected_pci_addresses: addrs,
        });
    }
    None
}

fn load_gpu_config_internal() -> Vec<String> {
    if let Some(settings) = load_saved_gpu_config() {
        if !settings.selected_pci_addresses.is_empty() {
            return settings.selected_pci_addresses;
        }
    }
    let mut selected = Vec::new();
    if let Ok(gpus) = pci::scan_gpus() {
        if let Some(first) = gpus.first() {
            selected.push(first.pci_address.clone());
        }
    }
    let _ = save_gpu_config_internal(selected.clone());
    selected
}

fn save_gpu_config_internal(selected_pci_addresses: Vec<String>) -> Result<(), String> {
    let path = get_gpu_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        chown_to_invoking_user(parent);
    }
    let settings = GpuSettings {
        selected_pci_addresses,
    };
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    chown_to_invoking_user(&path);
    Ok(())
}

fn load_log_config_internal() -> LogSettings {
    let path = get_log_config_path();
    if let Ok(content) = fs::read_to_string(path) {
        if let Ok(settings) = serde_json::from_str(&content) {
            return settings;
        }
    }
    LogSettings {
        enabled: false,
        dir_path: String::new(),
    }
}

fn chown_to_invoking_user(path: &Path) {
    // Best-effort: when running as root via pkexec/sudo, keep config files owned by the real user.
    let uid = std::env::var("PKEXEC_UID").ok().or_else(|| std::env::var("SUDO_UID").ok());
    let gid = std::env::var("SUDO_GID").ok().or_else(|| uid.clone());
    if let (Some(uid), Some(gid)) = (uid, gid) {
        if uid.parse::<u32>().is_ok() && gid.parse::<u32>().is_ok() {
            let _ = Command::new("chown").arg(format!("{}:{}", uid, gid)).arg(path).status();
        }
    }
}

fn save_log_config_internal(enabled: bool, dir_path: String) -> Result<String, String> {
    let path = get_log_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        chown_to_invoking_user(parent);
    }
    let settings = LogSettings { enabled, dir_path };
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    chown_to_invoking_user(&path);
    Ok("Log settings saved successfully.".to_string())
}

fn reset_defaults_internal() -> Result<String, String> {
    let mut messages: Vec<String> = Vec::new();

    // 1) Reset saved GPU/log preferences to defaults.
    let gpu_cfg = get_gpu_config_path();
    let log_cfg = get_log_config_path();
    if gpu_cfg.exists() {
        fs::remove_file(&gpu_cfg).map_err(|e| format!("Failed to remove {}: {}", gpu_cfg.display(), e))?;
        messages.push(format!("Removed {}", gpu_cfg.display()));
    } else {
        messages.push(format!("GPU settings already default ({})", gpu_cfg.display()));
    }
    if log_cfg.exists() {
        fs::remove_file(&log_cfg).map_err(|e| format!("Failed to remove {}: {}", log_cfg.display(), e))?;
        messages.push(format!("Removed {}", log_cfg.display()));
    } else {
        messages.push(format!("Log settings already default ({})", log_cfg.display()));
    }

    // 2) Regenerate clean default ./generated scripts from current hardware.
    let gpus = pci::scan_gpus().map_err(|e| format!("Failed to scan GPUs: {}", e))?;
    let default_gpus: Vec<String> = gpus.first().map(|g| vec![g.pci_address.clone()]).unwrap_or_default();
    generator::generate_files(&[], &gpus, &default_gpus)
        .map_err(|e| format!("Failed to regenerate default generated scripts: {}", e))?;
    messages.push("Regenerated clean default ./generated scripts (no USB devices selected, default GPU selection).".to_string());

    // 3) If hooks are installed under /etc/libvirt/hooks/qemu.d/, back them up and overwrite with clean defaults.
    let hooks_base = Path::new("/etc/libvirt/hooks/qemu.d");
    if hooks_base.exists() {
        let euid = unsafe { geteuid() };
        let mut hook_files: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = fs::read_dir(hooks_base) {
            for entry in entries.flatten() {
                let vm_dir = entry.path();
                if !vm_dir.is_dir() { continue; }
                let start = vm_dir.join("prepare/begin/start.sh");
                let revert = vm_dir.join("release/end/revert.sh");
                if start.exists() { hook_files.push(start); }
                if revert.exists() { hook_files.push(revert); }
            }
        }

        if !hook_files.is_empty() {
            if euid != 0 {
                return Err("Resetting installed libvirt hooks requires root. Launch the GUI with --gui (auto-elevates) or run as root.".to_string());
            }

            let gen_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join("generated");
            let default_start = fs::read(&gen_dir.join("start.sh"))
                .map_err(|e| format!("Failed to read generated default start.sh: {}", e))?;
            let default_revert = fs::read(&gen_dir.join("revert.sh"))
                .map_err(|e| format!("Failed to read generated default revert.sh: {}", e))?;

            for hook_path in &hook_files {
                // Backup existing hook file
                let backup = backup_file_to_backups(hook_path)?;
                let content = if hook_path.file_name().and_then(|s| s.to_str()) == Some("start.sh") {
                    &default_start
                } else {
                    &default_revert
                };
                if let Some(parent) = hook_path.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
                }
                fs::write(hook_path, content).map_err(|e| format!("Failed to write {}: {}", hook_path.display(), e))?;
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(hook_path).map_err(|e| e.to_string())?.permissions();
                perms.set_mode(0o755);
                fs::set_permissions(hook_path, perms).map_err(|e| e.to_string())?;
                messages.push(format!("Backed up and reset hook {} (backup: {})", hook_path.display(), backup.display()));
            }

            if selinux_is_enforcing() {
                let status = Command::new("chcon")
                    .args(["-R", "-t", "bin_t", "/etc/libvirt/hooks"])
                    .status();
                match status {
                    Ok(s) if s.success() => messages.push("Applied SELinux context: chcon -R -t bin_t /etc/libvirt/hooks".to_string()),
                    _ => return Err("Hooks were reset and backed up, but failed to apply chcon -R -t bin_t /etc/libvirt/hooks".to_string()),
                }
            }
        } else {
            messages.push("No installed hook files found under /etc/libvirt/hooks/qemu.d/.".to_string());
        }
    } else {
        messages.push("No /etc/libvirt/hooks/qemu.d/ directory found; skipped hook reset.".to_string());
    }

    Ok(messages.join("\n"))
}

fn normalize_version_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('v').trim_start_matches('V').to_string()
}

fn parse_version_nums(tag: &str) -> Option<Vec<u64>> {
    let norm = normalize_version_tag(tag);
    if norm.is_empty() {
        return None;
    }
    let mut nums = Vec::new();
    for part in norm.split(|c: char| !c.is_ascii_digit()) {
        if part.is_empty() {
            continue;
        }
        if let Ok(n) = part.parse::<u64>() {
            nums.push(n);
        }
    }
    if nums.is_empty() { None } else { Some(nums) }
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    if let (Some(l), Some(c)) = (parse_version_nums(latest), parse_version_nums(current)) {
        let max_len = l.len().max(c.len());
        for i in 0..max_len {
            let lv = *l.get(i).unwrap_or(&0);
            let cv = *c.get(i).unwrap_or(&0);
            if lv > cv { return true; }
            if lv < cv { return false; }
        }
        return false;
    }
    // Fallback: string compare on normalized tags.
    let l = normalize_version_tag(latest).to_lowercase();
    let c = normalize_version_tag(current).to_lowercase();
    !l.is_empty() && l != c
}

fn check_updates_internal() -> String {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let current_display = format!("v{}", current);
    let url = "https://api.github.com/repos/RedbeebreadsYT/marias-vfio-switch/releases/latest";
    let releases_url = "https://github.com/RedbeebreadsYT/marias-vfio-switch/releases";

    let output = Command::new("curl")
        .args(["-sL", "-H", "User-Agent: marias-vfio-switch", "-H", "Accept: application/vnd.github+json", url])
        .output();

    let output = match output {
        Ok(o) => o,
        Err(e) => {
            return format!("Could not check for updates (curl unavailable: {}). Current: {}.", e, current_display);
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            return format!("Could not check for updates (offline or GitHub unavailable). Current: {}.", current_display);
        }
        return format!("Could not check for updates ({}). Current: {}.", stderr, current_display);
    }

    let body = String::from_utf8_lossy(&output.stdout).to_string();
    if body.trim().is_empty() {
        return format!("Could not check for updates (empty response). Current: {}.", current_display);
    }

    let parsed: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(_) => {
            // Common case: no releases published yet or API error payload.
            if body.contains("\"message\"") && body.to_lowercase().contains("not found") {
                return format!("No published release found yet. Current: {} — {}", current_display, releases_url);
            }
            return format!("Could not check for updates (unexpected response). Current: {}.", current_display);
        }
    };

    if let Some(msg) = parsed.get("message").and_then(|v| v.as_str()) {
        let lower = msg.to_lowercase();
        if lower.contains("not found") {
            return format!("No published release found yet. Current: {} — {}", current_display, releases_url);
        }
        if !lower.is_empty() {
            return format!("Could not check for updates (GitHub: {}). Current: {}.", msg, current_display);
        }
    }

    let latest_tag = parsed
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if latest_tag.is_empty() {
        return format!("No published release found yet. Current: {} — {}", current_display, releases_url);
    }

    if normalize_version_tag(&latest_tag) == normalize_version_tag(&current) {
        return format!("Up to date ({}).", current_display);
    }

    if is_newer_version(&latest_tag, &current) {
        return format!("Update available: {} (current {}). Visit {}", latest_tag, current_display, releases_url);
    }

    // Latest tag exists but isn't numerically newer than local version.
    format!("Up to date ({}; latest release tag: {}).", current_display, latest_tag)
}

fn flush_logs_internal(dir_path: String, content: String, overwrite: bool) -> Result<String, String> {
    if dir_path.trim().is_empty() {
        return Err("Log directory path is empty.".to_string());
    }
    let dir = Path::new(&dir_path);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let log_file = dir.join("marias-vfio-switch.log");
    if overwrite {
        fs::write(&log_file, &content).map_err(|e| e.to_string())?;
    } else {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_file)
            .map_err(|e| e.to_string())?;
        file.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(format!("Logs flushed to {:?}", log_file))
}

fn get_system_report_internal() -> SystemReport {
    let iommu_count = iommu::count_iommu_groups().unwrap_or(0);
    let display_manager = display_manager::detect_display_manager()
        .unwrap_or_else(|| "None detected / systemd inactive".to_string());

    let mut gpus_report = Vec::new();
    if let Ok(gpus) = pci::scan_gpus() {
        for gpu in gpus {
            gpus_report.push(GpuReport {
                pci_address: gpu.pci_address,
                name: gpu.name,
                vendor_id: gpu.vendor_id,
                device_id: gpu.device_id,
                class: gpu.class,
                driver: gpu.driver.unwrap_or_else(|| "none".to_string()),
                iommu_group: gpu.iommu_group.unwrap_or_else(|| "none".to_string()),
                siblings: gpu.siblings,
            });
        }
    }

    let mut preflight_checks = Vec::new();
    match pci::scan_gpus() {
        Ok(gpus) => {
            if gpus.is_empty() {
                preflight_checks.push(PrelaunchItem {
                    level: "WARN".to_string(),
                    message: "No GPUs detected for IOMMU group preflight check.".to_string(),
                });
            } else {
                for gpu in &gpus {
                    let group = gpu.iommu_group.as_deref().unwrap_or("unknown");
                    let mut has_other = false;
                    let mut other_devices = Vec::new();
                    if let Some(group_name) = &gpu.iommu_group {
                        let path = Path::new("/sys/kernel/iommu_groups")
                            .join(group_name)
                            .join("devices");
                        if let Ok(entries) = fs::read_dir(&path) {
                            for entry in entries.flatten() {
                                let dev = entry.file_name().to_string_lossy().into_owned();
                                let class_p =
                                    Path::new("/sys/bus/pci/devices").join(&dev).join("class");
                                let class_s = fs::read_to_string(&class_p)
                                    .unwrap_or_default()
                                    .trim()
                                    .to_lowercase();
                                let is_display =
                                    class_s.starts_with("0x03") || class_s.starts_with("3");
                                let is_audio =
                                    class_s == "0x040300" || class_s == "040300";
                                if !is_display && !is_audio {
                                    has_other = true;
                                    other_devices.push(dev);
                                }
                            }
                        }
                    }
                    if has_other {
                        preflight_checks.push(PrelaunchItem {
                            level: "WARN".to_string(),
                            message: format!(
                                "GPU {} (group {}) shares group with non-GPU/audio: {}",
                                gpu.pci_address,
                                group,
                                other_devices.join(", ")
                            ),
                        });
                    } else {
                        preflight_checks.push(PrelaunchItem {
                            level: "PASS".to_string(),
                            message: format!(
                                "GPU {} (group {}) is isolated or only shared with audio.",
                                gpu.pci_address, group
                            ),
                        });
                    }
                }
            }
        }
        Err(e) => preflight_checks.push(PrelaunchItem {
            level: "FAIL".to_string(),
            message: format!("Could not scan GPUs: {}", e),
        }),
    }

    let modinfo_out = Command::new("modinfo").arg("vfio-pci").output();
    match modinfo_out {
        Ok(out) if out.status.success() => preflight_checks.push(PrelaunchItem {
            level: "PASS".to_string(),
            message: "Kernel module 'vfio-pci' is available.".to_string(),
        }),
        _ => preflight_checks.push(PrelaunchItem {
            level: "FAIL".to_string(),
            message: "Kernel module 'vfio-pci' is not available.".to_string(),
        }),
    }

    let virtqemud = Command::new("systemctl")
        .args(["is-active", "--quiet", "virtqemud"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let libvirtd = Command::new("systemctl")
        .args(["is-active", "--quiet", "libvirtd"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if virtqemud || libvirtd {
        preflight_checks.push(PrelaunchItem {
            level: "PASS".to_string(),
            message: format!(
                "Virtualization daemon active ({}).",
                if virtqemud { "virtqemud" } else { "libvirtd" }
            ),
        });
    } else {
        preflight_checks.push(PrelaunchItem {
            level: "WARN".to_string(),
            message: "Neither virtqemud nor libvirtd is active.".to_string(),
        });
    }

    if let Ok(out) = Command::new("getenforce").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let level = if s.eq_ignore_ascii_case("Enforcing") {
                "PASS"
            } else {
                "WARN"
            };
            preflight_checks.push(PrelaunchItem {
                level: level.to_string(),
                message: format!("SELinux status: {}", s),
            });
        }
    }

    let (nested_level, nested_msg) = preflight::nested_virtualization_preflight_message();
    preflight_checks.push(PrelaunchItem {
        level: nested_level,
        message: nested_msg,
    });

    SystemReport {
        iommu_count,
        display_manager,
        gpus: gpus_report,
        preflight_checks,
    }
}

fn get_usb_devices_internal() -> Vec<usb::UsbDevice> {
    usb::scan_usb_devices().unwrap_or_default()
}

fn get_vms_internal() -> Vec<VmStatus> {
    let mut vms = Vec::new();
    if let Ok(output) = Command::new("virsh")
        .args(["--connect", "qemu:///system", "list", "--all", "--name"])
        .output()
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let name = line.trim().to_string();
                if !name.is_empty() {
                    let hooks_path = Path::new("/etc/libvirt/hooks/qemu.d").join(&name);
                    let start_script = hooks_path.join("prepare/begin/start.sh");
                    let revert_script = hooks_path.join("release/end/revert.sh");
                    let hooks_installed = fs::metadata(&start_script).is_ok()
                        && fs::metadata(&revert_script).is_ok();
                    vms.push(VmStatus {
                        name,
                        hooks_installed,
                    });
                }
            }
        }
    }
    vms
}

fn generate_configs_internal(
    selected_indices: Vec<usize>,
    selected_gpu_addresses: Vec<String>,
) -> Result<String, String> {
    let usb_devs = usb::scan_usb_devices().map_err(|e| e.to_string())?;
    let gpus = pci::scan_gpus().map_err(|e| e.to_string())?;

    let mut selected_usb = Vec::new();
    for idx in selected_indices {
        if idx < usb_devs.len() {
            selected_usb.push(usb_devs[idx].clone());
        }
    }

    let effective_gpu_addresses = if selected_gpu_addresses.is_empty() {
        gpus.iter().map(|g| g.pci_address.clone()).collect()
    } else {
        selected_gpu_addresses
    };

    generator::generate_files(&selected_usb, &gpus, &effective_gpu_addresses)
        .map_err(|e| e.to_string())?;
    Ok("Successfully generated VFIO configs in ./generated/".to_string())
}

fn run_pkexec_self(args: &[&str]) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let euid = unsafe { geteuid() };
    if euid == 0 {
        let status = Command::new(&exe)
            .args(args)
            .status()
            .map_err(|e| e.to_string())?;
        return if status.success() {
            Ok(format!("ok: {}", status))
        } else {
            Err(format!("command failed with status: {}", status))
        };
    }
    let status = Command::new("pkexec")
        .arg(&exe)
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(format!("ok: {}", status))
    } else {
        Err(format!("pkexec failed with status: {}", status))
    }
}

fn install_for_vm_internal(vm_name: String) -> Result<String, String> {
    if vm_name.trim().is_empty() {
        return Err("Please select a target VM first.".to_string());
    }
    run_pkexec_self(&["--install", &vm_name])?;
    Ok(format!(
        "Successfully installed hooks & attached devices for VM: {}",
        vm_name
    ))
}

fn uninstall_for_vm_internal(vm_name: String) -> Result<String, String> {
    if vm_name.trim().is_empty() {
        return Err("Please select a target VM first.".to_string());
    }
    run_pkexec_self(&["--uninstall", &vm_name])?;
    Ok(format!(
        "Successfully uninstalled hooks and restored VM: {}",
        vm_name
    ))
}

fn launch_vm_internal(vm_name: String) -> Result<String, String> {
    if vm_name.trim().is_empty() {
        return Err("Please select a target VM first.".to_string());
    }
    run_pkexec_self(&["--launch", &vm_name])?;
    Ok(format!("Successfully launched bare-metal VM: {}", vm_name))
}

fn list_editable_files_internal(vm_name: String) -> Vec<serde_json::Value> {
    let mut items: Vec<serde_json::Value> = Vec::new();
    let gen_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join("generated");
    let generated = [
        ("generated/start.sh", gen_dir.join("start.sh")),
        ("generated/revert.sh", gen_dir.join("revert.sh")),
        ("generated/libvirt-pci.xml", gen_dir.join("libvirt-pci.xml")),
        ("generated/libvirt-usb.xml", gen_dir.join("libvirt-usb.xml")),
    ];
    for (label, p) in generated {
        items.push(serde_json::json!({
            "label": label,
            "path": p.to_string_lossy().to_string(),
            "kind": "generated"
        }));
    }

    let vm = vm_name.trim().to_string();
    if !vm.is_empty() {
        let base = Path::new("/etc/libvirt/hooks/qemu.d").join(&vm);
        let hooks = [
            ("hooks/start.sh (prepare/begin)", base.join("prepare/begin/start.sh")),
            ("hooks/revert.sh (release/end)", base.join("release/end/revert.sh")),
        ];
        for (label, p) in hooks {
            items.push(serde_json::json!({
                "label": format!("{} [{}]", label, vm),
                "path": p.to_string_lossy().to_string(),
                "kind": "hook"
            }));
        }
    } else {
        // Show installed hook files for discovered VMs as convenience.
        if let Ok(entries) = fs::read_dir("/etc/libvirt/hooks/qemu.d") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.is_empty() { continue; }
                let base = entry.path();
                let start = base.join("prepare/begin/start.sh");
                let revert = base.join("release/end/revert.sh");
                if start.exists() {
                    items.push(serde_json::json!({
                        "label": format!("hooks/start.sh (prepare/begin) [{}]", name),
                        "path": start.to_string_lossy().to_string(),
                        "kind": "hook"
                    }));
                }
                if revert.exists() {
                    items.push(serde_json::json!({
                        "label": format!("hooks/revert.sh (release/end) [{}]", name),
                        "path": revert.to_string_lossy().to_string(),
                        "kind": "hook"
                    }));
                }
            }
        }
    }
    items
}

fn read_text_file_internal(path: String) -> Result<String, String> {
    let p = PathBuf::from(path.trim());
    if p.as_os_str().is_empty() {
        return Err("Path is empty.".to_string());
    }
    fs::read_to_string(&p).map_err(|e| format!("Failed to read {}: {}", p.display(), e))
}

fn is_hook_path(path: &Path) -> bool {
    path.starts_with("/etc/libvirt/hooks")
}

fn selinux_is_enforcing() -> bool {
    if let Ok(out) = Command::new("getenforce").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return s.eq_ignore_ascii_case("Enforcing");
        }
    }
    if let Ok(content) = fs::read_to_string("/sys/fs/selinux/enforce") {
        return content.trim() == "1";
    }
    false
}

fn backup_file_to_backups(src: &Path) -> Result<PathBuf, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let backup_dir = PathBuf::from("/var/lib/marias-vfio-switch/backups").join(format!("edit-{}", ts));
    fs::create_dir_all(&backup_dir).map_err(|e| format!("Failed to create backup dir {}: {}", backup_dir.display(), e))?;
    // Preserve a safe filename
    let name = src
        .to_string_lossy()
        .replace('/', "_")
        .trim_start_matches('_')
        .to_string();
    let dest = backup_dir.join(if name.is_empty() { "file.bak".to_string() } else { name });
    fs::copy(src, &dest).map_err(|e| format!("Failed to backup {}: {}", src.display(), e))?;
    Ok(dest)
}

fn write_text_file_internal(path: String, content: String) -> Result<String, String> {
    let p = PathBuf::from(path.trim());
    if p.as_os_str().is_empty() {
        return Err("Path is empty.".to_string());
    }

    let hook = is_hook_path(&p);
    if hook {
        // Need root for /etc/libvirt/hooks writes; but we are expected to run elevated for GUI.
        // Still provide a clear error.
        let euid = unsafe { geteuid() };
        if euid != 0 {
            return Err("Writing /etc/libvirt/hooks files requires root. Launch the GUI with --gui (auto-elevates) or run as root.".to_string());
        }
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
        }
        if p.exists() {
            let backup = backup_file_to_backups(&p)?;
            // backup created
            fs::write(&p, content.as_bytes()).map_err(|e| format!("Failed to write {}: {}", p.display(), e))?;
            // Hook files must be executable.
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&p).map_err(|e| e.to_string())?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&p, perms).map_err(|e| e.to_string())?;
            if selinux_is_enforcing() {
                let status = Command::new("chcon")
                    .args(["-R", "-t", "bin_t", "/etc/libvirt/hooks"])
                    .status();
                match status {
                    Ok(s) if s.success() => {}
                    _ => return Err(format!("File saved and backup created at {}, but failed to apply chcon -R -t bin_t /etc/libvirt/hooks", backup.display())),
                }
            }
            return Ok(format!("Saved {} (backup: {})", p.display(), backup.display()));
        } else {
            // New hook file (rare) - no backup, but still write safely.
            fs::write(&p, content.as_bytes()).map_err(|e| format!("Failed to write {}: {}", p.display(), e))?;
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&p).map_err(|e| e.to_string())?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&p, perms).map_err(|e| e.to_string())?;
            if selinux_is_enforcing() {
                let _ = Command::new("chcon")
                    .args(["-R", "-t", "bin_t", "/etc/libvirt/hooks"])
                    .status();
            }
            return Ok(format!("Saved {} (new file)", p.display()));
        }
    }

    // Non-hook files (generated/* etc.)
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    fs::write(&p, content.as_bytes()).map_err(|e| format!("Failed to write {}: {}", p.display(), e))?;
    Ok(format!("Saved {}", p.display()))
}


/* ---------- C FFI bridge for Qt (C++) ---------- */

fn to_c_string(s: String) -> *mut c_char {
    CString::new(s).unwrap_or_else(|_| CString::new("invalid utf-8").unwrap()).into_raw()
}

fn json_ok_message(message: String) -> *mut c_char {
    let payload = serde_json::to_string(&SimpleResponse { ok: true, message })
        .unwrap_or_else(|_| "{\"ok\":true}".to_string());
    to_c_string(payload)
}

fn json_error(message: String) -> *mut c_char {
    let payload = serde_json::to_string(&ErrorResponse { error: message })
        .unwrap_or_else(|_| "{\"error\":\"unknown error\"}".to_string());
    to_c_string(payload)
}

fn cstr_to_string(ptr: *const c_char) -> Result<String, String> {
    if ptr.is_null() {
        return Err("null string pointer".to_string());
    }
    let c = unsafe { CStr::from_ptr(ptr) };
    c.to_str().map(|s| s.to_string()).map_err(|e| e.to_string())
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_free_string(ptr: *const c_char) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(ptr as *mut c_char));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_get_system_report_json() -> *mut c_char {
    let report = get_system_report_internal();
    let json = serde_json::to_string(&report).unwrap_or_else(|e| format!("{{\"error\":\"{}\"}}", e));
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_get_usb_devices_json() -> *mut c_char {
    let devices = get_usb_devices_internal();
    let json = serde_json::to_string(&devices).unwrap_or_else(|e| format!("{{\"error\":\"{}\"}}", e));
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_get_vms_json() -> *mut c_char {
    let vms = get_vms_internal();
    let json = serde_json::to_string(&vms).unwrap_or_else(|e| format!("{{\"error\":\"{}\"}}", e));
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_load_gpu_config_json() -> *mut c_char {
    let addrs = load_gpu_config_internal();
    let json = serde_json::to_string(&addrs).unwrap_or_else(|_| "[]".to_string());
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_save_gpu_config_json(selected_json: *const c_char) -> *mut c_char {
    let raw = match cstr_to_string(selected_json) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let selected: Vec<String> = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => return json_error(format!("Invalid GPU config JSON: {}", e)),
    };
    match save_gpu_config_internal(selected) {
        Ok(()) => json_ok_message("GPU selection saved.".to_string()),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_generate_configs(
    usb_indices_json: *const c_char,
    gpu_addresses_json: *const c_char,
) -> *mut c_char {
    let usb_raw = match cstr_to_string(usb_indices_json) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let gpu_raw = match cstr_to_string(gpu_addresses_json) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let usb_indices: Vec<usize> = match serde_json::from_str(&usb_raw) {
        Ok(v) => v,
        Err(e) => return json_error(format!("Invalid USB indices JSON: {}", e)),
    };
    let gpu_addresses: Vec<String> = match serde_json::from_str(&gpu_raw) {
        Ok(v) => v,
        Err(e) => return json_error(format!("Invalid GPU addresses JSON: {}", e)),
    };
    match generate_configs_internal(usb_indices, gpu_addresses) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_install_vm(vm_name: *const c_char) -> *mut c_char {
    let vm = match cstr_to_string(vm_name) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match install_for_vm_internal(vm) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_uninstall_vm(vm_name: *const c_char) -> *mut c_char {
    let vm = match cstr_to_string(vm_name) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match uninstall_for_vm_internal(vm) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_launch_vm(vm_name: *const c_char) -> *mut c_char {
    let vm = match cstr_to_string(vm_name) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match launch_vm_internal(vm) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_load_log_config_json() -> *mut c_char {
    let cfg = load_log_config_internal();
    let json = serde_json::to_string(&cfg).unwrap_or_else(|_| "{\"enabled\":false,\"dir_path\":\"\"}".to_string());
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_save_log_config(dir: *const c_char, enabled: i32) -> *mut c_char {
    let dir_path = match cstr_to_string(dir) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match save_log_config_internal(enabled != 0, dir_path) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_flush_logs(dir: *const c_char, content: *const c_char, overwrite: i32) -> *mut c_char {
    let dir_path = match cstr_to_string(dir) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let content_str = match cstr_to_string(content) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match flush_logs_internal(dir_path, content_str, overwrite != 0) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_list_editable_files_json(vm_name: *const c_char) -> *mut c_char {
    let vm = match cstr_to_string(vm_name) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let items = list_editable_files_internal(vm);
    let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string());
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_read_text_file(path: *const c_char) -> *mut c_char {
    let p = match cstr_to_string(path) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match read_text_file_internal(p) {
        Ok(content) => to_c_string(content),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_write_text_file(path: *const c_char, content: *const c_char) -> *mut c_char {
    let p = match cstr_to_string(path) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let c = match cstr_to_string(content) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match write_text_file_internal(p, c) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

/* ---------- Simplified FFI endpoints requested by GUI/editor ---------- */

fn vfio_list_editable_files_internal() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Always include generated files (./generated/...)
    out.push("./generated/start.sh".to_string());
    out.push("./generated/revert.sh".to_string());
    out.push("./generated/libvirt-pci.xml".to_string());
    out.push("./generated/libvirt-usb.xml".to_string());

    // Existing hook files for any VM under /etc/libvirt/hooks/qemu.d/<vm>/...
    let base = Path::new("/etc/libvirt/hooks/qemu.d");
    if let Ok(entries) = fs::read_dir(base) {
        let mut vms: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_dir() {
                    Some(e.file_name().to_string_lossy().to_string())
                } else {
                    None
                }
            })
            .collect();
        vms.sort();
        for vm in vms {
            let start = base.join(&vm).join("prepare/begin/start.sh");
            let revert = base.join(&vm).join("release/end/revert.sh");
            if start.exists() {
                out.push(start.to_string_lossy().to_string());
            }
            if revert.exists() {
                out.push(revert.to_string_lossy().to_string());
            }
        }
    }
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_list_editable_files() -> *mut c_char {
    let items = vfio_list_editable_files_internal();
    to_c_string(items.join("\n"))
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_load_file(path: *const c_char) -> *mut c_char {
    let p = match cstr_to_string(path) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match read_text_file_internal(p) {
        Ok(content) => to_c_string(content),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_save_file(path: *const c_char, content: *const c_char) -> *mut c_char {
    let p = match cstr_to_string(path) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    let c = match cstr_to_string(content) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match write_text_file_internal(p, c) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[derive(Serialize)]
struct NestedVirtResponse {
    supported: bool,
    enabled: bool,
    module: Option<String>,
    conf_path: String,
    message: String,
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_get_nested_virtualization_status_json() -> *mut c_char {
    let st = preflight::get_nested_virtualization_status();
    let (level, msg) = preflight::nested_virtualization_preflight_message();
    let resp = NestedVirtResponse {
        supported: st.supported,
        enabled: st.enabled,
        module: st.module,
        conf_path: "/etc/modprobe.d/kvm-nested.conf".to_string(),
        message: format!("[{}] {}", level, msg),
    };
    let json = serde_json::to_string(&resp).unwrap_or_else(|e| format!("{{\"error\":\"{}\"}}", e));
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_set_nested_virtualization(enabled: i32) -> *mut c_char {
    let euid = unsafe { geteuid() };
    if euid != 0 {
        return json_error(
            "Changing nested virtualization requires root. Launch the GUI with --gui (auto-elevates) or run as root.".to_string(),
        );
    }
    match preflight::set_nested_virtualization(enabled != 0) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_check_updates() -> *mut c_char {
    to_c_string(check_updates_internal())
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_reset_defaults() -> *mut c_char {
    match reset_defaults_internal() {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

unsafe extern "C" {
    fn marias_gui_run() -> i32;
}

pub fn run_gui() {
    let rc = unsafe { marias_gui_run() };
    if rc != 0 {
        eprintln!("GUI exited with status code {}", rc);
        std::process::exit(rc);
    }
}

// Used by CLI path in main.rs for non-interactive generation flows.
pub fn load_gpu_config() -> Vec<String> {
    load_gpu_config_internal()
}

pub fn save_gpu_config(selected_pci_addresses: Vec<String>) -> Result<(), String> {
    save_gpu_config_internal(selected_pci_addresses)
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_list_drives() -> *mut c_char {
    let list = drives::scan_drives();
    let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string());
    to_c_string(json)
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_save_drive_config(json: *const c_char) -> *mut c_char {
    let raw = match cstr_to_string(json) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match drives::save_drive_config_internal(&raw) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_mount_drive(device: *const c_char) -> *mut c_char {
    let dev = match cstr_to_string(device) {
        Ok(s) => s,
        Err(e) => return json_error(e),
    };
    match drives::mount_or_repair_drive(&dev) {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn vfio_fix_and_mount_drives() -> *mut c_char {
    match drives::fix_and_mount_all_drives() {
        Ok(msg) => json_ok_message(msg),
        Err(e) => json_error(e),
    }
}
