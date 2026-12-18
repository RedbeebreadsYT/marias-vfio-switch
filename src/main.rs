mod iommu;
mod pci;
mod display_manager;
mod preflight;
mod usb;
mod generator;
mod installer;
mod launcher;
mod drives;
mod gui;

unsafe extern "C" {
    fn geteuid() -> u32;
}

fn maybe_elevate_for_gui() {
    let euid = unsafe { geteuid() };
    if euid != 0 {
        // Not root
    } else {
        return;
    }
    let is_appimage = std::env::var("APPIMAGE").is_ok();
    let exe = if is_appimage {
        let current = std::env::current_exe()
            .unwrap_or_else(|_| std::path::PathBuf::from(std::env::args_os().next().unwrap()));
        let elevated_path = std::path::Path::new("/tmp/marias-vfio-switch-elevated");
        if std::fs::copy(&current, elevated_path).is_ok() {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(metadata) = std::fs::metadata(elevated_path) {
                let mut perms = metadata.permissions();
                perms.set_mode(0o755);
                let _ = std::fs::set_permissions(elevated_path, perms);
            }
            elevated_path.to_path_buf()
        } else {
            current
        }
    } else {
        std::env::current_exe()
            .unwrap_or_else(|_| std::path::PathBuf::from(std::env::args_os().next().unwrap()))
    };

    let mut cmd = std::process::Command::new("pkexec");
    cmd.arg("env")
        .arg("QT_QPA_PLATFORM=xcb");
    for key in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "XDG_SESSION_TYPE",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_CURRENT_DESKTOP",
        "KDE_FULL_SESSION",
        "HOME",
    ] {
        if let Ok(val) = std::env::var(key) {
            cmd.arg(format!("{key}={val}"));
        }
    }
    // Preserve the invoking user's identity so config resolution can map back to their home.
    if let Ok(user) = std::env::var("USER") {
        cmd.arg(format!("SUDO_USER={user}"));
    }
    cmd.arg(exe);
    cmd.arg("--gui");
    match cmd.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("Failed to elevate GUI via pkexec: {}", e);
            std::process::exit(1);
        }
    }
}

fn get_or_prompt_gpus(gpus: &[pci::GpuInfo]) -> Vec<String> {
    let saved = gui::load_gpu_config();
    if !saved.is_empty() {
        let valid: Vec<String> = saved
            .into_iter()
            .filter(|addr| gpus.iter().any(|g| &g.pci_address == addr))
            .collect();
        if !valid.is_empty() {
            return valid;
        }
    }

    if gpus.is_empty() {
        return Vec::new();
    }

    if gpus.len() == 1 {
        let single = vec![gpus[0].pci_address.clone()];
        let _ = gui::save_gpu_config(single.clone());
        return single;
    }

    println!("\n=== Detected GPUs ===");
    for (i, gpu) in gpus.iter().enumerate() {
        println!(
            "  [{}] PCI: {} | Vendor: {} | Device: {} | Driver: {} | Group: {}",
            i + 1,
            gpu.pci_address,
            gpu.vendor_id,
            gpu.device_id,
            gpu.driver.as_deref().unwrap_or("none"),
            gpu.iommu_group.as_deref().unwrap_or("none")
        );
    }
    print!("\nMultiple GPUs detected. Select GPU(s) for passthrough (e.g. 1,2 or '1'): ");
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let mut input = String::new();
    if std::io::stdin().read_line(&mut input).is_ok() {
        let input = input.trim();
        let mut selected = Vec::new();
        if input.is_empty() {
            selected.push(gpus[0].pci_address.clone());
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
            selected.push(gpus[0].pci_address.clone());
        }
        let _ = gui::save_gpu_config(selected.clone());
        selected
    } else {
        vec![gpus[0].pci_address.clone()]
    }
}

fn print_help() {
    println!("=== marias-vfio-switch v1.0 Usage ===");
    println!("Usage: marias-vfio-switch [COMMAND] [ARGS]");
    println!();
    println!("Commands:");
    println!("  (none) / scan               Run system inspection, preflight checks, and generate VFIO scripts");
    println!("  --gui                       Launch the native Qt6 desktop GUI");
    println!("  --install <vm-name>         Generate, install libvirt QEMU hooks, and automatically attach PCI/USB devices");
    println!("  --attach <vm-name>          Generate and safely attach PCI/USB hostdev XML devices to <vm-name>");
    println!("  --uninstall <vm-name>       Remove QEMU hooks and safely detach PCI/USB hostdev devices from <vm-name>");
    println!("  --launch <vm-name>          Verify VM & hooks, countdown 3s, and start VM via virsh");
    println!("  --status                    List all libvirt VMs, their states, and VFIO hook status");
    println!("  --help, -h                  Display this help message");
    println!("=====================================");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.len() >= 2 {
        match args[1].as_str() {
            "--help" | "-h" => {
                print_help();
                return;
            }
            "--gui" => {
                maybe_elevate_for_gui();
                gui::run_gui();
                return;
            }
            "--status" => {
                if let Err(e) = launcher::print_status() {
                    eprintln!("Failed to check status: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            "--launch" => {
                if args.len() < 3 {
                    eprintln!("Error: Missing <vm-name> argument for --launch.");
                    eprintln!("Usage: marias-vfio-switch --launch <vm-name>");
                    std::process::exit(1);
                }
                let vm_name = &args[2];
                if let Err(e) = launcher::launch_vm(vm_name) {
                    eprintln!("Failed to launch VM: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            "--attach" => {
                if args.len() < 3 {
                    eprintln!("Error: Missing <vm-name> argument for --attach.");
                    eprintln!("Usage: marias-vfio-switch --attach <vm-name>");
                    std::process::exit(1);
                }
                let vm_name = &args[2];
                println!("=== marias-vfio-switch v1.0 Device Attacher for VM: {} ===", vm_name);

                let gpus = pci::scan_gpus().unwrap_or_default();
                let usb_devs = usb::scan_usb_devices().unwrap_or_default();

                let selected_gpus = get_or_prompt_gpus(&gpus);
                if let Err(e) = generator::generate_files(&usb_devs, &gpus, &selected_gpus) {
                    eprintln!("Failed to generate VFIO script/XML files: {}", e);
                    std::process::exit(1);
                }

                if let Err(e) = installer::attach_devices(vm_name) {
                    eprintln!("Failed to attach devices to VM: {}", e);
                    std::process::exit(1);
                }

                println!("======================================================");
                return;
            }
            "--uninstall" => {
                if args.len() < 3 {
                    eprintln!("Error: Missing <vm-name> argument for --uninstall.");
                    eprintln!("Usage: marias-vfio-switch --uninstall <vm-name>");
                    std::process::exit(1);
                }
                let vm_name = &args[2];
                println!("=== marias-vfio-switch v1.0 Hook Uninstaller & Device Detacher for VM: {} ===", vm_name);

                let gpus = pci::scan_gpus().unwrap_or_default();
                let usb_devs = usb::scan_usb_devices().unwrap_or_default();

                let selected_gpus = get_or_prompt_gpus(&gpus);
                let _ = generator::generate_files(&usb_devs, &gpus, &selected_gpus);

                if let Err(e) = installer::uninstall_hooks(vm_name) {
                    eprintln!("Failed to uninstall libvirt hooks and devices: {}", e);
                    std::process::exit(1);
                }

                println!("======================================================");
                return;
            }
            "--install" => {
                if args.len() < 3 {
                    eprintln!("Error: Missing <vm-name> argument for --install.");
                    eprintln!("Usage: marias-vfio-switch --install <vm-name>");
                    std::process::exit(1);
                }
                let vm_name = &args[2];
                println!("=== marias-vfio-switch v1.0 Hook Installer & Device Attacher for VM: {} ===", vm_name);

                let gpus = pci::scan_gpus().unwrap_or_default();
                let usb_devs = usb::scan_usb_devices().unwrap_or_default();

                let selected_gpus = get_or_prompt_gpus(&gpus);
                if let Err(e) = generator::generate_files(&usb_devs, &gpus, &selected_gpus) {
                    eprintln!("Failed to generate VFIO script files: {}", e);
                    std::process::exit(1);
                }

                if let Err(e) = installer::install_hooks(vm_name) {
                    eprintln!("Failed to install libvirt hooks: {}", e);
                    std::process::exit(1);
                }

                println!("======================================================");
                return;
            }
            other => {
                if other.starts_with('-') {
                    eprintln!("Unknown option: {}", other);
                    print_help();
                    std::process::exit(1);
                }
            }
        }
    }

    println!("=== marias-vfio-switch v1.0 System Inspection Report ===");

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
                    println!(
                        "      IOMMU Group: {}",
                        gpu.iommu_group.as_deref().unwrap_or("none")
                    );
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
        Ok(usb_devs) => usb::prompt_usb_selection(&usb_devs).unwrap_or_default(),
        Err(e) => {
            eprintln!("Failed to scan USB devices: {}", e);
            Vec::new()
        }
    };

    let selected_gpus = get_or_prompt_gpus(&gpus);
    if let Err(e) = generator::generate_files(&selected_usb, &gpus, &selected_gpus) {
        eprintln!("Failed to generate VFIO script files: {}", e);
    }

    println!("======================================================");
}
