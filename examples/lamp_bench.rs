//! Measures real update speed. Takes over the keyboard lighting for about 20 seconds,
//! then hands it back. Stores nothing in the keyboard. Ctrl+C stops it early.
//!
//!     cargo run --release --example lamp_bench
use legionctl::lighting::lamparray::LampArray;
use legionctl::signals::{Event, Signals};
use std::time::{Duration, Instant};

fn cpu_time() -> Duration {
    // SAFETY: getrusage fills the zeroed struct it is given.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let time = |t: libc::timeval| {
        Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64)
    };
    time(usage.ru_utime) + time(usage.ru_stime)
}

/// Returns false when stopped by a signal.
fn run(array: &mut LampArray, signals: &Signals, fps: Option<u32>) -> Result<bool, String> {
    const LENGTH: Duration = Duration::from_secs(6);
    let count = array.lamps().len();
    let mut colors = vec![[0u8; 3]; count];
    let mut times = Vec::with_capacity(20_000);
    let (start, cpu) = (Instant::now(), cpu_time());
    let mut late = 0;
    while start.elapsed() < LENGTH && times.len() < times.capacity() {
        let phase = start.elapsed().as_millis() as usize / 8;
        for (i, c) in colors.iter_mut().enumerate() {
            // A slow blue ramp; gentle on the eyes at any frame rate.
            let v = (phase + i * 512 / count) % 512;
            *c = [0, 0, v.min(511 - v) as u8 / 2];
        }
        let sent = Instant::now();
        array.set_all(&colors).map_err(|e| e.to_string())?;
        times.push(sent.elapsed());
        let next = fps.map_or(start, |f| {
            start + Duration::from_secs(1) * times.len() as u32 / f
        });
        let wait = next.saturating_duration_since(Instant::now());
        late += u32::from(fps.is_some() && wait.is_zero());
        if signals.wait(None, Some(wait)).map_err(|e| e.to_string())? == Event::Signal {
            return Ok(false);
        }
    }
    let (wall, cpu) = (start.elapsed(), cpu_time() - cpu);
    times.sort();
    let ms = |t: Duration| t.as_secs_f64() * 1000.0;
    println!(
        "{:>8}: {:6.1} frames/s, frame median {:.2} ms, 99% {:.2} ms, max {:.2} ms, late {late}, CPU {:.2}%",
        fps.map_or("unpaced".into(), |f| format!("{f} fps")),
        times.len() as f64 / wall.as_secs_f64(),
        ms(times[times.len() / 2]),
        ms(times[times.len() * 99 / 100]),
        ms(times[times.len() - 1]),
        100.0 * cpu.as_secs_f64() / wall.as_secs_f64(),
    );
    Ok(true)
}

fn main() -> Result<(), String> {
    let started = Instant::now();
    let mut array = LampArray::open().map_err(|e| e.to_string())?;
    println!(
        "Found {} lamps in {:.1} ms",
        array.lamps().len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    let signals = Signals::catch().map_err(|e| e.to_string())?;
    array.take_control().map_err(|e| e.to_string())?;
    let mut result = Ok(true);
    for fps in [Some(30), Some(60), None] {
        result = run(&mut array, &signals, fps);
        if !matches!(result, Ok(true)) {
            break;
        }
    }
    array
        .release()
        .map_err(|e| format!("could not hand control back: {e}; run 'legionctl lamps restore'"))?;
    println!("Control handed back to the keyboard.");
    result.map(|_| ())
}
