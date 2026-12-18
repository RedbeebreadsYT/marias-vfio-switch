#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* Rust -> C++ entry point */
int marias_gui_run(void);

/* C++ -> Rust callbacks (implemented in src/gui.rs) */
const char *rust_get_system_report_json(void);
const char *rust_get_usb_devices_json(void);
const char *rust_get_vms_json(void);
const char *rust_load_gpu_config_json(void);
const char *rust_save_gpu_config_json(const char *selected_json);
const char *rust_generate_configs(const char *usb_indices_json, const char *gpu_addresses_json);
const char *rust_install_vm(const char *vm_name);
const char *rust_uninstall_vm(const char *vm_name);
const char *rust_launch_vm(const char *vm_name);
const char *rust_load_log_config_json(void);
const char *rust_save_log_config(const char *dir, int enabled);
const char *rust_flush_logs(const char *dir, const char *content, int overwrite);
const char *rust_list_editable_files_json(const char *vm_name);
const char *rust_read_text_file(const char *path);
const char *rust_write_text_file(const char *path, const char *content);
const char *vfio_list_editable_files(void);
const char *vfio_load_file(const char *path);
const char *vfio_save_file(const char *path, const char *content);
const char *rust_get_nested_virtualization_status_json(void);
const char *rust_set_nested_virtualization(int enabled);
const char *vfio_check_updates(void);
const char *vfio_reset_defaults(void);
char *vfio_list_drives(void);
char *vfio_save_drive_config(const char *json);
char *vfio_mount_drive(const char *device);
char *vfio_fix_and_mount_drives(void);
void rust_free_string(const char *ptr);

#ifdef __cplusplus
}
#endif


