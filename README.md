# marias-vfio-switch

A lightweight, zero-external-dependency Rust CLI for inspecting Linux hardware topology, auditing single-GPU VFIO readiness, and generating safe libvirt passthrough hooks and XML configs.

## Features
- **Zero External Dependencies:** Built strictly on the Rust standard library (`std::fs`, `std::process`, `std::io`) with sub-second compile times.
- **Sysfs Hardware & IOMMU Scanner:** Detects PCIe GPUs, active kernel drivers, companion audio controllers, and active systemd display managers (`plasmalogin`, `sddm`, `gdm`, `lightdm`).
- **Pre-Flight Safety Audit:** Verifies IOMMU group isolation, `vfio-pci` module availability, `virtqemud`/`libvirtd` status, and SELinux enforcement mode.
- **Interactive USB Peripheral Picker:** Automatically tags internal motherboard controllers (`[internal]`) and generates `<hostdev>` XML only for your chosen devices.
- **Safe Hook Generator:** Outputs `start.sh` and `revert.sh` into `./generated/` featuring `multi-user.target` isolation, NVIDIA module unload retry loops with safety aborts, and PCIe bus rescanning on revert.

## Quick Start
```bash
cargo run
```
