mod iommu;
mod pci;
mod display_manager;
mod preflight;
mod usb;
mod generator;

fn main() {
    println!("=== marias-vfio-switch v0.3 System Inspection Report ===");
    
    match iommu::count_iommu_groups() {
        Ok(count) => println!("Active IOMMU Groups: {}", count),
        Err(e) => eprintln!("Failed to inspect IOMMU groups: {}", e),
    }

    match display_manager::detect_display_manager() {
        Some(dm) => println!("Active Display Manager: {}", dm),
        None => println!("Active Display Manager: None detected (or systemd not running)"),
    }

    let gpus = match pci::scan_gpus() {
        Ok(gpus) => {
            println!("\nDetected GPUs ({}):", gpus.len());
            if gpus.is_empty() {
                println!("  (No GPUs matching class 0x030000 / 0x030200 found)");
            } else {
                for (i, gpu) in gpus.iter().enumerate() {
                    println!("  [{}] PCI Address: {}", i + 1, gpu.pci_address);
                    println!("      Vendor ID: {}", gpu.vendor_id);
                    println!("      Device ID: {}", gpu.device_id);
                    println!("      Class:     {}", gpu.class);
                    println!("      Driver:    {}", gpu.driver.as_deref().unwrap_or("none"));
                    println!("      IOMMU Group: {}", gpu.iommu_group.as_deref().unwrap_or("none"));
                    println!("      Siblings in IOMMU Group:");
                    if gpu.siblings.is_empty() {
                        println!("        (none)");
                    } else {
                        for sibling in &gpu.siblings {
                            println!("        - {}", sibling);
                        }
                    }
                }
            }
            gpus
        }
        Err(e) => {
            eprintln!("Failed to scan PCI devices: {}", e);
            Vec::new()
        }
    };

    preflight::run_preflight_checks();

    let selected_usb = match usb::scan_usb_devices() {
        Ok(usb_devs) => {
            usb::prompt_usb_selection(&usb_devs).unwrap_or_default()
        }
        Err(e) => {
            eprintln!("Failed to scan USB devices: {}", e);
            Vec::new()
        }
    };

    if let Err(e) = generator::generate_files(&selected_usb, &gpus) {
        eprintln!("Failed to generate VFIO script files: {}", e);
    }

    println!("======================================================");
}


