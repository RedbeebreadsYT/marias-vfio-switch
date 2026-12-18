# marias-vfio-switch v1.3.0

A lightweight, zero-runtime-dependency Rust CLI and native Qt6 desktop GUI for inspecting Linux hardware topology, auditing single-GPU VFIO readiness, and deploying/launching safe libvirt passthrough VMs with shared virtiofs drives and network bridges.

## Features
- **Zero Runtime Dependencies (Core CLI):** Hardware scanning, pre-flight auditing, hook generation, and libvirt orchestration use only the Rust standard library (`std::fs`, `std::process`, `std::io`).
- **Native Qt6 Desktop GUI (`--gui`):** A Qt Widgets interface compiled via `build.rs` + `cc` + `pkg-config` against `Qt6Widgets`. No WebKit, no Tauri runtime.
- **Multi-Vendor GPU Support:** Detects NVIDIA (`nvidia`), AMD (`amdgpu`), and Intel (`i915`/`xe`) GPUs and enumerates IOMMU-group siblings for passthrough planning.
- **Pre-Launch Safety Audit:** Verifies IOMMU group isolation, `vfio-pci` module availability, `virtqemud`/`libvirtd` status, and SELinux enforcement mode.
- **USB Peripheral Selection:** Scans non-hub USB devices, tags likely internal controllers (`[internal]`), and exports selected USB/PCI `<hostdev>` XML into `./generated/`.
- **Shared Drives (`v1.3.0`):** Native `QCheckBox` rows for all detected mounts (`vfio_list_drives`), custom folder selection (`Add Custom Folder...`), and persistence (`vfio_save_drive_config`), alongside mounting instructions for Windows `VirtIO-FS Service` (WinFsp + official VirtIO guest tools) or SMB over VM Bridge / Host IP.
- **Network & Bridge IP Summary (`v1.3.0`):** Displays Host IP and VM Bridge IP in the Overview summary with a one-click `Copy IP` button.
- **Safe Hook Installer (`--install <vm-name>`):** Backs up existing `/etc/libvirt/hooks` and VM XML to `./backups/`, deploys `start.sh` / `revert.sh` with `0755` permissions, and applies `chcon -R -t bin_t` when SELinux is enforcing.
- **Launcher & Status (`--launch`, `--status`):** Queries `qemu:///system`, verifies hook readiness, and launches the VM after a 3-second safety countdown.

## Build Requirements
- Rust toolchain (stable)
- Qt 6 development packages (Widgets + tools), including:
  - `pkg-config` entry: `Qt6Widgets`
  - `uic-qt6` (or `uic`) for compiling `qt/mainwindow.ui`
  - A C++17 compiler (`g++`/`clang++`) available to `cc`

On Fedora (typical):
```bash
sudo dnf install qt6-qtbase-devel qt6-qttools-devel gcc-c++
```

## Usage
```bash
# Launch the native Qt6 desktop GUI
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

## GUI Notes (v1.3.0)
- The UI is defined in `qt/mainwindow.ui` (editable in Qt Designer / `designer-qt6`).
- `qt/bridge.cpp` + `qt/bridge.h` expose an `extern "C"` bridge so the Qt UI calls the existing Rust core functions directly.
- GPU toggle changes are persisted immediately to `~/.config/marias-vfio-switch/gpu_settings.json`.
- USB toggles log `[USB] Added/Removed` to the console immediately.
- Shared Drives page allows selecting and adding custom folders (`Add Custom Folder...`), persisting via `vfio_save_drive_config`.
- Overview tab displays Host IP and VM Bridge IP with a `Copy IP` clipboard button.
- `Save Logs To Disk` chooses a directory via `QFileDialog` and enables a 4-second batch flush timer; `Save Now` flushes immediately.

## Architecture
See [ARCHITECTURE.md](ARCHITECTURE.md) for module structure and contributor guidelines.
