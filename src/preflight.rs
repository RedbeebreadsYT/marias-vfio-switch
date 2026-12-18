use std::fs;
use std::path::Path;
use std::process::Command;
use crate::pci;

#[derive(Clone, Debug)]
pub struct NestedVirtStatus {
    pub supported: bool,
    pub module: Option<String>,
    pub enabled: bool,
}

pub fn get_nested_virtualization_status() -> NestedVirtStatus {
    let intel = Path::new("/sys/module/kvm_intel/parameters/nested");
    let amd = Path::new("/sys/module/kvm_amd/parameters/nested");
    let (module, path) = if intel.exists() {
        ("kvm_intel".to_string(), intel)
    } else if amd.exists() {
        ("kvm_amd".to_string(), amd)
    } else {
        return NestedVirtStatus {
            supported: false,
            module: None,
            enabled: false,
        };
    };

    let val = fs::read_to_string(path).unwrap_or_default();
    let v = val.trim();
    let enabled = v == "Y" || v == "1" || v.eq_ignore_ascii_case("y") || v.eq_ignore_ascii_case("yes");
    NestedVirtStatus {
        supported: true,
        module: Some(module),
        enabled,
    }
}

pub fn nested_virtualization_preflight_message() -> (String, String) {
    let st = get_nested_virtualization_status();
    if !st.supported {
        return (
            "WARN".to_string(),
            "Nested Virtualization (VT-x / AMD-V in VM): not available (no kvm_intel/kvm_amd nested parameter found).".to_string(),
        );
    }
    let module = st.module.unwrap_or_else(|| "kvm".to_string());
    if st.enabled {
        (
            "PASS".to_string(),
            format!(
                "Nested Virtualization (VT-x / AMD-V in VM): enabled ({} nested=Y/1).",
                module
            ),
        )
    } else {
        (
            "WARN".to_string(),
            format!(
                "Nested Virtualization (VT-x / AMD-V in VM): disabled ({} nested=N/0).",
                module
            ),
        )
    }
}

pub fn set_nested_virtualization(enabled: bool) -> Result<String, String> {
    let st = get_nested_virtualization_status();
    let conf_path = Path::new("/etc/modprobe.d/kvm-nested.conf");

    if !enabled {
        if conf_path.exists() {
            fs::remove_file(conf_path)
                .map_err(|e| format!("Failed to remove {}: {}", conf_path.display(), e))?;
            return Ok(format!(
                "Removed {}. Reboot or reload KVM modules to apply the change.",
                conf_path.display()
            ));
        }
        return Ok(format!(
            "{} is already absent; nested virtualization config override is disabled.",
            conf_path.display()
        ));
    }

    let module = st.module.or_else(|| {
        if Path::new("/sys/module/kvm_amd").exists() {
            Some("kvm_amd".to_string())
        } else if Path::new("/sys/module/kvm_intel").exists() {
            Some("kvm_intel".to_string())
        } else {
            // Fallback: pick based on CPU vendor if possible; default to kvm_intel.
            let cpuinfo = fs::read_to_string("/proc/cpuinfo").unwrap_or_default().to_lowercase();
            if cpuinfo.contains("amd") {
                Some("kvm_amd".to_string())
            } else {
                Some("kvm_intel".to_string())
            }
        }
    }).unwrap_or_else(|| "kvm_intel".to_string());

    let content = format!("options {} nested=1\n", module);
    if let Some(parent) = conf_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    fs::write(conf_path, content)
        .map_err(|e| format!("Failed to write {}: {}", conf_path.display(), e))?;

    Ok(format!(
        "Wrote {} (options {} nested=1). Reboot or reload KVM modules to apply.",
        conf_path.display(),
        module
    ))
}

pub fn run_preflight_checks() {
    println!("\n=== Services ===");

    // 1. IOMMU Group safety check for GPUs
    match pci::scan_gpus() {
        Ok(gpus) => {
            if gpus.is_empty() {
                println!("[WARN] No GPUs detected for IOMMU group preflight check.");
            } else {
                for gpu in &gpus {
                    let group = gpu.iommu_group.as_deref().unwrap_or("unknown");
                    let mut has_other = false;
                    let mut other_devices = Vec::new();

                    // Check siblings/devices in IOMMU group
                    if let Some(group_name) = &gpu.iommu_group {
                        let group_devices_path = Path::new("/sys/kernel/iommu_groups")
                            .join(group_name)
                            .join("devices");
                        if let Ok(entries) = fs::read_dir(&group_devices_path) {
                            for entry in entries.flatten() {
                                let dev_pci = entry.file_name().to_string_lossy().into_owned();
                                let class_path = Path::new("/sys/bus/pci/devices").join(&dev_pci).join("class");
                                let class_str = fs::read_to_string(&class_path).unwrap_or_default().trim().to_lowercase();
                                
                                // Check if class is display controller (0x03xxxx) or audio device (0x040300)
                                let is_display = class_str.starts_with("0x03") || class_str.starts_with("3");
                                let is_audio = class_str == "0x040300" || class_str == "040300";

                                if !is_display && !is_audio {
                                    has_other = true;
                                    other_devices.push(format!("{} (class: {})", dev_pci, class_str));
                                }
                            }
                        }
                    }

                    if has_other {
                        println!("[WARN] GPU at {} (IOMMU group {}) shares its group with non-GPU/non-audio devices: {}",
                            gpu.pci_address, group, other_devices.join(", "));
                        println!("       This may cause issues when passing through the GPU unless all devices in the group are bound to vfio-pci.");
                    } else {
                        println!("[PASS] GPU at {} (IOMMU group {}) is isolated or only shared with audio devices.",
                            gpu.pci_address, group);
                    }
                }
            }
        }
        Err(e) => {
            println!("[FAIL] Could not scan GPUs for IOMMU preflight check: {}", e);
        }
    }

    // 2. Check vfio-pci kernel module via modinfo vfio-pci
    let modinfo_out = Command::new("modinfo").arg("vfio-pci").output();
    match modinfo_out {
        Ok(out) if out.status.success() => {
            println!("[PASS] Kernel module 'vfio-pci' is available.");
        }
        _ => {
            println!("[FAIL] Kernel module 'vfio-pci' is not available (modinfo vfio-pci failed).");
        }
    }

    // 3. Check virtualization daemon (virtqemud or libvirtd)
    let virtqemud_active = Command::new("systemctl").args(["is-active", "--quiet", "virtqemud"]).status().map(|s| s.success()).unwrap_or(false);
    let libvirtd_active = Command::new("systemctl").args(["is-active", "--quiet", "libvirtd"]).status().map(|s| s.success()).unwrap_or(false);
    let virtqemud_installed = Path::new("/usr/sbin/virtqemud").exists() || Path::new("/usr/bin/virtqemud").exists() || Command::new("which").arg("virtqemud").status().map(|s| s.success()).unwrap_or(false);
    let libvirtd_installed = Path::new("/usr/sbin/libvirtd").exists() || Path::new("/usr/bin/libvirtd").exists() || Command::new("which").arg("libvirtd").status().map(|s| s.success()).unwrap_or(false);

    if virtqemud_active || libvirtd_active || virtqemud_installed || libvirtd_installed {
        let active_name = if virtqemud_active { "virtqemud (active)" } else if libvirtd_active { "libvirtd (active)" } else if virtqemud_installed { "virtqemud (installed)" } else { "libvirtd (installed)" };
        println!("[PASS] Virtualization service found: {}", active_name);
    } else {
        println!("[WARN] Neither 'virtqemud' nor 'libvirtd' was detected as installed or active.");
    }

    // 4. SELinux enforcement status via getenforce or /sys/fs/selinux/enforce
    let selinux_status = get_selinux_status();
    match selinux_status {
        Some(status) => {
            if status.eq_ignore_ascii_case("Enforcing") || status == "1" {
                println!("[PASS] SELinux is Enforcing.");
            } else if status.eq_ignore_ascii_case("Permissive") || status == "0" {
                println!("[WARN] SELinux is Permissive.");
            } else {
                println!("[INFO] SELinux status: {}", status);
            }
        }
        None => {
            println!("[INFO] SELinux not enabled or status unavailable.");
        }
    }

    // 5. Nested virtualization status (VT-x / AMD-V in VM)
    let (level, msg) = nested_virtualization_preflight_message();
    println!("[{}] {}", level, msg);

    println!("===============================================");
}

fn get_selinux_status() -> Option<String> {
    if let Ok(out) = Command::new("getenforce").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    if let Ok(content) = fs::read_to_string("/sys/fs/selinux/enforce") {
        let s = content.trim().to_string();
        return Some(s);
    }
    None
}
