use serde::{Serialize, Deserialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use crate::{iommu, pci, display_manager, usb, generator};

#[derive(Serialize, Clone)]
pub struct GpuReport {
    pub pci_address: String,
    pub vendor_id: String,
    pub device_id: String,
    pub class: String,
    pub driver: String,
    pub iommu_group: String,
    pub siblings: Vec<String>,
}

#[derive(Serialize, Clone)]
pub struct PreflightItem {
    pub level: String,
    pub message: String,
}

#[derive(Serialize, Clone)]
pub struct SystemReport {
    pub iommu_count: usize,
    pub display_manager: String,
    pub gpus: Vec<GpuReport>,
    pub preflight_checks: Vec<PreflightItem>,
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

fn get_gpu_config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    Path::new(&home).join(".config").join("marias-vfio-switch").join("gpu_settings.json")
}

pub fn load_saved_gpu_config() -> Option<GpuSettings> {
    let path = get_gpu_config_path();
    let content = fs::read_to_string(path).ok()?;
    if let Ok(settings) = serde_json::from_str::<GpuSettings>(&content) {
        return Some(settings);
    }
    if let Ok(addrs) = serde_json::from_str::<Vec<String>>(&content) {
        return Some(GpuSettings { selected_pci_addresses: addrs });
    }
    None
}

#[tauri::command]
pub fn load_gpu_config() -> Vec<String> {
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
    let _ = save_gpu_config(selected.clone());
    selected
}

#[tauri::command]
pub fn save_gpu_config(selected_pci_addresses: Vec<String>) -> Result<(), String> {
    let path = get_gpu_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let settings = GpuSettings { selected_pci_addresses };
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(())
}

fn get_log_config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    Path::new(&home).join(".config").join("marias-vfio-switch").join("log_settings.json")
}

#[tauri::command]
pub fn load_log_config() -> LogSettings {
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

#[tauri::command]
pub fn save_log_config(enabled: bool, dir_path: String) -> Result<String, String> {
    let path = get_log_config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let settings = LogSettings { enabled, dir_path };
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())?;
    Ok("Log settings saved successfully.".to_string())
}

#[tauri::command]
pub fn pick_log_directory() -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    // Try kdialog first (KDE native)
    if let Ok(out) = Command::new("kdialog").args(["--getexistingdirectory", &home]).output() {
        if out.status.success() {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !dir.is_empty() {
                return Ok(dir);
            }
        }
    }
    // Fall back to zenity
    if let Ok(out) = Command::new("zenity").args(["--file-selection", "--directory"]).output() {
        if out.status.success() {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !dir.is_empty() {
                return Ok(dir);
            }
        }
    }
    Ok(home)
}

#[tauri::command]
pub fn flush_logs_to_disk(dir_path: String, content: String, overwrite: bool) -> Result<String, String> {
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


#[tauri::command]
pub fn get_system_report() -> SystemReport {
    let iommu_count = iommu::count_iommu_groups().unwrap_or(0);
    let display_manager = display_manager::detect_display_manager()
        .unwrap_or_else(|| "None detected / systemd inactive".to_string());

    let mut gpus_report = Vec::new();
    if let Ok(gpus) = pci::scan_gpus() {
        for gpu in gpus {
            gpus_report.push(GpuReport {
                pci_address: gpu.pci_address,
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
                preflight_checks.push(PreflightItem { level: "WARN".to_string(), message: "No GPUs detected for IOMMU group preflight check.".to_string() });
            } else {
                for gpu in &gpus {
                    let group = gpu.iommu_group.as_deref().unwrap_or("unknown");
                    let mut has_other = false;
                    let mut other_devices = Vec::new();
                    if let Some(group_name) = &gpu.iommu_group {
                        let path = Path::new("/sys/kernel/iommu_groups").join(group_name).join("devices");
                        if let Ok(entries) = fs::read_dir(&path) {
                            for entry in entries.flatten() {
                                let dev = entry.file_name().to_string_lossy().into_owned();
                                let class_p = Path::new("/sys/bus/pci/devices").join(&dev).join("class");
                                let class_s = fs::read_to_string(&class_p).unwrap_or_default().trim().to_lowercase();
                                if !class_s.starts_with("0x03") && !class_s.starts_with("3") && class_s != "0x040300" && class_s != "040300" {
                                    has_other = true;
                                    other_devices.push(dev);
                                }
                            }
                        }
                    }
                    if has_other {
                        preflight_checks.push(PreflightItem { level: "WARN".to_string(), message: format!("GPU {} (group {}) shares group with non-GPU/audio: {}", gpu.pci_address, group, other_devices.join(", ")) });
                    } else {
                        preflight_checks.push(PreflightItem { level: "PASS".to_string(), message: format!("GPU {} (group {}) is isolated or only shared with audio.", gpu.pci_address, group) });
                    }
                }
            }
        }
        Err(e) => preflight_checks.push(PreflightItem { level: "FAIL".to_string(), message: format!("Could not scan GPUs: {}", e) }),
    }

    let modinfo_out = Command::new("modinfo").arg("vfio-pci").output();
    match modinfo_out {
        Ok(out) if out.status.success() => preflight_checks.push(PreflightItem { level: "PASS".to_string(), message: "Kernel module 'vfio-pci' is available.".to_string() }),
        _ => preflight_checks.push(PreflightItem { level: "FAIL".to_string(), message: "Kernel module 'vfio-pci' is not available.".to_string() }),
    }

    let virtqemud = Command::new("systemctl").args(["is-active", "--quiet", "virtqemud"]).status().map(|s| s.success()).unwrap_or(false);
    let libvirtd = Command::new("systemctl").args(["is-active", "--quiet", "libvirtd"]).status().map(|s| s.success()).unwrap_or(false);
    if virtqemud || libvirtd {
        preflight_checks.push(PreflightItem { level: "PASS".to_string(), message: format!("Virtualization daemon active ({}).", if virtqemud { "virtqemud" } else { "libvirtd" }) });
    } else {
        preflight_checks.push(PreflightItem { level: "WARN".to_string(), message: "Neither virtqemud nor libvirtd is active.".to_string() });
    }

    if let Ok(out) = Command::new("getenforce").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let level = if s.eq_ignore_ascii_case("Enforcing") { "PASS" } else { "WARN" };
            preflight_checks.push(PreflightItem { level: level.to_string(), message: format!("SELinux status: {}", s) });
        }
    }

    SystemReport { iommu_count, display_manager, gpus: gpus_report, preflight_checks }
}

#[tauri::command]
pub fn get_usb_devices() -> Vec<usb::UsbDevice> {
    usb::scan_usb_devices().unwrap_or_default()
}

#[tauri::command]
pub fn get_vms() -> Vec<VmStatus> {
    let mut vms = Vec::new();
    if let Ok(output) = Command::new("virsh").args(["--connect", "qemu:///system", "list", "--all", "--name"]).output() {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let name = line.trim().to_string();
                if !name.is_empty() {
                    let hooks_path = Path::new("/etc/libvirt/hooks/qemu.d").join(&name);
                    let start_script = hooks_path.join("prepare/begin/start.sh");
                    let revert_script = hooks_path.join("release/end/revert.sh");
                    let hooks_installed = hooks_path.exists() && start_script.exists() && revert_script.exists();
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

#[tauri::command]
pub fn generate_configs(selected_indices: Vec<usize>, selected_gpu_addresses: Vec<String>) -> Result<String, String> {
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

    generator::generate_files(&selected_usb, &gpus, &effective_gpu_addresses).map_err(|e| e.to_string())?;
    Ok("Successfully generated VFIO configs in ./generated/".to_string())
}

#[tauri::command]
pub fn install_for_vm(vm_name: String) -> Result<String, String> {
    if vm_name.trim().is_empty() {
        return Err("Please select a target VM first.".to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .arg(&exe)
        .arg("--install")
        .arg(&vm_name)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(format!("Successfully installed hooks & attached GPU for VM: {}", vm_name))
    } else {
        Err(format!("pkexec installation failed with status: {}", status))
    }
}

#[tauri::command]
pub fn uninstall_for_vm(vm_name: String) -> Result<String, String> {
    if vm_name.trim().is_empty() {
        return Err("Please select a target VM first.".to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .arg(&exe)
        .arg("--uninstall")
        .arg(&vm_name)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(format!("Successfully uninstalled hooks and restored VM: {}", vm_name))
    } else {
        Err(format!("pkexec uninstallation failed with status: {}", status))
    }
}

#[tauri::command]
pub fn launch_vm(vm_name: String) -> Result<String, String> {
    if vm_name.trim().is_empty() {
        return Err("Please select a target VM first.".to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .arg(&exe)
        .arg("--launch")
        .arg(&vm_name)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(format!("Successfully launched bare-metal VM: {}", vm_name))
    } else {
        Err(format!("pkexec launch failed with status: {}", status))
    }
}


pub fn run_gui() {
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        unsafe {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_system_report,
            get_usb_devices,
            get_vms,
            generate_configs,
            install_for_vm,
            uninstall_for_vm,
            launch_vm,
            load_log_config,
            save_log_config,
            pick_log_directory,
            flush_logs_to_disk,
            load_gpu_config,
            save_gpu_config
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
