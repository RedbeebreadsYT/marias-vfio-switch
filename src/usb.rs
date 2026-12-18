use serde::Serialize;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
#[allow(dead_code)]
pub struct UsbDevice {
    pub sys_name: String,
    pub vendor_id: String,
    pub product_id: String,
    pub device_class: String,
    pub manufacturer: String,
    pub product: String,
    pub is_internal: bool,
}

pub fn scan_usb_devices() -> io::Result<Vec<UsbDevice>> {
    let usb_path = Path::new("/sys/bus/usb/devices");
    if !usb_path.exists() {
        return Ok(Vec::new());
    }

    let mut devices = Vec::new();
    for entry in fs::read_dir(usb_path)? {
        let entry = entry?;
        let path = entry.path();
        let sys_name = entry.file_name().to_string_lossy().into_owned();

        let class_path = path.join("bDeviceClass");
        let device_class = fs::read_to_string(&class_path)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        // Skip root hubs where bDeviceClass is 09 (or 0x09)
        if device_class == "09" || device_class == "0x09" || device_class.to_lowercase() == "09" {
            continue;
        }

        let vendor_path = path.join("idVendor");
        if !vendor_path.exists() {
            continue;
        }

        let vendor_id = fs::read_to_string(&vendor_path)
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".to_string());

        let product_id = fs::read_to_string(path.join("idProduct"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".to_string());

        let manufacturer = fs::read_to_string(path.join("manufacturer"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Unknown Manufacturer".to_string());

        let product = fs::read_to_string(path.join("product"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Unknown Product".to_string());

        // Tag internal motherboard devices (such as vendor 0x048d, 0x0bda or Bluetooth radios) as [internal]
        let is_internal = vendor_id.to_lowercase() == "048d"
            || vendor_id.to_lowercase() == "0bda"
            || product.to_lowercase().contains("bluetooth")
            || manufacturer.to_lowercase().contains("bluetooth")
            || device_class.to_lowercase() == "e0";

        devices.push(UsbDevice {
            sys_name,
            vendor_id,
            product_id,
            device_class,
            manufacturer,
            product,
            is_internal,
        });
    }

    devices.sort_by(|a, b| a.sys_name.cmp(&b.sys_name));

    Ok(devices)
}

pub fn prompt_usb_selection(devices: &[UsbDevice]) -> io::Result<Vec<UsbDevice>> {
    if devices.is_empty() {
        println!("\n=== USB Peripherals ===");
        println!("No non-root USB devices detected.");
        return Ok(Vec::new());
    }

    println!("\n=== Detected USB Devices ===");
    for (i, dev) in devices.iter().enumerate() {
        let internal_tag = if dev.is_internal { " [internal]" } else { "" };
        println!(
            "  [{}] {}: {} {} (Vendor: {}, Product: {}){}",
            i + 1,
            dev.sys_name,
            dev.manufacturer,
            dev.product,
            dev.vendor_id,
            dev.product_id,
            internal_tag
        );
    }

    print!("\nSelect USB devices to pass through (e.g. 2,3,6, 'all', or 'none'): ");
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let input = input.trim().to_lowercase();

    let mut selected = Vec::new();

    if input == "none" || input.is_empty() {
        println!("No USB devices selected.");
        return Ok(selected);
    }

    if input == "all" {
        selected.extend(devices.iter().cloned());
        println!("Selected all {} USB devices.", selected.len());
        return Ok(selected);
    }

    for part in input.split(',') {
        let part = part.trim();
        if let Ok(idx) = part.parse::<usize>() {
            if idx >= 1 && idx <= devices.len() {
                selected.push(devices[idx - 1].clone());
            } else {
                println!("Warning: Index {} out of range (ignored).", idx);
            }
        } else {
            println!("Warning: Invalid input '{}' (ignored).", part);
        }
    }

    println!("Selected {} USB device(s).", selected.len());
    Ok(selected)
}
