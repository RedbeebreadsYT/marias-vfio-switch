use std::fs;
use std::io;
use std::path::Path;
use std::collections::HashSet;
use crate::usb::UsbDevice;
use crate::pci::GpuInfo;

pub fn generate_files(usb_devices: &[UsbDevice], gpus: &[GpuInfo], selected_gpu_addresses: &[String]) -> io::Result<()> {
    let dir = Path::new("./generated");
    fs::create_dir_all(dir)?;

    let filtered_gpus: Vec<&GpuInfo> = gpus.iter()
        .filter(|g| selected_gpu_addresses.contains(&g.pci_address))
        .collect();

    let has_nvidia = filtered_gpus.iter().any(|g| g.vendor_id.to_lowercase().contains("10de"));
    let has_amd = filtered_gpus.iter().any(|g| g.vendor_id.to_lowercase().contains("1002"));
    let has_intel = filtered_gpus.iter().any(|g| g.vendor_id.to_lowercase().contains("8086"));

    let selected_set: HashSet<&str> = selected_gpu_addresses.iter()
        .map(String::as_str)
        .collect();
    let mut pcis = Vec::new();
    for g in filtered_gpus {
        if !pcis.contains(&g.pci_address) {
            pcis.push(g.pci_address.clone());
        }
        for sibling in &g.siblings {
            let is_unselected_gpu = gpus.iter().any(|gpu| {
                gpu.pci_address == *sibling && !selected_set.contains(sibling.as_str())
            });
            if !is_unselected_gpu && !pcis.contains(sibling) {
                pcis.push(sibling.clone());
            }
        }
    }

    // start.sh
    let mut start = String::from("#!/bin/bash\nset -eo pipefail\nexport PATH=\"/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\"\n\necho \"=== Starting VFIO Isolation ===\"\nsystemctl isolate multi-user.target\n\nwhile IFS=: read -r sid suser; do\n    [ -n \"$sid\" ] && loginctl terminate-session \"$sid\" 2>/dev/null || true\n    [ -n \"$suser\" ] && [ \"$suser\" != \"root\" ] && loginctl terminate-user \"$suser\" 2>/dev/null || true\ndone < <(loginctl list-sessions --no-legend 2>/dev/null | awk '$2 != 0 {print $1\":\"$3}')\nsleep 2\n\n");
    
    if has_nvidia {
        start.push_str("systemctl stop nvidia-persistenced.service nvidia-powerd.service 2>/dev/null || true\nattempt=1\nwhile [ $attempt -le 5 ]; do\n    if modprobe -r nvidia_drm nvidia_modeset nvidia_uvm nvidia 2>/dev/null; then break; fi\n    sleep 2\n    attempt=$((attempt + 1))\ndone\nif [ $attempt -gt 5 ]; then exit 1; fi\n\n");
    }
    if has_amd {
        start.push_str("attempt=1\nwhile [ $attempt -le 5 ]; do\n    if modprobe -r amdgpu 2>/dev/null; then break; fi\n    sleep 2\n    attempt=$((attempt + 1))\ndone\nif [ $attempt -gt 5 ]; then exit 1; fi\n\n");
    }
    if has_intel {
        start.push_str("attempt=1\nwhile [ $attempt -le 5 ]; do\n    if modprobe -r xe i915 2>/dev/null; then break; fi\n    sleep 2\n    attempt=$((attempt + 1))\ndone\nif [ $attempt -gt 5 ]; then exit 1; fi\n\n");
    }

    start.push_str("modprobe vfio-pci\n\n");
    for p in &pcis {
        start.push_str(&format!("if [ -e /sys/bus/pci/devices/{}/driver ]; then\n    echo \"{}\" > /sys/bus/pci/devices/{}/driver/unbind 2>/dev/null || true\nfi\necho \"vfio-pci\" > /sys/bus/pci/devices/{}/driver_override\necho \"{}\" > /sys/bus/pci/drivers/vfio-pci/bind 2>/dev/null || true\n\n", p, p, p, p, p));
    }
    fs::write(dir.join("start.sh"), start)?;

    // revert.sh
    let mut revert = String::from("#!/bin/bash\nset -eo pipefail\nexport PATH=\"/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\"\n\necho \"=== Reverting VFIO Isolation ===\"\nsleep 3\n\n");
    for p in &pcis {
        revert.push_str(&format!("if [ -e /sys/bus/pci/drivers/vfio-pci/{} ]; then\necho \"{}\" > /sys/bus/pci/drivers/vfio-pci/unbind 2>/dev/null || true\nfi\nif [ -e /sys/bus/pci/devices/{}/driver_override ]; then\necho -n \"\" > /sys/bus/pci/devices/{}/driver_override\nfi\n\n", p, p, p, p));
    }
    revert.push_str("echo 1 > /sys/bus/pci/rescan\nsleep 2\n\n");
    for p in &pcis {
        revert.push_str(&format!("echo \"{}\" > /sys/bus/pci/drivers_probe 2>/dev/null || true\n", p));
    }

    if has_intel {
        revert.push_str("\nmodprobe i915 xe 2>/dev/null || true\n");
    }
    if has_amd {
        revert.push_str("\nmodprobe amdgpu 2>/dev/null || true\n");
    }
    if has_nvidia {
        revert.push_str("\nmodprobe nvidia nvidia_uvm nvidia_modeset nvidia_drm 2>/dev/null || true\nsystemctl start nvidia-persistenced.service nvidia-powerd.service 2>/dev/null || true\n");
    }

    revert.push_str("\nsystemctl start --no-block graphical.target 2>/dev/null || true\n");
    fs::write(dir.join("revert.sh"), revert)?;

    // libvirt-fs.xml
    let saved_drives = crate::drives::load_saved_drive_config();
    let enabled_drives: Vec<_> = saved_drives.iter().filter(|d| d.enabled && !d.path.is_empty()).collect();
    let mut fs_xml = String::from("<!-- libvirt filesystem (VirtIO-FS) passthrough XML -->\n<devices>\n");
    for (i, d) in enabled_drives.iter().enumerate() {
        let target_name = format!("drive{}", i + 1);
        fs_xml.push_str(&format!(
            "  <filesystem type='mount' accessmode='passthrough'>\n    <driver type='virtiofs'/>\n    <source dir='{}'/>\n    <target dir='{}'/>\n  </filesystem>\n",
            d.path, target_name
        ));
    }
    fs_xml.push_str("</devices>\n");
    fs::write(dir.join("libvirt-fs.xml"), if enabled_drives.is_empty() { String::new() } else { fs_xml })?;

    // libvirt-usb.xml
    let mut xml = String::from("<!-- libvirt USB hostdev passthrough XML -->\n<devices>\n");
    for dev in usb_devices {
        let v = if dev.vendor_id.starts_with("0x") { dev.vendor_id.clone() } else { format!("0x{}", dev.vendor_id) };
        let p = if dev.product_id.starts_with("0x") { dev.product_id.clone() } else { format!("0x{}", dev.product_id) };
        xml.push_str(&format!("  <hostdev mode='subsystem' type='usb' managed='yes'>\n    <source>\n      <vendor id='{}'/>\n      <product id='{}'/>\n    </source>\n  </hostdev>\n", v, p));
    }
    xml.push_str("</devices>\n");
    fs::write(dir.join("libvirt-usb.xml"), xml)?;

    // libvirt-pci.xml
    let mut pci_xml = String::from("<!-- libvirt PCI hostdev passthrough XML for IOMMU group devices -->\n<devices>\n");
    for p in &pcis {
        let parts: Vec<&str> = p.split(|c| c == ':' || c == '.').collect();
        if parts.len() >= 4 {
            pci_xml.push_str(&format!(
                "  <hostdev mode='subsystem' type='pci' managed='yes'>\n    <source>\n      <address domain='0x{}' bus='0x{}' slot='0x{}' function='0x{}'/>\n    </source>\n  </hostdev>\n",
                parts[0], parts[1], parts[2], parts[3]
            ));
        }
    }
    pci_xml.push_str("</devices>\n");
    fs::write(dir.join("libvirt-pci.xml"), pci_xml)?;

    println!("\n[+] Successfully generated startup, revert, USB, and PCI libvirt XML files in ./generated/");
    Ok(())
}

