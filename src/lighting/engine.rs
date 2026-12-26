//! Plays patterns on a worker thread, so that a window never waits for the keyboard.
use super::effects::Pattern;
use super::hid::{FeatureIo, Hidraw};
use super::lamparray::LampArray;
use super::Error;
use crate::protocol::Rgb;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const LAMPS: usize = 24;
/// 30 frames a second.
const FRAME: Duration = Duration::from_micros(33_333);
/// How often a still picture is sent again, which also notices waking from sleep.
const REFRESH: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub pattern: Pattern,
    /// 1.0 is normal speed.
    pub speed: f64,
    pub colors: Vec<Rgb>,
    pub paint: [Rgb; LAMPS],
    /// Draw frames for a window to show.
    pub preview: bool,
    /// Show frames on the keyboard.
    pub live: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub frame: [Rgb; LAMPS],
    /// The keyboard is showing the pattern.
    pub live: bool,
    /// Why the keyboard stopped showing it. Reported once.
    pub error: Option<String>,
}

pub struct Engine {
    sender: Option<Sender<Settings>>,
    shared: Arc<Mutex<Snapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start() -> Self {
        Self::with(LampArray::<Hidraw>::open)
    }

    fn with<D: FeatureIo + 'static>(
        open: impl Fn() -> Result<LampArray<D>, Error> + Send + 'static,
    ) -> Self {
        let (sender, receiver) = channel();
        let shared = Arc::new(Mutex::new(Snapshot::default()));
        let worker = shared.clone();
        Engine {
            sender: Some(sender),
            shared,
            thread: Some(std::thread::spawn(move || run(open, &receiver, &worker))),
        }
    }

    pub fn set(&self, settings: Settings) {
        if let Some(sender) = &self.sender {
            // Fails only if the worker has ended, which `snapshot` shows as not live.
            let _ = sender.send(settings);
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut shared = lock(&self.shared);
        let error = shared.error.take();
        Snapshot {
            error,
            ..shared.clone()
        }
    }

    /// Hands the lighting back and waits until that is done.
    pub fn stop(&mut self) {
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock(shared: &Mutex<Snapshot>) -> MutexGuard<'_, Snapshot> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Total time this computer has spent asleep.
fn time_asleep() -> Duration {
    let read = |clock| {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `t` is a valid place for the result.
        unsafe { libc::clock_gettime(clock, &mut t) };
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    };
    let awake = read(libc::CLOCK_MONOTONIC);
    read(libc::CLOCK_BOOTTIME).saturating_sub(awake)
}

fn take<D: FeatureIo>(
    open: &impl Fn() -> Result<LampArray<D>, Error>,
) -> Result<LampArray<D>, Error> {
    let mut array = open()?;
    if array.lamps().len() != LAMPS {
        let found = array.lamps().len();
        return Err(Error::Invalid(format!(
            "expected {LAMPS} lamps, not {found}"
        )));
    }
    array.take_control()?;
    Ok(array)
}

fn run<D: FeatureIo>(
    open: impl Fn() -> Result<LampArray<D>, Error>,
    receiver: &Receiver<Settings>,
    shared: &Mutex<Snapshot>,
) {
    let Ok(mut settings) = receiver.recv() else {
        return;
    };
    let mut array: Option<LampArray<D>> = None;
    let mut frame = [[0; 3]; LAMPS];
    let mut time = 0.0;
    let mut last = Instant::now();
    let mut asleep = time_asleep();
    loop {
        settings = latest(receiver, settings);
        let mut error = None;

        let slept = time_asleep();
        if slept > asleep + Duration::from_secs(1) {
            // The keyboard may have reset while asleep, so start over with it.
            array = None;
        }
        asleep = slept;

        if settings.live && array.is_none() {
            match take(&open) {
                Ok(a) => array = Some(a),
                Err(e) => error = Some(e),
            }
        } else if !settings.live {
            if let Some(mut a) = array.take() {
                error = a.release().err();
            }
        }

        let now = Instant::now();
        // The limit avoids a leap after a pause.
        time += (now - last).min(Duration::from_millis(100)).as_secs_f64() * settings.speed;
        last = now;
        settings
            .pattern
            .render(time, &settings.colors, &settings.paint, &mut frame);
        if let Some(a) = &mut array {
            error = a.set_all(&frame).err();
        }
        if error.is_some() {
            // Dropping the array tries to hand control back.
            array = None;
            settings.live = false;
        }
        {
            let mut shared = lock(shared);
            shared.frame = frame;
            shared.live = array.is_some();
            if let Some(e) = error {
                shared.error = Some(e.to_string());
            }
        }

        let wait = match (settings.pattern.animated(), settings.live, settings.preview) {
            (true, true, _) | (true, _, true) => Some(FRAME.saturating_sub(now.elapsed())),
            (false, true, _) => Some(REFRESH),
            _ => None,
        };
        let next = match wait {
            Some(wait) => receiver.recv_timeout(wait),
            None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match next {
            Ok(new) => settings = new,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(mut a) = array {
        if let Err(e) = a.release() {
            eprintln!("could not hand the lighting back: {e}; run 'legionctl lamps restore'");
        }
    }
}

/// Skips to the newest settings when several are waiting, such as during a drag.
fn latest(receiver: &Receiver<Settings>, settings: Settings) -> Settings {
    receiver.try_iter().last().unwrap_or(settings)
}

#[cfg(test)]
mod tests {
    use super::super::protocol::tests::descriptor;
    use super::*;

    #[derive(Default)]
    struct State {
        lamp: u8,
        live: bool,
        opened: usize,
        frames: usize,
        last: Vec<u8>,
        fail: bool,
    }

    /// A simulated keyboard that can be watched from another thread.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<State>>);

    impl FeatureIo for Fake {
        fn set_feature(&self, r: &[u8]) -> Result<(), Error> {
            let mut s = self.0.lock().unwrap();
            match r[0] {
                2 => s.lamp = r[1],
                4 if s.fail => return Err(Error::Disconnected),
                4 => {
                    s.frames += usize::from(r[2]);
                    s.last = r.to_vec();
                }
                _ => {}
            }
            Ok(())
        }
        fn get_feature(&self, r: &mut [u8]) -> Result<(), Error> {
            if r[0] == 1 {
                r[1] = LAMPS as u8;
            } else {
                r[1] = self.0.lock().unwrap().lamp;
                r[23..28].copy_from_slice(&[255, 255, 255, 1, 1]);
            }
            Ok(())
        }
        fn set_live(&self, live: bool) -> Result<(), Error> {
            self.0.lock().unwrap().live = live;
            Ok(())
        }
    }

    fn engine(fake: &Fake) -> Engine {
        let fake = fake.clone();
        Engine::with(move || {
            fake.0.lock().unwrap().opened += 1;
            LampArray::new(fake.clone(), &descriptor())
        })
    }

    fn settings(pattern: Pattern, preview: bool, live: bool) -> Settings {
        Settings {
            pattern,
            speed: 1.0,
            colors: vec![[255, 0, 0]],
            paint: [[9, 8, 7]; LAMPS],
            preview,
            live,
        }
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "waited for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn preview_never_opens_the_keyboard() {
        let fake = Fake::default();
        let engine = engine(&fake);
        engine.set(settings(Pattern::Rainbow, true, false));
        until("a frame", || engine.snapshot().frame != [[0; 3]; LAMPS]);
        assert!(!engine.snapshot().live);
        assert_eq!(fake.0.lock().unwrap().opened, 0);
    }

    #[test]
    fn plays_live_then_hands_back() {
        let fake = Fake::default();
        let mut engine = engine(&fake);
        engine.set(settings(Pattern::Rainbow, false, true));
        until("ten frames", || fake.0.lock().unwrap().frames >= 10);
        assert!(engine.snapshot().live && fake.0.lock().unwrap().live);
        engine.set(settings(Pattern::Rainbow, true, false));
        until("handback", || !fake.0.lock().unwrap().live);

        engine.set(settings(Pattern::Paint, false, true));
        until("paint", || {
            fake.0.lock().unwrap().last.get(19..23) == Some(&[9, 8, 7, 1])
        });
        engine.stop();
        assert!(!fake.0.lock().unwrap().live, "stopping must hand back");
    }

    #[test]
    fn reports_a_lost_keyboard_once() {
        let fake = Fake::default();
        let engine = engine(&fake);
        fake.0.lock().unwrap().fail = true;
        engine.set(settings(Pattern::Aurora, true, true));
        let mut error = None;
        until("the error", || {
            error = engine.snapshot().error;
            error.is_some()
        });
        assert!(error.unwrap().contains("disconnected"));
        std::thread::sleep(FRAME * 3);
        let after = engine.snapshot();
        assert!(after.error.is_none() && !after.live);
        assert_eq!(fake.0.lock().unwrap().opened, 1, "must not keep retrying");
    }
}
