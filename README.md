# marias-vfio-switch v0.9

A lightweight, zero-external-dependency Rust CLI and Tauri v2 Desktop GUI for inspecting Linux hardware topology, auditing single-GPU VFIO readiness, and deploying/launching safe libvirt passthrough VMs.

## Features
- **Zero External Dependencies:** Built strictly on the Rust standard library (`std::fs`, `std::process`, `std::io`) with instant compile times.
- **Tauri v2 Desktop GUI (`--gui`):** Interactive dashboard with hardware topology, pre-flight safety audits, USB peripheral selection, and native `pkexec` privilege escalation for installing hooks and launching VMs.
- **Multi-Vendor GPU Support:** Automatically detects NVIDIA (`nvidia`), AMD (`amdgpu`), and Intel Arc (`i915`/`xe`) GPUs along with their companion IOMMU group devices.
- **Pre-Flight Safety Audit:** Verifies IOMMU group isolation, `vfio-pci` module availability, `virtqemud`/`libvirtd` status, and SELinux enforcement mode.
- **Interactive USB Peripheral Picker:** Tags internal motherboard controllers (`[internal]`) and exports selected USB and PCI `<hostdev>` XML blocks into `./generated/`.
- **Safe Hook Installer (`--install <vm-name>`):** Backs up existing `/etc/libvirt/hooks` and VM XML to `./backups/`, deploys `start.sh` and `revert.sh` with `0755` permissions, and applies `chcon -R -t bin_t` when SELinux is enforcing.
- **One-Command Launcher & Status (`--launch`, `--status`):** Queries `qemu:///system` VMs, verifies hook readiness, and launches your GPU-passthrough VM after a 3-second safety countdown.

## Usage
```bash
# Launch the v0.9 Tauri desktop GUI
cargo run -- --gui

# Dry-run hardware scan and hook/XML generation (safe, read-only)
cargo run

# Check system VMs and installed VFIO hooks
cargo run -- --status

# Install hooks onto a libvirt VM (creates automatic backups first)
sudo cargo run -- --install win11

# Launch your GPU-passthrough VM with a 3-second countdown
sudo cargo run -- --launch win11
```

## Architecture
See [ARCHITECTURE.md](ARCHITECTURE.md) for module structure and contributor guidelines.
