mod keyboard;
mod protocol;

use keyboard::Keyboard;
use protocol::*;
use std::{env, fs, process::{Command, ExitCode}};

const HELP: &str = "\
legionctl - Lenovo Legion 5 15IAX10 keyboard light and power modes

  legionctl status                       show lighting, power mode and fans
  legionctl color COLOR                  one steady colour (red, ff8800, ...)
  legionctl effect NAME [SPEED] [COLOR]...
                                         screw rainbow change pulse wave smooth
                                         SPEED is 1 to 3; up to 4 colours,
                                         or none for random colours
  legionctl brightness 0-9               0 turns the light off
  legionctl power quiet|balanced|performance";

const PROFILE: &str = "/sys/firmware/acpi/platform_profile";

fn read(path: &str) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn status() -> Result<(), String> {
    println!("Power mode:  {}", read(PROFILE).unwrap_or_else(|| "unavailable".into()));
    for entry in fs::read_dir("/sys/class/hwmon").into_iter().flatten().flatten() {
        let dir = entry.path().display().to_string();
        if read(&format!("{dir}/name")).as_deref() == Some("lenovo_wmi_other") {
            for fan in 1..=2 {
                if let Some(rpm) = read(&format!("{dir}/fan{fan}_input")) {
                    println!("Fan {fan}:       {rpm} RPM");
                }
            }
        }
    }
    let kb = Keyboard::open()?;
    println!("Brightness:  {}/9", kb.brightness()?);
    println!("Profile:     {}", kb.profile()?);
    for g in kb.groups()? {
        let colors: Vec<_> = g.colors.iter().map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}")).collect();
        let colors = if colors.is_empty() { "automatic colours".into() } else { colors.join(" ") };
        println!("Effect:      {}, speed {}, {colors}, {} zones", effect_name(g.mode), g.speed, g.leds.len());
    }
    Ok(())
}

fn effect(name: &str, rest: &[&str]) -> Result<Group, String> {
    let mode = EFFECTS.iter().find(|e| e.0 == name && name != "static")
        .ok_or_else(|| format!("unknown effect '{name}'"))?.1;
    let (speed, colors) = match rest {
        [s, tail @ ..] if s.len() == 1 => match s.parse() {
            Ok(n @ 1..=3) => (n, tail),
            _ => return Err("speed must be 1, 2 or 3".into()),
        },
        _ => (2, rest),
    };
    let colors = colors.iter().map(|c| parse_color(c)).collect::<Result<Vec<_>, _>>()?;
    if colors.len() > 4 {
        return Err("use at most 4 colours".into());
    }
    if !colors.is_empty() && matches!(name, "screw" | "rainbow") {
        return Err(format!("'{name}' has fixed colours"));
    }
    Ok(Group::effect(mode, speed, colors))
}

fn power(mode: &str) -> Result<(), String> {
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

fn run(args: &[&str]) -> Result<(), String> {
    match args {
        [] | ["help" | "-h" | "--help"] => println!("{HELP}"),
        ["status"] => status()?,
        ["color" | "colour", c] => {
            let group = Group::effect(0x0B, 2, vec![parse_color(c)?]);
            Keyboard::open()?.set_groups(&[group])?;
        }
        ["effect", name, rest @ ..] => {
            let group = effect(name, rest)?;
            Keyboard::open()?.set_groups(&[group])?;
        }
        ["brightness", n] => match n.parse() {
            Ok(level @ 0..=9) => Keyboard::open()?.set_brightness(level)?,
            _ => return Err("brightness must be 0 to 9".into()),
        },
        ["power", mode] => power(mode)?,
        _ => return Err(format!("did not understand that command\n\n{HELP}")),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("legionctl: {e}");
            ExitCode::FAILURE
        }
    }
}
