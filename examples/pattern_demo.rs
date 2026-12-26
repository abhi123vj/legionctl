//! Plays every live pattern on the real keyboard for two seconds each, then hands the
//! lighting back. Checks that the keyboard shows what was sent. Stores nothing.
//!
//!     cargo run --release --example pattern_demo
use legionctl::keyboard::Keyboard;
use legionctl::lighting::effects::{sample, Pattern};
use legionctl::lighting::engine::{Engine, Settings, LAMPS};
use legionctl::protocol::Rgb;
use legionctl::signals::{Event, Signals};
use std::time::Duration;

fn main() -> Result<(), String> {
    let signals = Signals::catch().map_err(|e| e.to_string())?;
    let keyboard = Keyboard::open()?;
    let brightness = f64::from(keyboard.brightness()?) / 9.0;
    let colors: Vec<Rgb> = vec![[0, 255, 140], [0, 90, 255], [170, 0, 255]];
    let paint = std::array::from_fn(|i| sample(&colors, i as f64 / LAMPS as f64));
    let mut engine = Engine::start();
    'all: for pattern in Pattern::ALL {
        engine.set(Settings {
            pattern,
            speed: 1.0,
            colors: colors.clone(),
            paint,
            preview: false,
            live: true,
        });
        let (mut lit, mut worst) = (0, 0);
        for step in 0..20 {
            let wait = Some(Duration::from_millis(100));
            if signals.wait(None, wait).map_err(|e| e.to_string())? == Event::Signal {
                break 'all;
            }
            let sent = engine.snapshot();
            if let Some(e) = sent.error {
                return Err(e);
            }
            let shown = keyboard.shown()?;
            if step < 5 {
                continue; // the first pattern needs a moment to take control
            }
            lit += shown.iter().filter(|(_, c)| *c != [0; 3]).count();
            for ((_, shown), sent) in shown.iter().zip(sent.frame) {
                for (a, b) in shown.iter().zip(sent) {
                    worst = worst.max((f64::from(*a) - f64::from(b) * brightness).abs() as u32);
                }
            }
        }
        let name = pattern.name();
        println!(
            "{name:<12} average {:>4.1} strips lit, largest difference {worst} of 255",
            lit as f64 / 15.0
        );
    }
    engine.stop();
    println!("Control handed back to the keyboard.");
    Ok(())
}
