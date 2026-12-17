use std::fs;
use std::io;
use std::path::Path;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

unsafe extern "C" {
    fn geteuid() -> u32;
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

    let backup_dir = Path::new("./backups").join(timestamp.to_string());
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

    let prepare_dir = hooks_path.join("qemu.d").join(vm_name).join("prepare").join("begin");
    let release_dir = hooks_path.join("qemu.d").join(vm_name).join("release").join("end");

    fs::create_dir_all(&prepare_dir)?;
    fs::create_dir_all(&release_dir)?;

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
