use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct GpuInfo {
    pub pci_address: String,
    pub name: String,
    pub vendor_id: String,
    pub device_id: String,
    pub class: String,
    pub driver: Option<String>,
    pub iommu_group: Option<String>,
    pub siblings: Vec<String>,
}

fn resolve_gpu_name(pci_address: &str, vendor_id: &str, device_id: &str) -> String {
    if let Ok(out) = Command::new("lspci").args(["-mm", "-s", pci_address]).output() {
        if out.status.success() {
            let line = String::from_utf8_lossy(&out.stdout);
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() >= 6 {
                let mut vendor = parts[3].trim().to_string();
                let mut device = parts[5].trim().to_string();
                if vendor.contains("NVIDIA") { vendor = "NVIDIA".to_string(); }
                else if vendor.contains("Advanced Micro Devices") || vendor.contains("AMD") { vendor = "AMD".to_string(); }
                else if vendor.contains("Intel") { vendor = "Intel".to_string(); }
                if let (Some(l), Some(r)) = (device.find('['), device.rfind(']')) {
                    if r > l + 1 {
                        device = device[l + 1..r].to_string();
                    }
                }
                let combined = format!("{} {}", vendor, device).trim().to_string();
                if !combined.is_empty() {
                    return combined;
                }
            }
        }
    }
    format!("{}:{}", vendor_id, device_id)
}

pub fn scan_gpus() -> io::Result<Vec<GpuInfo>> {
    let pci_path = Path::new("/sys/bus/pci/devices");
    if !pci_path.exists() {
        return Ok(Vec::new());
    }

    let mut gpus = Vec::new();
    for entry in fs::read_dir(pci_path)? {
        let entry = entry?;
        let path = entry.path();
        
        let class_path = path.join("class");
        if let Ok(class_str) = fs::read_to_string(&class_path) {
            let class_str = class_str.trim();
            if class_str.starts_with("0x0300") || class_str.starts_with("0x0302") || class_str == "0x030000" || class_str == "0x030200" {
                let pci_address = entry.file_name().to_string_lossy().into_owned();

                let vendor_id = fs::read_to_string(path.join("vendor"))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|_| "unknown".to_string());

                let device_id = fs::read_to_string(path.join("device"))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|_| "unknown".to_string());

                let driver = match fs::read_link(path.join("driver")) {
                    Ok(target) => target
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned()),
                    Err(_) => None,
                };

                let mut iommu_group_num = None;
                let mut siblings = Vec::new();

                if let Ok(target) = fs::read_link(path.join("iommu_group")) {
                    if let Some(group_name) = target.file_name().map(|n| n.to_string_lossy().into_owned()) {
                        iommu_group_num = Some(group_name.clone());

                        let group_devices_path = Path::new("/sys/kernel/iommu_groups")
                            .join(&group_name)
                            .join("devices");

                        if let Ok(sibling_entries) = fs::read_dir(&group_devices_path) {
                            for sibling in sibling_entries {
                                if let Ok(s_entry) = sibling {
                                    let s_name = s_entry.file_name().to_string_lossy().into_owned();
                                    siblings.push(s_name);
                                }
                            }
                        }
                    }
                }

                let name = resolve_gpu_name(&pci_address, &vendor_id, &device_id);
                gpus.push(GpuInfo {
                    pci_address,
                    name,
                    vendor_id,
                    device_id,
                    class: class_str.to_string(),
                    driver,
                    iommu_group: iommu_group_num,
                    siblings,
                });
            }
        }
    }

    Ok(gpus)
}

pub fn prompt_gpu_selection(gpus: &[GpuInfo]) -> io::Result<Vec<String>> {
    if gpus.is_empty() {
        return Ok(Vec::new());
    }
    if gpus.len() == 1 {
        return Ok(vec![gpus[0].pci_address.clone()]);
    }
    println!("\n=== Detected GPUs (>1 detected) ===");
    for (i, gpu) in gpus.iter().enumerate() {
        println!("  [{}] PCI: {} (Vendor: {}, Device: {}, Group: {})", i + 1, gpu.pci_address, gpu.vendor_id, gpu.device_id, gpu.iommu_group.as_deref().unwrap_or("none"));
    }
    print!("\nSelect GPUs to pass through (e.g. 1,2 or 'all'): ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let input = input.trim().to_lowercase();
    let mut selected = Vec::new();
    if input == "all" || input.is_empty() {
        for g in gpus {
            selected.push(g.pci_address.clone());
        }
    } else {
        for part in input.split(',') {
            let part = part.trim();
            if let Ok(idx) = part.parse::<usize>() {
                if idx >= 1 && idx <= gpus.len() {
                    selected.push(gpus[idx - 1].pci_address.clone());
                }
            }
        }
    }
    if selected.is_empty() {
        if let Some(g) = gpus.first() {
            selected.push(g.pci_address.clone());
        }
    }
    Ok(selected)
}

