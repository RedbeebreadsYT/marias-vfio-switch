# Architecture & Developer Guide (`marias-vfio-switch`)

## Design Philosophy
- **Zero External Dependencies (Core CLI):** All hardware scanning, pre-flight auditing, hook generation, and libvirt orchestration rely exclusively on the Rust standard library (`std::fs`, `std::process`, `std::io`).
- **Safety First:** Read-only operations by default (`scan` / `--status`). Mutating actions (`--install`) always create timestamped backups in `./backups/` before touching `/etc/libvirt/hooks`.

## Module Map (`src/`)
- `src/main.rs`: CLI argument router (`scan`, `--install <vm>`, `--launch <vm>`, `--status`, `--help`) and workflow orchestration.
- `src/iommu.rs`: Verifies `/sys/kernel/iommu_groups` presence and counts active IOMMU groups.
- `src/pci.rs`: Scans `/sys/bus/pci/devices` for display controllers (`0x030000`, `0x030200`), resolves active drivers (`nvidia`, `amdgpu`, `i915`, `xe`), and collects all sibling PCI devices sharing the GPU's IOMMU group.
- `src/display_manager.rs`: Detects the active display manager (`plasmalogin`, `sddm`, `gdm`, `lightdm`) from systemd.
- `src/preflight.rs`: Validates IOMMU group isolation (ensuring only display + audio devices share the group), `vfio-pci` module availability, `virtqemud`/`libvirtd` status, and SELinux enforcement mode (`getenforce`).
- `src/usb.rs`: Scans `/sys/bus/usb/devices` (skipping hubs `0x09`), tags internal motherboard controllers (`0x048d`, Bluetooth radios) as `[internal]`, and provides interactive selection.
- `src/generator.rs`: Generates `start.sh`, `revert.sh`, `libvirt-usb.xml`, and `libvirt-pci.xml` into `./generated/`.
- `src/installer.rs`: Root-checked deployment of hooks to `/etc/libvirt/hooks/qemu.d/<vm>/prepare/begin/start.sh` and `release/end/revert.sh` (`0755`), applying `chcon -R -t bin_t` when SELinux is enforcing.
- `src/launcher.rs`: Queries `qemu:///system` via `virsh`, verifies hook installation, and starts the target VM after a 3-second countdown.

## Critical Kernel & Libvirt Rules (Do Not Break)
1. **Never hardcode `sddm`:** Modern KDE Plasma uses `plasmalogin`. Always use `systemctl isolate multi-user.target` on start and `systemctl isolate graphical.target` on revert.
2. **Sysfs Unbind Requires Bus ID:** Write the PCI bus address (`0000:01:00.0`)—never the driver name—to `/sys/bus/pci/devices/<addr>/driver/unbind`.
3. **Never call `virsh` inside libvirt hooks:** Calling `virsh` from `start.sh` or `revert.sh` deadlocks the libvirt daemon socket.
4. **Always pass `--connect qemu:///system`:** Ensures `virsh` queries system-level VMs rather than user-session VMs.

## Roadmap: v0.9 Tauri v2 GUI (Completed)
- Wrap existing `iommu`, `pci`, `preflight`, `usb`, `generator`, `installer`, and `launcher` functions into `#[tauri::command]` endpoints.
- Added native desktop password dialog integration via `pkexec` for secure installation (`--install`), uninstallation (`--uninstall`), and bare-metal VM launching (`--launch`).
