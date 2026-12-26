//! Power mode and fan readings, which come from the kernel and need no root.
use std::{fs, process::Command};

const PROFILE: &str = "/sys/firmware/acpi/platform_profile";

fn read(path: &str) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// The kernel's own name for the current mode, such as `low-power`.
pub fn power_mode() -> Option<String> {
    read(PROFILE)
}

/// Fan number and speed in RPM.
pub fn fans() -> Vec<(u8, String)> {
    let mut fans = Vec::new();
    for entry in fs::read_dir("/sys/class/hwmon").into_iter().flatten().flatten() {
        let dir = entry.path().display().to_string();
        if read(&format!("{dir}/name")).as_deref() == Some("lenovo_wmi_other") {
            for fan in 1..=2 {
                if let Some(rpm) = read(&format!("{dir}/fan{fan}_input")) {
                    fans.push((fan, rpm));
                }
            }
        }
    }
    fans
}

pub fn set_power(mode: &str) -> Result<(), String> {
    let profile = match mode {
        "quiet" => "power-saver",
        "balanced" | "performance" => mode,
        _ => return Err("power mode must be quiet, balanced or performance".into()),
    };
    // Goes through the desktop's power service, so no root is needed.
    let ok = Command::new("powerprofilesctl").args(["set", profile]).status()
        .map_err(|e| format!("powerprofilesctl: {e}"))?.success();
    if ok { Ok(()) } else { Err("could not change the power mode".into()) }
}
