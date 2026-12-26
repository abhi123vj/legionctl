use crate::protocol::*;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::sync::{Mutex, PoisonError};

const HID_ID: &str = "HID_ID=0003:0000048D:0000C195";
/// Start of the lighting interface's report descriptor (usage page 0xFF89).
const LIGHTING_DESCRIPTOR: [u8; 3] = [0x06, 0x89, 0xff];

pub struct Keyboard(File);

/// Keeps a request and its reply together when two threads use the keyboard.
static BUSY: Mutex<()> = Mutex::new(());

/// _IOC(READ|WRITE, 'H', nr, PACKET): HIDIOCSFEATURE is 6, HIDIOCGFEATURE is 7.
const fn hid_ioctl(nr: u32) -> u32 {
    (3 << 30) | ((PACKET as u32) << 16) | ((b'H' as u32) << 8) | nr
}

impl Keyboard {
    pub fn open() -> Result<Self, String> {
        for entry in fs::read_dir("/sys/class/hidraw").map_err(|e| e.to_string())?.flatten() {
            let device = entry.path().join("device");
            let id = fs::read_to_string(device.join("uevent")).unwrap_or_default();
            let descriptor = fs::read(device.join("report_descriptor")).unwrap_or_default();
            if !id.contains(HID_ID) || !descriptor.starts_with(&LIGHTING_DESCRIPTOR) {
                continue;
            }
            let node = format!("/dev/{}", entry.file_name().to_string_lossy());
            return OpenOptions::new().read(true).write(true).open(&node).map(Self).map_err(|e| {
                if e.kind() == io::ErrorKind::PermissionDenied {
                    format!("no permission to open {node}; use sudo or install 70-legionctl.rules")
                } else {
                    format!("{node}: {e}")
                }
            });
        }
        Err("no Legion 5 Gen 10 keyboard (048d:c195) found".into())
    }

    fn ioctl(&self, nr: u32, p: &mut Packet) -> Result<(), String> {
        // SAFETY: the request encodes PACKET as its size, and `p` is exactly that long.
        let r = unsafe { libc::ioctl(self.0.as_raw_fd(), hid_ioctl(nr) as _, p.as_mut_ptr()) };
        if r < 0 {
            return Err(format!("keyboard: {}", io::Error::last_os_error()));
        }
        Ok(())
    }

    fn send(&self, mut p: Packet) -> Result<(), String> {
        let _busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        self.ioctl(6, &mut p)
    }

    fn query(&self, cmd: u8, payload: &[u8], len: u16) -> Result<Packet, String> {
        let _busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        self.ioctl(6, &mut command(cmd, payload, len))?;
        let mut reply = [0; PACKET];
        reply[0] = REPORT_ID;
        self.ioctl(7, &mut reply)?;
        if reply[1] != cmd {
            return Err("keyboard sent an unexpected reply".into());
        }
        Ok(reply)
    }

    pub fn profile(&self) -> Result<u8, String> {
        Ok(self.query(GET_ACTIVE_PROFILE, &[], 1)?[4])
    }

    pub fn brightness(&self) -> Result<u8, String> {
        Ok(self.query(GET_BRIGHTNESS, &[], 1)?[4])
    }

    pub fn set_brightness(&self, level: u8) -> Result<(), String> {
        self.send(command(SET_BRIGHTNESS, &[level], 1))
    }

    pub fn groups(&self) -> Result<Vec<Group>, String> {
        let reply = self.query(GET_PROFILE, &[self.profile()?], PACKET as u16 - 4)?;
        decode_profile(&reply).ok_or_else(|| "could not read the lighting profile".into())
    }

    /// Chooses between LampArray colours (true) and the stored profile (false).
    /// Changes nothing that is stored.
    pub fn set_live(&self, live: bool) -> Result<(), String> {
        self.send(command(LIVE_LIGHTING, &[u8::from(!live)], PACKET as u16))
    }

    /// The colour every LED is showing now.
    pub fn shown(&self) -> Result<Vec<(u16, Rgb)>, String> {
        let mut reply = [0; PACKET];
        reply[0] = REPORT_ID;
        let _busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        self.ioctl(7, &mut reply)?;
        decode_shown(&reply).ok_or_else(|| "could not read the colours now showing".into())
    }

    /// Replaces the lighting in the active profile. The keyboard remembers it.
    pub fn set_groups(&self, groups: &[Group]) -> Result<(), String> {
        self.send(encode_profile(self.profile()?, groups)?)
    }
}
