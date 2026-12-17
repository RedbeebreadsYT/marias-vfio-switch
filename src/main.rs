mod iommu;
mod pci;
mod display_manager;
mod preflight;
mod usb;

fn main() {
    println!("=== marias-vfio-switch v0.2 System Inspection Report ===");
    
    match iommu::count_iommu_groups() {
        Ok(count) => println!("Active IOMMU Groups: {}", count),
        Err(e) => eprintln!("Failed to inspect IOMMU groups: {}", e),
    }

    match display_manager::detect_display_manager() {
        Some(dm) => println!("Active Display Manager: {}", dm),
        None => println!("Active Display Manager: None detected (or systemd not running)"),
    }

    match pci::scan_gpus() {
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
        }
        Err(e) => eprintln!("Failed to scan PCI devices: {}", e),
    }

    preflight::run_preflight_checks();

    match usb::scan_usb_devices() {
        Ok(usb_devs) => {
            let _ = usb::prompt_usb_selection(&usb_devs);
        }
        Err(e) => {
            eprintln!("Failed to scan USB devices: {}", e);
        }
    }

    println!("======================================================");
}

