use std::fs;
use std::io;
use std::path::Path;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

unsafe extern "C" {
    fn geteuid() -> u32;
}

pub fn uninstall_hooks(vm_name: &str) -> io::Result<()> {
    let euid = unsafe { geteuid() };
    if euid != 0 {
        eprintln!("Error: This uninstaller must be run as root (geteuid != 0).");
        eprintln!("Please run with sudo: sudo cargo run -- --uninstall {}", vm_name);
        std::process::exit(1);
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let backup_dir = Path::new("/var/lib/marias-vfio-switch/backups").join(timestamp.to_string());
    fs::create_dir_all(&backup_dir)?;

    // 1. Back up current VM XML if possible
    let virsh_output = Command::new("virsh")
        .args(["--connect", "qemu:///system", "dumpxml", vm_name])
        .output();

    match virsh_output {
        Ok(out) if out.status.success() => {
            let xml_path = backup_dir.join(format!("{}.xml", vm_name));
            fs::write(&xml_path, &out.stdout)?;
            println!("[+] Backed up VM XML for '{}' to {}", vm_name, xml_path.display());
        }
        _ => {
            println!("[WARN] Could not dump XML for VM '{}' (is libvirtd/virtqemud running and does the VM exist?). Skipping VM XML backup.", vm_name);
        }
    }

    // 2. Back up /etc/libvirt/hooks/qemu.d/<vm-name> if present
    let vm_hooks_path = Path::new("/etc/libvirt/hooks/qemu.d").join(vm_name);
    if vm_hooks_path.exists() {
        let backup_vm_hooks = backup_dir.join("qemu.d").join(vm_name);
        copy_dir_recursive(&vm_hooks_path, &backup_vm_hooks)?;
        println!("[+] Backed up hooks for VM '{}' to {}", vm_name, backup_vm_hooks.display());
    } else {
        println!("[INFO] No hooks found at {} for VM '{}'.", vm_hooks_path.display(), vm_name);
    }

    // 3. Remove /etc/libvirt/hooks/qemu.d/<vm-name> cleanly
    if vm_hooks_path.exists() {
        fs::remove_dir_all(&vm_hooks_path)?;
        println!("[+] Removed hook directory {}", vm_hooks_path.display());
    }

    // 4. Detach generated PCI/USB <hostdev> devices from <vm-name>
    println!("[+] Detaching generated PCI and USB devices from VM '{}'...", vm_name);
    let generated_dir = Path::new("./generated");
    let pci_xml_path = generated_dir.join("libvirt-pci.xml");
    let usb_xml_path = generated_dir.join("libvirt-usb.xml");

    let mut blocks = Vec::new();
    if pci_xml_path.exists() {
        let content = fs::read_to_string(&pci_xml_path)?;
        blocks.extend(extract_hostdev_blocks(&content));
    }
    if usb_xml_path.exists() {
        let content = fs::read_to_string(&usb_xml_path)?;
        blocks.extend(extract_hostdev_blocks(&content));
    }

    if blocks.is_empty() {
        println!("[INFO] No generated PCI or USB hostdev XML blocks found in ./generated/ to detach.");
    } else {
        let temp_xml_path = generated_dir.join("temp_detach.xml");
        for block in blocks {
            fs::write(&temp_xml_path, &block)?;

            let output = Command::new("virsh")
                .args(["--connect", "qemu:///system", "detach-device", vm_name, temp_xml_path.to_str().unwrap_or(""), "--config"])
                .output();

            match output {
                Ok(out) if out.status.success() => {
                    println!("[+] Successfully detached hostdev device from VM '{}' via virsh.", vm_name);
                }
                _ => {
                    println!("[INFO] Device not attached or could not be detached from VM '{}' (ignored).", vm_name);
                }
            }
        }
        let _ = fs::remove_file(&temp_xml_path);
    }

    println!("[+] Uninstallation completed successfully for VM '{}'!", vm_name);
    Ok(())
}

pub fn install_hooks(vm_name: &str) -> io::Result<()> {
    let euid = unsafe { geteuid() };
    if euid != 0 {
        eprintln!("Error: This installer must be run as root (geteuid != 0).");
        eprintln!("Please run with sudo: sudo cargo run -- --install {}", vm_name);
        std::process::exit(1);
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let backup_dir = Path::new("/var/lib/marias-vfio-switch/backups").join(timestamp.to_string());
    fs::create_dir_all(&backup_dir)?;

    // 1. Back up existing /etc/libvirt/hooks if present
    let hooks_path = Path::new("/etc/libvirt/hooks");
    if hooks_path.exists() {
        let backup_hooks_path = backup_dir.join("hooks");
        copy_dir_recursive(hooks_path, &backup_hooks_path)?;
        println!("[+] Backed up existing /etc/libvirt/hooks to {}", backup_hooks_path.display());
    }

    // 2. Back up virsh --connect qemu:///system dumpxml <vm-name>
    let virsh_output = Command::new("virsh")
        .args(["--connect", "qemu:///system", "dumpxml", vm_name])
        .output();

    match virsh_output {
        Ok(out) if out.status.success() => {
            let xml_path = backup_dir.join(format!("{}.xml", vm_name));
            fs::write(&xml_path, &out.stdout)?;
            println!("[+] Backed up VM XML for '{}' to {}", vm_name, xml_path.display());
        }
        _ => {
            println!("[WARN] Could not dump XML for VM '{}' (is libvirtd/virtqemud running and does the VM exist?). Skipping VM XML backup.", vm_name);
        }
    }

    // 3. Install start.sh and revert.sh into /etc/libvirt/hooks/qemu.d/<vm-name>/...
    let generated_dir = Path::new("./generated");
    let generated_start = generated_dir.join("start.sh");
    let generated_revert = generated_dir.join("revert.sh");

    if !generated_start.exists() || !generated_revert.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Generated start.sh or revert.sh not found in ./generated/. Run inspection/generation first.",
        ));
    }

    let qemu_d_dir = hooks_path.join("qemu.d");
    let vm_hooks_dir = qemu_d_dir.join(vm_name);
    let prepare_dir = vm_hooks_dir.join("prepare").join("begin");
    let release_dir = vm_hooks_dir.join("release").join("end");

    fs::create_dir_all(&prepare_dir)?;
    fs::create_dir_all(&release_dir)?;

    // Ensure hook directories are traversable/readable by GUI/CLI status checks.
    for dir in [
        hooks_path.to_path_buf(),
        qemu_d_dir.clone(),
        vm_hooks_dir.clone(),
        vm_hooks_dir.join("prepare"),
        prepare_dir.clone(),
        vm_hooks_dir.join("release"),
        release_dir.clone(),
    ] {
        if dir.exists() {
            let mut perms = fs::metadata(&dir)?.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(&dir, perms);
        }
    }

    let target_start = prepare_dir.join("start.sh");
    let target_revert = release_dir.join("revert.sh");

    fs::copy(&generated_start, &target_start)?;
    fs::copy(&generated_revert, &target_revert)?;

    // Set 0755 permissions
    let mut perm_start = fs::metadata(&target_start)?.permissions();
    perm_start.set_mode(0o755);
    fs::set_permissions(&target_start, perm_start)?;

    let mut perm_revert = fs::metadata(&target_revert)?.permissions();
    perm_revert.set_mode(0o755);
    fs::set_permissions(&target_revert, perm_revert)?;

    println!("[+] Installed start.sh to {}", target_start.display());
    println!("[+] Installed revert.sh to {}", target_revert.display());

    // 4. Check if SELinux is Enforcing, run chcon -R -t bin_t /etc/libvirt/hooks
    let is_selinux_enforcing = check_selinux_enforcing();
    if is_selinux_enforcing {
        let status = Command::new("chcon")
            .args(["-R", "-t", "bin_t", "/etc/libvirt/hooks"])
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("[+] SELinux is Enforcing. Applied 'chcon -R -t bin_t /etc/libvirt/hooks'.");
            }
            _ => {
                println!("[WARN] Failed to apply chcon context to /etc/libvirt/hooks.");
            }
        }
    } else {
        println!("[INFO] SELinux is not Enforcing; skipping chcon.");
    }

    // 5. Automatically attach generated PCI and USB devices to VM
    println!("[+] Attaching generated PCI and USB devices to VM '{}'...", vm_name);
    attach_devices(vm_name)?;

    println!("[+] Installation completed successfully for VM '{}'!", vm_name);
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    if !dst.exists() {
        fs::create_dir_all(dst)?;
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dest_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dest_path)?;
        } else {
            fs::copy(entry.path(), dest_path)?;
        }
    }
    Ok(())
}

pub fn attach_devices(vm_name: &str) -> io::Result<()> {
    let euid = unsafe { geteuid() };
    if euid != 0 {
        eprintln!("Error: This attachment helper must be run as root (geteuid != 0).");
        eprintln!("Please run with sudo: sudo cargo run -- --attach {}", vm_name);
        std::process::exit(1);
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let backup_dir = Path::new("/var/lib/marias-vfio-switch/backups").join(timestamp.to_string());
    fs::create_dir_all(&backup_dir)?;

    let vm_xml = match dump_vm_xml(vm_name) {
        Ok(xml) => {
            let xml_path = backup_dir.join(format!("{}.xml", vm_name));
            fs::write(&xml_path, &xml)?;
            println!("[+] Backed up VM XML for '{}' to {}", vm_name, xml_path.display());
            xml
        }
        Err(e) => {
            println!("[WARN] Could not dump XML for VM '{}': {}. Skipping device attachment.", vm_name, e);
            return Err(e);
        }
    };

    // 1. Strip ALL existing PCI <hostdev>, USB <hostdev>, and <filesystem type='mount'> entries from domain XML
    let cleaned_xml = strip_passthrough_devices(&vm_xml);
    let generated_dir = Path::new("./generated");
    let clean_xml_path = generated_dir.join("temp_clean.xml");
    fs::write(&clean_xml_path, &cleaned_xml)?;

    let define_output = Command::new("virsh")
        .args(["--connect", "qemu:///system", "define", clean_xml_path.to_str().unwrap_or("")])
        .output()?;
    let _ = fs::remove_file(&clean_xml_path);

    if define_output.status.success() {
        println!("[+] Successfully synchronized VM XML (stripped stale passthrough/fs devices) for '{}'.", vm_name);
    } else {
        let stderr = String::from_utf8_lossy(&define_output.stderr);
        eprintln!("[WARN] Failed to define cleaned VM XML: {}", stderr.trim());
    }

    // 2. Collect newly generated device blocks (PCI, USB, FS)
    let pci_xml_path = generated_dir.join("libvirt-pci.xml");
    let usb_xml_path = generated_dir.join("libvirt-usb.xml");
    let fs_xml_path = generated_dir.join("libvirt-fs.xml");

    let mut blocks = Vec::new();
    if pci_xml_path.exists() {
        let content = fs::read_to_string(&pci_xml_path)?;
        blocks.extend(extract_hostdev_blocks(&content));
    }
    if usb_xml_path.exists() {
        let content = fs::read_to_string(&usb_xml_path)?;
        blocks.extend(extract_hostdev_blocks(&content));
    }
    if fs_xml_path.exists() {
        let content = fs::read_to_string(&fs_xml_path)?;
        blocks.extend(extract_filesystem_blocks(&content));
    }

    if blocks.is_empty() {
        println!("[INFO] No generated PCI, USB, or filesystem XML blocks found in ./generated/ to attach.");
        return Ok(());
    }

    let temp_xml_path = generated_dir.join("temp_hostdev.xml");
    let mut current_vm_xml = dump_vm_xml(vm_name).unwrap_or(cleaned_xml);

    for block in blocks {
        if is_device_already_attached(&current_vm_xml, &block) {
            println!("[INFO] Device already attached to VM '{}', skipping.", vm_name);
            continue;
        }

        fs::write(&temp_xml_path, &block)?;

        let output = Command::new("virsh")
            .args(["--connect", "qemu:///system", "attach-device", vm_name, temp_xml_path.to_str().unwrap_or(""), "--config"])
            .output()?;

        if output.status.success() {
            println!("[+] Successfully attached device to VM '{}' via virsh.", vm_name);
            if let Ok(new_xml) = dump_vm_xml(vm_name) {
                current_vm_xml = new_xml;
            }
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            eprintln!("[ERROR] Failed to attach device to VM '{}': {}", vm_name, stderr.trim());
        }
    }

    let _ = fs::remove_file(&temp_xml_path);
    println!("[+] Device attachment and synchronization process completed for VM '{}'!", vm_name);
    Ok(())
}

fn strip_passthrough_devices(xml: &str) -> String {
    let mut result = xml.to_string();
    while let Some(start) = result.find("<hostdev") {
        if let Some(end) = result[start..].find("</hostdev>") {
            let abs_end = start + end + "</hostdev>".len();
            result.replace_range(start..abs_end, "");
        } else {
            break;
        }
    }
    while let Some(start) = result.find("<filesystem") {
        if let Some(end) = result[start..].find("</filesystem>") {
            let abs_end = start + end + "</filesystem>".len();
            result.replace_range(start..abs_end, "");
        } else {
            break;
        }
    }
    result
}

pub fn extract_filesystem_blocks(xml_content: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut search_idx = 0;
    while let Some(start) = xml_content[search_idx..].find("<filesystem") {
        let abs_start = search_idx + start;
        if let Some(end) = xml_content[abs_start..].find("</filesystem>") {
            let abs_end = abs_start + end + "</filesystem>".len();
            blocks.push(xml_content[abs_start..abs_end].to_string());
            search_idx = abs_end;
        } else {
            break;
        }
    }
    blocks
}

fn dump_vm_xml(vm_name: &str) -> io::Result<String> {
    let out = Command::new("virsh")
        .args(["--connect", "qemu:///system", "dumpxml", vm_name])
        .output()?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(io::Error::new(io::ErrorKind::Other, String::from_utf8_lossy(&out.stderr)))
    }
}

pub fn extract_hostdev_blocks(xml_content: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut search_idx = 0;
    while let Some(start) = xml_content[search_idx..].find("<hostdev") {
        let abs_start = search_idx + start;
        if let Some(end) = xml_content[abs_start..].find("</hostdev>") {
            let abs_end = abs_start + end + "</hostdev>".len();
            blocks.push(xml_content[abs_start..abs_end].to_string());
            search_idx = abs_end;
        } else {
            break;
        }
    }
    blocks
}

fn get_attr_val(text: &str, attr: &str) -> Option<String> {
    let patterns = [
        format!("{}='", attr),
        format!("{}=\"", attr),
    ];
    for p in &patterns {
        if let Some(pos) = text.find(p) {
            let start = pos + p.len();
            let quote = p.chars().last().unwrap();
            if let Some(end) = text[start..].find(quote) {
                return Some(text[start..start + end].to_string());
            }
        }
    }
    None
}

fn is_device_already_attached(vm_xml: &str, block: &str) -> bool {
    if block.contains("type='pci'") || block.contains("type=\"pci\"") {
        if let Some(addr_start) = block.find("<address") {
            if let Some(addr_end) = block[addr_start..].find('>') {
                let addr_tag = &block[addr_start..addr_start + addr_end + 1];
                let bus = get_attr_val(addr_tag, "bus");
                let slot = get_attr_val(addr_tag, "slot");
                let function = get_attr_val(addr_tag, "function");

                if let (Some(b), Some(s), Some(f)) = (bus, slot, function) {
                    let vm_blocks = extract_hostdev_blocks(vm_xml);
                    for vb in vm_blocks {
                        if vb.contains("type='pci'") || vb.contains("type=\"pci\"") {
                            if let Some(v_bus) = get_attr_val(&vb, "bus") {
                                if let Some(v_slot) = get_attr_val(&vb, "slot") {
                                    if let Some(v_func) = get_attr_val(&vb, "function") {
                                        if v_bus == b && v_slot == s && v_func == f {
                                            return true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else if block.contains("type='usb'") || block.contains("type=\"usb\"") {
        let vendor = get_attr_val(block, "vendor");
        let product = get_attr_val(block, "product");
        if let (Some(v), Some(p)) = (vendor, product) {
            let vm_blocks = extract_hostdev_blocks(vm_xml);
            for vb in vm_blocks {
                if vb.contains("type='usb'") || vb.contains("type=\"usb\"") {
                    let v_vendor = get_attr_val(&vb, "vendor");
                    let v_product = get_attr_val(&vb, "product");
                    if v_vendor.as_deref() == Some(&v) && v_product.as_deref() == Some(&p) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn check_selinux_enforcing() -> bool {
    if let Ok(out) = Command::new("getenforce").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.eq_ignore_ascii_case("Enforcing") {
                return true;
            }
        }
    }
    if let Ok(content) = fs::read_to_string("/sys/fs/selinux/enforce") {
        if content.trim() == "1" {
            return true;
        }
    }
    false
}


