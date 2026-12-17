use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct GpuInfo {
    pub pci_address: String,
    pub vendor_id: String,
    pub device_id: String,
    pub class: String,
    pub driver: Option<String>,
    pub iommu_group: Option<String>,
    pub siblings: Vec<String>,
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

                gpus.push(GpuInfo {
                    pci_address,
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
