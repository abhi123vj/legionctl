//! A LampArray device: enumeration, taking and returning control, colour updates.
use super::hid::{FeatureIo, Hidraw};
use super::protocol::{ArrayAttributes, Channels, Lamp, Reports};
use super::Error;
use crate::protocol::Rgb;
use std::time::{Duration, Instant};

/// Far above any keyboard; stops a corrupt reply from causing a huge loop.
const MAX_LAMPS: u16 = 1024;
const MAX_INTERVAL_US: u32 = 1_000_000;
const RELEASE_TRIES: u32 = 3;
/// Time allowed for each AutonomousMode change to take effect.
const MODE_SETTLE: Duration = Duration::from_millis(50);

pub struct LampArray<D: FeatureIo = Hidraw> {
    device: D,
    reports: Reports,
    attributes: ArrayAttributes,
    lamps: Vec<Lamp>,
    /// Reused for every update, so sending a frame never allocates.
    buffer: Vec<u8>,
    in_control: bool,
    next_update: Option<Instant>,
}

impl LampArray<Hidraw> {
    pub fn open() -> Result<Self, Error> {
        let device = Hidraw::open()?;
        let descriptor = device.descriptor.clone();
        Self::new(device, &descriptor)
    }
}

impl<D: FeatureIo> LampArray<D> {
    /// Reads the attributes of the array and of every lamp. Changes no lighting.
    pub fn new(device: D, descriptor: &[u8]) -> Result<Self, Error> {
        let reports = Reports::parse(descriptor)?;
        let mut reply = reports.attributes_request();
        device.get_feature(&mut reply)?;
        let attributes = reports.decode_attributes(&reply)?;
        if !(1..=MAX_LAMPS).contains(&attributes.lamp_count) {
            return Err(Error::Reply(format!("{} lamps", attributes.lamp_count)));
        }
        if attributes.min_update_us > MAX_INTERVAL_US {
            return Err(Error::Reply("update interval is too long".into()));
        }

        let mut lamps = Vec::with_capacity(attributes.lamp_count.into());
        let mut reply = reports.lamp_response();
        for id in 0..attributes.lamp_count {
            device.set_feature(&reports.encode_lamp_request(id))?;
            device.get_feature(&mut reply)?;
            let lamp = reports.decode_lamp(&reply)?;
            // A device answers for lamp 0 when it rejects an ID, so this must be checked.
            if lamp.id != id {
                return Err(Error::Reply(format!("lamp {} for {id}", lamp.id)));
            }
            lamps.push(lamp);
        }
        Ok(LampArray {
            buffer: vec![0; reports.max_len()],
            device,
            reports,
            attributes,
            lamps,
            in_control: false,
            next_update: None,
        })
    }

    pub fn device(&self) -> &D {
        &self.device
    }

    pub fn reports(&self) -> &Reports {
        &self.reports
    }

    pub fn attributes(&self) -> &ArrayAttributes {
        &self.attributes
    }

    pub fn lamps(&self) -> &[Lamp] {
        &self.lamps
    }

    /// Stops the firmware's effects so that this program can set lamps.
    /// Dropping the value hands control back, but a killed process cannot do that.
    pub fn take_control(&mut self) -> Result<(), Error> {
        // Set first: if a request fails half way, dropping must still hand control back.
        self.in_control = true;
        self.device.set_live(true)?;
        // The ITE 8258 can run its own effect while AutonomousMode is already off, and then
        // turning it off again does nothing (26.10.1). Turning it on first forces a change.
        for autonomous in [true, false] {
            let report = self.reports.encode_control(&mut self.buffer, autonomous)?;
            self.device.set_feature(report)?;
            std::thread::sleep(MODE_SETTLE);
        }
        self.updated();
        Ok(())
    }

    /// Hands the lamps back to the firmware: AutonomousMode on (HID Usage Tables 26.6 and
    /// 26.10.1), then the vendor switch back to the stored profile. Safe to repeat.
    pub fn release(&mut self) -> Result<(), Error> {
        let report = self.reports.encode_control(&mut self.buffer, true)?;
        let mut tries = 1;
        loop {
            // Always attempt both, since either one may help on its own.
            let autonomous = self.device.set_feature(report);
            let stored = self.device.set_live(false);
            match autonomous.and(stored) {
                Ok(()) => {
                    self.in_control = false;
                    return Ok(());
                }
                Err(Error::Disconnected) => {
                    // There is nothing left to hand back to.
                    self.in_control = false;
                    return Err(Error::Disconnected);
                }
                Err(e) if tries == RELEASE_TRIES => return Err(e),
                Err(_) => tries += 1,
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Sets one lamp and leaves the others alone.
    pub fn set_lamp(&mut self, id: u16, color: Rgb) -> Result<(), Error> {
        self.set_lamps(&[(id, color)])
    }

    /// Sets several lamps, shown together. May sleep to respect the update interval.
    pub fn set_lamps(&mut self, updates: &[(u16, Rgb)]) -> Result<(), Error> {
        for (i, (id, _)) in updates.iter().enumerate() {
            if usize::from(*id) >= self.lamps.len() {
                return Err(Error::Invalid(format!("there is no lamp {id}")));
            }
            if updates[..i].iter().any(|(other, _)| other == id) {
                return Err(Error::Invalid(format!("lamp {id} is listed twice")));
            }
        }
        self.send(updates.len(), |i| updates[i])
    }

    /// Sets every lamp; `colors[n]` is for lamp `n`. May sleep like `set_lamps`.
    pub fn set_all(&mut self, colors: &[Rgb]) -> Result<(), Error> {
        if colors.len() != self.lamps.len() {
            return Err(Error::Invalid(format!(
                "{} colours for {} lamps",
                colors.len(),
                self.lamps.len()
            )));
        }
        self.send(colors.len(), |i| (i as u16, colors[i]))
    }

    /// Sets every lamp to one colour with a single report.
    pub fn fill(&mut self, color: Rgb) -> Result<(), Error> {
        self.ready()?;
        // One range shares one set of levels, so use those of the first lamp.
        let channels = channels(&self.lamps[0], color);
        let last = self.attributes.lamp_count - 1;
        let report = self
            .reports
            .encode_range(&mut self.buffer, 0, last, channels)?;
        self.device.set_feature(report)?;
        self.updated();
        Ok(())
    }

    fn send(&mut self, count: usize, update: impl Fn(usize) -> (u16, Rgb)) -> Result<(), Error> {
        self.ready()?;
        let slots = self.reports.slots();
        let mut first = 0;
        while first < count {
            let end = (first + slots).min(count);
            let lamps = &self.lamps;
            let chunk = (first..end).map(|i| {
                let (id, color) = update(i);
                (id, channels(&lamps[usize::from(id)], color))
            });
            let report = self
                .reports
                .encode_multi(&mut self.buffer, chunk, end == count)?;
            self.device.set_feature(report)?;
            first = end;
        }
        self.updated();
        Ok(())
    }

    fn ready(&self) -> Result<(), Error> {
        if !self.in_control {
            return Err(Error::Invalid("the firmware controls the lamps".into()));
        }
        if let Some(wait) = self
            .next_update
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            std::thread::sleep(wait);
        }
        Ok(())
    }

    fn updated(&mut self) {
        let interval = Duration::from_micros(self.attributes.min_update_us.into());
        self.next_update = Some(Instant::now() + interval);
    }
}

impl<D: FeatureIo> Drop for LampArray<D> {
    fn drop(&mut self) {
        if self.in_control {
            // Nothing useful can be done here if this fails; `legionctl lamps restore` can.
            let _ = self.release();
        }
    }
}

/// Scales 8-bit colour to the lamp's levels. A device ignores a whole report if any
/// channel is above the lamp's level count, so intensity is the count itself.
fn channels(lamp: &Lamp, color: Rgb) -> Channels {
    let scale = |i: usize| {
        let max = u32::from(lamp.levels[i]);
        ((u32::from(color[i]) * max + 127) / 255) as u8
    };
    [scale(0), scale(1), scale(2), lamp.levels[3]]
}

#[cfg(test)]
mod tests {
    use super::super::protocol::tests::{descriptor, hex, ATTRIBUTES};
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::io;
    use std::rc::Rc;

    /// X positions reported by a real 15IAX10, in micrometres. Y is always 99000.
    const X: [u32; 24] = [
        9000, 20600, 31600, 44900, 57100, 69600, 85200, 94200, 109200, 121700, 134200, 150200,
        161200, 178200, 194000, 214900, 225900, 240800, 253300, 263400, 272100, 294500, 317300,
        324400,
    ];

    /// A simulated keyboard that follows the specification's rules.
    struct Fake {
        attributes: RefCell<Vec<u8>>,
        next: Cell<u16>,
        /// Answers every request with this lamp.
        stuck: Cell<Option<u16>>,
        autonomous: Cell<bool>,
        /// The firmware is still drawing, whatever `autonomous` says.
        firmware_draws: Cell<bool>,
        live: Cell<bool>,
        shown: RefCell<Vec<[u8; 4]>>,
        pending: RefCell<Vec<[u8; 4]>>,
        sent: RefCell<Vec<Vec<u8>>>,
        /// Error number for the next writes, and how many of them fail.
        fail: Cell<(i32, u32)>,
    }

    #[derive(Clone)]
    struct Shared(Rc<Fake>);

    impl FeatureIo for Shared {
        fn set_feature(&self, r: &[u8]) -> Result<(), Error> {
            let f = &self.0;
            let (errno, left) = f.fail.get();
            if left > 0 {
                f.fail.set((errno, left - 1));
                return Err(io::Error::from_raw_os_error(errno).into());
            }
            f.sent.borrow_mut().push(r.to_vec());
            match r[0] {
                2 => f.next.set(u16::from_le_bytes([r[1], r[2]])),
                4 => {
                    assert!(!f.autonomous.get(), "update while the firmware has control");
                    let mut pending = f.pending.borrow_mut();
                    for i in 0..r[1] as usize {
                        let id = u16::from_le_bytes([r[3 + 2 * i], r[4 + 2 * i]]);
                        let c: [u8; 4] = r[19 + 4 * i..23 + 4 * i].try_into().unwrap();
                        assert!(c[3] <= 1, "intensity above its level count");
                        pending[id as usize] = c;
                    }
                    if r[2] & 1 == 1 {
                        f.shown.borrow_mut().clone_from(&pending);
                    }
                }
                5 => {
                    assert!(!f.autonomous.get());
                    let c: [u8; 4] = r[6..10].try_into().unwrap();
                    f.pending.borrow_mut()[r[2] as usize..=r[4] as usize].fill(c);
                    f.shown.borrow_mut().clone_from(&f.pending.borrow());
                }
                6 => {
                    let on = r[1] == 1;
                    if f.autonomous.replace(on) != on {
                        f.firmware_draws.set(on);
                    }
                }
                id => panic!("unexpected report {id}"),
            }
            Ok(())
        }

        fn get_feature(&self, r: &mut [u8]) -> Result<(), Error> {
            let f = &self.0;
            match r[0] {
                1 => r.copy_from_slice(&f.attributes.borrow()),
                3 => {
                    let id = f.stuck.get().unwrap_or(f.next.get());
                    f.next.set((id + 1) % 24);
                    r[1..3].copy_from_slice(&id.to_le_bytes());
                    let values = [X[id as usize % 24], 99_000, 1_000, 4_000, 1];
                    for (i, v) in values.iter().enumerate() {
                        r[3 + 4 * i..7 + 4 * i].copy_from_slice(&u32::to_le_bytes(*v));
                    }
                    r[23..29].copy_from_slice(&[255, 255, 255, 1, 1, 0]);
                }
                id => panic!("unexpected read of report {id}"),
            }
            Ok(())
        }

        fn set_live(&self, live: bool) -> Result<(), Error> {
            self.0.live.set(live);
            Ok(())
        }
    }

    fn fake() -> Shared {
        Shared(Rc::new(Fake {
            attributes: RefCell::new(hex(ATTRIBUTES)),
            next: Cell::new(0),
            stuck: Cell::new(None),
            autonomous: Cell::new(true),
            firmware_draws: Cell::new(true),
            live: Cell::new(false),
            shown: RefCell::new(vec![[0; 4]; 24]),
            pending: RefCell::new(vec![[0; 4]; 24]),
            sent: RefCell::default(),
            fail: Cell::new((0, 0)),
        }))
    }

    fn open(f: &Shared) -> Result<LampArray<Shared>, Error> {
        LampArray::new(f.clone(), &descriptor())
    }

    #[test]
    fn enumerates_all_lamps_without_touching_the_lighting() {
        let f = fake();
        let array = open(&f).unwrap();
        assert_eq!(array.lamps().len(), 24);
        for (i, lamp) in array.lamps().iter().enumerate() {
            assert_eq!((lamp.id as usize, lamp.position[0]), (i, X[i]));
            assert_eq!(lamp.levels, [255, 255, 255, 1]);
            assert!(lamp.programmable);
        }
        drop(array);
        assert!(f.0.sent.borrow().iter().all(|r| r[0] == 2));
    }

    #[test]
    fn rejects_bad_enumeration_replies() {
        let f = fake();
        f.0.stuck.set(Some(0));
        assert!(matches!(open(&f), Err(Error::Reply(_))));
        f.0.stuck.set(None);
        for (at, bytes) in [
            (1, &[0u8, 0][..]),              // no lamps
            (1, &[0xFF, 0xFF]),              // far too many
            (19, &[0xFF, 0xFF, 0xFF, 0x7F]), // 36 minute interval
        ] {
            let mut a = hex(ATTRIBUTES);
            a[at..at + bytes.len()].copy_from_slice(bytes);
            f.0.attributes.replace(a);
            assert!(matches!(open(&f), Err(Error::Reply(_))), "{bytes:?}");
        }
    }

    #[test]
    fn a_full_frame_is_three_reports_shown_together() {
        let f = fake();
        let mut array = open(&f).unwrap();
        array.take_control().unwrap();
        f.0.sent.borrow_mut().clear();
        let colors: Vec<Rgb> = (0..24).map(|i| [i, 255 - i, 7]).collect();
        array.set_all(&colors).unwrap();
        let sent: Vec<_> =
            f.0.sent
                .borrow()
                .iter()
                .map(|r| [r[0], r[1], r[2]])
                .collect();
        assert_eq!(sent, [[4, 8, 0], [4, 8, 0], [4, 8, 1]]);
        for (i, shown) in f.0.shown.borrow().iter().enumerate() {
            assert_eq!(*shown, [i as u8, 255 - i as u8, 7, 1]);
        }
    }

    #[test]
    fn updates_single_lamps_and_fills() {
        let f = fake();
        let mut array = open(&f).unwrap();
        array.take_control().unwrap();
        array.fill([1, 2, 3]).unwrap();
        array.set_lamp(0, [255, 0, 0]).unwrap();
        array.set_lamp(23, [0, 0, 255]).unwrap();
        let shown = f.0.shown.borrow();
        assert_eq!(shown[0], [255, 0, 0, 1]);
        assert_eq!(shown[23], [0, 0, 255, 1]);
        assert!(shown[1..23].iter().all(|c| *c == [1, 2, 3, 1]));
    }

    #[test]
    fn rejects_invalid_updates() {
        let f = fake();
        let mut array = open(&f).unwrap();
        assert!(matches!(array.fill([0; 3]), Err(Error::Invalid(_))));
        array.take_control().unwrap();
        assert!(array.set_lamp(24, [0; 3]).is_err());
        assert!(array.set_lamps(&[(3, [0; 3]), (3, [1; 3])]).is_err());
        assert!(array.set_all(&[[0; 3]; 23]).is_err());
        assert!(array.set_all(&[[0; 3]; 25]).is_err());
    }

    #[test]
    fn waits_out_the_update_interval() {
        let f = fake();
        let mut array = open(&f).unwrap();
        array.take_control().unwrap();
        let start = Instant::now();
        for _ in 0..5 {
            array.fill([0; 3]).unwrap();
        }
        assert!(start.elapsed() >= Duration::from_micros(5 * 2_400));
    }

    #[test]
    fn control_returns_to_the_firmware() {
        let f = fake();
        let mut array = open(&f).unwrap();
        array.take_control().unwrap();
        assert!(!f.0.autonomous.get() && f.0.live.get());
        array.release().unwrap();
        assert!(f.0.autonomous.get() && !f.0.live.get());
        array.take_control().unwrap();
        drop(array);
        assert!(
            f.0.autonomous.get() && !f.0.live.get(),
            "dropping must hand control back"
        );
    }

    #[test]
    fn takes_control_from_a_stale_state() {
        let f = fake();
        let mut array = open(&f).unwrap();
        f.0.autonomous.set(false); // while firmware_draws stays true
        array.take_control().unwrap();
        assert!(!f.0.autonomous.get() && !f.0.firmware_draws.get());
    }

    #[test]
    fn control_returns_after_errors_and_panics() {
        let f = fake();
        let mut array = open(&f).unwrap();
        // The request fails, but the device may still have acted on it.
        f.0.fail.set((libc::EPIPE, 1));
        f.0.autonomous.set(false);
        assert!(array.take_control().is_err());
        drop(array);
        assert!(f.0.autonomous.get());

        let f = fake();
        let mut array = open(&f).unwrap();
        array.take_control().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _array = array;
            panic!("expected by this test");
        }));
        assert!(result.is_err() && f.0.autonomous.get());
    }

    #[test]
    fn release_retries_and_reports_failure() {
        let f = fake();
        let mut array = open(&f).unwrap();
        array.take_control().unwrap();
        f.0.fail.set((libc::EPIPE, RELEASE_TRIES - 1));
        array.release().unwrap();
        assert!(f.0.autonomous.get());

        array.take_control().unwrap();
        f.0.fail.set((libc::EPIPE, RELEASE_TRIES));
        assert!(matches!(array.release(), Err(Error::Io(_))));
        f.0.fail.set((libc::ENODEV, 1));
        assert!(matches!(array.release(), Err(Error::Disconnected)));
        assert_eq!(f.0.fail.get().1, 0, "no retry once the device is gone");
    }

    #[test]
    fn scales_to_the_lamp_levels() {
        let mut lamp = *open(&fake()).unwrap().lamps().first().unwrap();
        assert_eq!(channels(&lamp, [0, 128, 255]), [0, 128, 255, 1]);
        lamp.levels = [1, 16, 0, 32];
        assert_eq!(channels(&lamp, [255, 255, 255]), [1, 16, 0, 32]);
        assert_eq!(channels(&lamp, [0, 128, 0]), [0, 8, 0, 32]);
    }
}
