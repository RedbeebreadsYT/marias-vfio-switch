use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

pub fn print_status() -> io::Result<()> {
    println!("=== marias-vfio-switch v1.0 VM & Hook Status ===");

    // 1. Run virsh --connect qemu:///system list --all
    println!("\n[Libvirt VMs]:");
    let output = Command::new("virsh").args(["--connect", "qemu:///system", "list", "--all"]).output();
    match output {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            print!("{}", stdout);
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            eprintln!("virsh list --all failed: {}", stderr);
        }
        Err(e) => {
            eprintln!("Failed to execute 'virsh': {} (is libvirtd installed?)", e);
        }
    };

    // 2. Check VFIO hooks under /etc/libvirt/hooks/qemu.d/ and verify readability cleanly
    println!("\n[VFIO Hooks Status (/etc/libvirt/hooks/qemu.d/)]:");
    let qemu_hooks_dir = Path::new("/etc/libvirt/hooks/qemu.d");
    if !qemu_hooks_dir.exists() {
        println!("  (Directory /etc/libvirt/hooks/qemu.d does not exist or hooks not installed)");
    } else {
        match fs::read_dir(qemu_hooks_dir) {
            Ok(entries) => {
                let mut found_any = false;
                for entry in entries.flatten() {
                    if let Ok(file_type) = entry.file_type() {
                        if file_type.is_dir() {
                            let name = entry.file_name();
                            if let Some(vm_n) = name.to_str() {
                                found_any = true;
                                let start_script = entry.path().join("prepare/begin/start.sh");
                                let revert_script = entry.path().join("release/end/revert.sh");
                                let start_exists = start_script.exists();
                                let revert_exists = revert_script.exists();

                                println!("  - VM: '{}'", vm_n);
                                println!("      start.sh installed:  {}", if start_exists { "YES" } else { "NO" });
                                println!("      revert.sh installed: {}", if revert_exists { "YES" } else { "NO" });
                            }
                        }
                    }
                }
                if !found_any {
                    println!("  (No VM directories found under /etc/libvirt/hooks/qemu.d)");
                }
            }
            Err(e) => {
                if e.kind() == io::ErrorKind::PermissionDenied {
                    println!("  (Permission denied: unable to read /etc/libvirt/hooks/qemu.d)");
                } else {
                    println!("  (Error reading /etc/libvirt/hooks/qemu.d: {})", e);
                }
            }
        }
    }

    println!("======================================================");
    Ok(())
}

pub fn launch_vm(vm_name: &str) -> io::Result<()> {
    println!("=== marias-vfio-switch v1.0 VM Launcher: {} ===", vm_name);

    // 1. Verify VM exists via virsh --connect qemu:///system dominfo <vm-name>
    let dominfo = Command::new("virsh").args(["--connect", "qemu:///system", "dominfo", vm_name]).output();
    match dominfo {
        Ok(out) if out.status.success() => {
            println!("[+] VM '{}' verified via virsh dominfo.", vm_name);
        }
        _ => {
            eprintln!("Error: VM '{}' does not exist or virsh dominfo failed.", vm_name);
            std::process::exit(1);
        }
    }

    // 2. Check that start.sh and revert.sh exist
    let hooks_base = Path::new("/etc/libvirt/hooks/qemu.d").join(vm_name);
    let start_script = hooks_base.join("prepare/begin/start.sh");
    let revert_script = hooks_base.join("release/end/revert.sh");

    if !start_script.exists() || !revert_script.exists() {
        eprintln!("[!] Error: VFIO hooks for VM '{}' not found.", vm_name);
        eprintln!("    Missing start.sh or revert.sh under /etc/libvirt/hooks/qemu.d/{}/", vm_name);
        eprintln!("    Please run '--install {}' first to generate and install hooks.", vm_name);
        std::process::exit(1);
    }
    println!("[+] VFIO hooks verified for VM '{}'.", vm_name);
    // 2.5 Verify shared drives are mounted
    if let Err(e) = crate::drives::verify_drives_mounted() {
        eprintln!("[!] Error: {}", e);
        eprintln!("    Please run Fix & Mount Drives first.");
        std::process::exit(1);
    }
    println!("[+] All enabled shared drives verified as mounted.");


    // 3. 3-second countdown
    println!();
    for i in (1..=3).rev() {
        print!("\rHanding GPU over to {} in {}s... Press Ctrl+C to cancel ", vm_name, i);
        io::stdout().flush()?;
        thread::sleep(Duration::from_secs(1));
    }
    println!("\rHanding GPU over to {} now!                                    ", vm_name);

    // 4. Run virsh --connect qemu:///system start <vm-name>
    let status = Command::new("virsh")
        .args(["--connect", "qemu:///system", "start", vm_name])
        .status()?;

    if status.success() {
        println!("[+] VM '{}' started successfully.", vm_name);
    } else {
        eprintln!("[-] Failed to start VM '{}' via virsh.", vm_name);
        std::process::exit(1);
    }

    println!("======================================================");
    Ok(())
}
