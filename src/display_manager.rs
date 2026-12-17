use std::process::Command;

pub fn detect_display_manager() -> Option<String> {
    let dms = ["plasmalogin", "sddm", "gdm", "lightdm"];

    for dm in &dms {
        let output = Command::new("systemctl")
            .arg("is-active")
            .arg(format!("{}.service", dm))
            .output();

        if let Ok(out) = output {
            let status = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if status == "active" {
                return Some(dm.to_string());
            }
        }
    }

    let output = Command::new("systemctl")
        .arg("show")
        .arg("display-manager.service")
        .arg("--property=Id")
        .output();

    if let Ok(out) = output {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some(val) = line.strip_prefix("Id=") {
                let id = val.trim();
                if !id.is_empty() {
                    for dm in &dms {
                        if id.contains(dm) {
                            return Some(dm.to_string());
                        }
                    }
                    return Some(id.to_string());
                }
            }
        }
    }

    None
}
