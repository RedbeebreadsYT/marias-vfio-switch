use serde::Serialize;
use std::fs;
use std::path::Path;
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
pub fn generate_configs(selected_indices: Vec<usize>) -> Result<String, String> {
    let usb_devs = usb::scan_usb_devices().map_err(|e| e.to_string())?;
    let gpus = pci::scan_gpus().map_err(|e| e.to_string())?;

    let mut selected_usb = Vec::new();
    for idx in selected_indices {
        if idx < usb_devs.len() {
            selected_usb.push(usb_devs[idx].clone());
        }
    }

    generator::generate_files(&selected_usb, &gpus).map_err(|e| e.to_string())?;
    Ok("Successfully generated VFIO configs in ./generated/".to_string())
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
            generate_configs
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
