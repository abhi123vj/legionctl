//! The `legionctl lamps` commands.
use legionctl::keyboard::Keyboard;
use legionctl::lighting::{lamparray::LampArray, layout::Layout, layout::Place, Error};
use legionctl::protocol::{effect_name, Group, Rgb};
use legionctl::signals::{Event, Signals};
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

/// Magenta uses two channels, so one weak channel cannot hide a lamp.
const TEST_COLOR: Rgb = [255, 0, 255];
const RECOVERY: &str = "\
If the lighting ever stays stuck, run 'legionctl lamps restore'. If that fails too,
shut down, unplug the charger for 10 seconds and start again. Nothing sent is stored.";

pub fn run(args: &[&str]) -> Result<(), String> {
    match args {
        [] => show(None),
        ["--layout", file] => show(Some(file)),
        ["test"] => test(None),
        ["test", "--save", file] => test(Some(file)),
        ["restore"] => restore(),
        _ => Err("use: legionctl lamps [--layout FILE | test [--save FILE] | restore]".into()),
    }
}

fn text(e: Error) -> String {
    e.to_string()
}

fn show(mapping: Option<&str>) -> Result<(), String> {
    let array = LampArray::open().map_err(text)?;
    let mut layout = Layout::strips(array.lamps());
    if let Some(file) = mapping {
        let mapping = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        layout.load(&mapping).map_err(text)?;
    }
    let a = array.attributes();
    let [w, h, d] = a.bounds.map(mm);
    println!("Device:           {} (048d:c195)", array.device().name);
    println!("Node:             {}", array.device().node);
    println!("Lamps:            {}", a.lamp_count);
    println!("Size:             {w} x {h} x {d} mm");
    println!(
        "Kind:             {}",
        if a.kind == 1 {
            "keyboard".into()
        } else {
            a.kind.to_string()
        }
    );
    println!("Update interval:  {} us at least", a.min_update_us);
    println!("Lamps per report: {}", array.reports().slots());
    for (name, id, len) in array.reports().summary() {
        println!("Report {id}:         {name}, {len} bytes");
    }
    println!(
        "\nLamp   X mm   Y mm  Latency us  Purpose  Levels R/G/B/I  Settable  Key   Row Col  Label"
    );
    for (i, l) in array.lamps().iter().enumerate() {
        let [r, g, b, n] = l.levels;
        let place = match layout.place(i) {
            Some(p) => format!("{:>3} {:>3}  {}", p.row, p.column, p.label),
            None => "  ?   ?".into(),
        };
        println!(
            "{:>4}  {:>5}  {:>5}  {:>10}  {:>7}  {:>14}  {:>8}  {:>4}  {}",
            l.id,
            mm(l.position[0]),
            mm(l.position[1]),
            l.latency_us,
            l.purposes,
            format!("{r}/{g}/{b}/{n}"),
            if l.programmable { "yes" } else { "no" },
            if l.key == 0 {
                "none".into()
            } else {
                format!("{:#04x}", l.key)
            },
            place.trim_end()
        );
    }
    match array.device().keyboard.shown() {
        Ok(shown) => {
            println!("\nShowing now, lamp 0 first, after brightness:");
            for row in shown.chunks(8) {
                let row: Vec<_> = row
                    .iter()
                    .map(|(_, [r, g, b])| format!("{r:02x}{g:02x}{b:02x}"))
                    .collect();
                println!("  {}", row.join(" "));
            }
        }
        Err(e) => println!("\nShowing now: unavailable ({e})"),
    }
    match Firmware::read() {
        Ok(f) => println!("Stored firmware lighting: {f}"),
        Err(e) => println!("Stored firmware lighting: unavailable ({e})"),
    }
    Ok(())
}

fn mm(um: u32) -> String {
    format!("{:.1}", f64::from(um) / 1000.0)
}

/// The lighting stored in the keyboard, read before and after a test to show that
/// the test left it alone.
#[derive(PartialEq)]
struct Firmware {
    profile: u8,
    brightness: u8,
    groups: Vec<Group>,
}

impl Firmware {
    fn read() -> Result<Self, String> {
        let kb = Keyboard::open()?;
        Ok(Firmware {
            profile: kb.profile()?,
            brightness: kb.brightness()?,
            groups: kb.groups()?,
        })
    }
}

impl std::fmt::Display for Firmware {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let effects: Vec<_> = self.groups.iter().map(|g| effect_name(g.mode)).collect();
        write!(
            f,
            "profile {}, brightness {}/9, {}",
            self.profile,
            self.brightness,
            effects.join(" + ")
        )
    }
}

fn restore() -> Result<(), String> {
    LampArray::open()
        .and_then(|mut a| a.release())
        .map_err(text)?;
    println!("Told the keyboard to run its own lighting again.");
    Ok(())
}

enum Answer {
    Line(String),
    Stop,
}

/// Reads a line, or notices Ctrl+C while waiting. Bypasses std's buffering, which
/// would hide input from the wait.
fn ask(signals: &Signals, prompt: &str) -> io::Result<Answer> {
    print!("{prompt}");
    io::stdout().flush()?;
    if signals.wait(Some(libc::STDIN_FILENO), None)? == Event::Signal {
        println!();
        return Ok(Answer::Stop);
    }
    let mut buffer = [0u8; 256];
    // SAFETY: the length passed is the buffer's own.
    let n = unsafe { libc::read(libc::STDIN_FILENO, buffer.as_mut_ptr().cast(), buffer.len()) };
    match n {
        ..=-1 => Err(io::Error::last_os_error()),
        0 => Ok(Answer::Stop),
        n => Ok(Answer::Line(
            String::from_utf8_lossy(&buffer[..n as usize])
                .trim()
                .to_string(),
        )),
    }
}

fn test(save: Option<&str>) -> Result<(), String> {
    if !io::stdin().is_terminal() {
        return Err("the lamp test needs a terminal, so that you can answer".into());
    }
    if let Some(file) = save.filter(|f| Path::new(f).exists()) {
        return Err(format!("{file} already exists; choose another name"));
    }
    let mut array = LampArray::open().map_err(text)?;
    let before = Firmware::read()?;
    println!("Stored firmware lighting: {before}");
    if before.brightness == 0 {
        println!("The keyboard brightness is 0, so the test may not be visible.");
    }
    println!(
        "\nThis lights one of {} zones at a time in magenta, with the rest off.\n{RECOVERY}\n\n\
         For each zone, type its row (1 is the back, near the screen), its column (1 is the\n\
         left) and optionally the keys it lights, such as: 1 1 Esc F1 F2\n\
         Enter alone skips a zone, b goes back, and q or Ctrl+C stops.\n",
        array.lamps().len()
    );
    // From here Ctrl+C cannot end the process before the lighting is handed back.
    let signals = Signals::catch().map_err(|e| e.to_string())?;
    match ask(&signals, "Press Enter to start, or q to leave: ") {
        Ok(Answer::Line(line)) if line.is_empty() => {}
        Ok(_) => return Err("stopped before changing any lighting".into()),
        Err(e) => return Err(e.to_string()),
    }

    let mut layout = Layout::new(array.lamps());
    let result = walk(&mut array, &signals, &mut layout);
    let released = array.release();
    match &released {
        Ok(()) => println!(
            "\nControl handed back to the keyboard. Check that its usual lighting is showing."
        ),
        Err(e) => println!("\nCould not hand control back: {e}\n{RECOVERY}"),
    }
    match Firmware::read() {
        Ok(after) if after == before => println!("Stored firmware lighting is unchanged: {after}"),
        Ok(after) => println!("WARNING: stored firmware lighting now differs: {after}"),
        Err(e) => println!("Could not re-read the stored firmware lighting: {e}"),
    }
    if layout.mapped() > 0 {
        println!(
            "\nMapped {} of {} zones:\n{layout}",
            layout.mapped(),
            array.lamps().len()
        );
        if let Some(file) = save {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)
                .and_then(|mut f| f.write_all(layout.to_string().as_bytes()))
                .map_err(|e| format!("{file}: {e}"))?;
            println!("Saved to {file}");
        }
    }
    result.and(released.map_err(text))
}

fn walk(array: &mut LampArray, signals: &Signals, layout: &mut Layout) -> Result<(), String> {
    let count = array.lamps().len();
    array.take_control().map_err(text)?;
    let mut lamp = 0;
    while lamp < count {
        array.fill([0; 3]).map_err(text)?;
        array.set_lamp(lamp as u16, TEST_COLOR).map_err(text)?;
        std::thread::sleep(Duration::from_millis(50));
        // LEDs count from 1 on the vendor interface and lamps from 0 here.
        let lit: Vec<_> = (array.device().keyboard.shown()?.iter())
            .filter(|(_, color)| *color != [0; 3])
            .map(|(led, _)| usize::from(*led).saturating_sub(1))
            .collect();
        if lit != [lamp] {
            println!("  The keyboard reports these zones lit instead: {lit:?}");
        }
        let prompt = format!("Zone {lamp} ({} of {count}): ", lamp + 1);
        match ask(signals, &prompt).map_err(|e| e.to_string())? {
            Answer::Stop => return Err("stopped early".into()),
            Answer::Line(line) => match line.as_str() {
                "q" => return Err("stopped early".into()),
                "b" => lamp = lamp.saturating_sub(1),
                "" => lamp += 1,
                line => match Place::parse(line).and_then(|p| layout.set(lamp, Some(p))) {
                    Ok(()) => lamp += 1,
                    Err(e) => println!("  {e}"),
                },
            },
        }
    }
    Ok(())
}
