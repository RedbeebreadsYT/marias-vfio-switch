# Architecture & Developer Guide (`marias-vfio-switch v1.3.0`)

## Design Philosophy
- **Zero Runtime Dependencies (Core CLI):** All hardware scanning, pre-flight auditing, hook generation, and libvirt orchestration rely exclusively on the Rust standard library (`std::fs`, `std::process`, `std::io`).
- **Native GUI, Thin Bridge:** The v1.3.0 desktop GUI is a native Qt6 Widgets app compiled by `build.rs` (`cc` + `pkg-config` + `uic`). The Qt layer is UI-only; all system logic stays in the existing Rust core modules.
- **Safety First:** Read-only operations by default (`scan` / `--status`). Mutating actions (`--install`) always create timestamped backups in `./backups/` before touching `/etc/libvirt/hooks`.

## Module Map (`src/`)
- `src/main.rs`: CLI argument router (`scan`, `--gui`, `--install <vm>`, `--attach <vm>`, `--uninstall <vm>`, `--launch <vm>`, `--status`, `--help`) and workflow orchestration.
- `src/iommu.rs`: Verifies `/sys/kernel/iommu_groups` presence and counts active IOMMU groups.
- `src/pci.rs`: Scans `/sys/bus/pci/devices` for display controllers (`0x030000`, `0x030200`), resolves active drivers (`nvidia`, `amdgpu`, `i915`, `xe`), and collects all sibling PCI devices sharing the GPU's IOMMU group.
- `src/display_manager.rs`: Detects the active display manager (`plasmalogin`, `sddm`, `gdm`, `lightdm`) from systemd.
- `src/preflight.rs`: Validates IOMMU group isolation (ensuring only display + audio devices share the group), `vfio-pci` module availability, `virtqemud`/`libvirtd` status, and SELinux enforcement mode (`getenforce`).
- `src/usb.rs`: Scans `/sys/bus/usb/devices` (skipping hubs `0x09`), tags internal motherboard controllers (`0x048d`, Bluetooth radios) as `[internal]`, and provides interactive selection.
- `src/generator.rs`: Generates `start.sh`, `revert.sh`, `libvirt-usb.xml`, and `libvirt-pci.xml` into `./generated/`.
- `src/installer.rs`: Root-checked deployment of hooks to `/etc/libvirt/hooks/qemu.d/<vm>/prepare/begin/start.sh` and `release/end/revert.sh` (`0755`), applying `chcon -R -t bin_t` when SELinux is enforcing.
- `src/launcher.rs`: Queries `qemu:///system` via `virsh`, verifies hook installation, and starts the target VM after a 3-second countdown.
- `src/gui.rs`: Rust-side GUI bridge/state adapter. Exposes `extern "C"` JSON/string functions consumed by the Qt C++ bridge and reuses the existing core modules (`pci`, `usb`, `generator`, `iommu`, `display_manager`) plus `pkexec`-based privileged actions.

## Qt GUI (v1.3.0)
- `qt/mainwindow.ui`: Qt Designer-editable UI (`QMainWindow`, `QStackedWidget` tabs: Overview / USB Devices / Shared Drives / Virtual Machine / Settings / Advanced / About). Native widgets include `QCheckBox` GPU/USB/Drive toggles, `QComboBox` VM selector, action `QPushButton`s, and a bottom `QPlainTextEdit` console.
- `qt/bridge.h` / `qt/bridge.cpp`: C++ Qt bridge compiled by `build.rs`. It renders scan results, wires UI signals, logs USB/Drive toggle events immediately, persists selections by calling Rust (`save_gpu_config`, `vfio_save_drive_config`) on toggle, and manages log flushing.
- `build.rs`: Runs `uic-qt6`/`uic` to generate `ui_mainwindow.h`, then compiles the bridge against `Qt6Widgets` via `pkg-config`.
- **FFI contract:** C++ calls Rust `extern "C"` functions declared in `qt/bridge.h` and implemented in `src/gui.rs` (JSON payloads for reports/lists/settings, plain strings for actions). Rust owns memory for returned strings and frees them via `rust_free_string`.

### GUI Behavior Notes
- GPU selections are saved to `~/.config/marias-vfio-switch/gpu_settings.json`.
- Log settings are saved to `~/.config/marias-vfio-switch/log_settings.json`.
- Shared Drives (`vfio_list_drives` / `vfio_save_drive_config`) allows checking detected mount folders and adding custom folders (`Add Custom Folder...`), explaining VirtIO-FS / SMB mounting in guest VMs.
- Overview tab displays Host IP and VM Bridge IP with a `Copy IP` clipboard button.
- `Save Logs To Disk` selects a folder (`QFileDialog::getExistingDirectory`) and enables a 4-second `QTimer` batch flush of console lines to `marias-vfio-switch.log` in that folder.
- `Save Now` flushes immediately (overwrite snapshot of the current console buffer).
- Privileged actions (`Install Hooks`, `Uninstall Hooks`, `Launch VM`) call back into the existing CLI flows via `pkexec` on the current executable.

## Critical Kernel & Libvirt Rules (Do Not Break)
1. **Never hardcode `sddm`:** Modern KDE Plasma uses `plasmalogin`. Always use `systemctl isolate multi-user.target` on start and `systemctl isolate graphical.target` on revert.
2. **Sysfs Unbind Requires Bus ID:** Write the PCI bus address (`0000:01:00.0`)—never the driver name—to `/sys/bus/pci/devices/<addr>/driver/unbind`.
3. **Never call `virsh` inside libvirt hooks:** Calling `virsh` from `start.sh` or `revert.sh` deadlocks the libvirt daemon socket.
4. **Always pass `--connect qemu:///system`:** Ensures `virsh` queries system-level VMs rather than user-session VMs.

## Build / Packaging Notes
- GUI build deps (compile-time): `Qt6Widgets` dev package + `pkg-config` + `uic-qt6`/`uic` + C++17 compiler.
- Core CLI logic remains stdlib-only at runtime; Qt is only required for `--gui`.
