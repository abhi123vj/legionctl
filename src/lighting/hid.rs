//! Linux hidraw access and HID report descriptor parsing.
use super::Error;
use crate::keyboard::Keyboard;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;

const HID_ID: &str = "HID_ID=0003:0000048D:0000C195";
/// Largest report descriptor the kernel accepts (HID_MAX_DESCRIPTOR_SIZE).
const MAX_DESCRIPTOR: usize = 4096;
/// Longest report this parser accepts. The real ones are 51 bytes or less.
const MAX_REPORT_BITS: usize = 4096 * 8;

/// Feature report transfer. Tests replace the real device through this.
/// The first byte of every buffer is the report ID.
pub trait FeatureIo {
    fn set_feature(&self, report: &[u8]) -> Result<(), Error>;
    fn get_feature(&self, report: &mut [u8]) -> Result<(), Error>;
    /// Tells the firmware whether to show LampArray colours at all. Outside the HID
    /// standard, but without it this keyboard accepts updates and ignores them.
    fn set_live(&self, live: bool) -> Result<(), Error>;
}

/// _IOC(READ|WRITE, 'H', nr, len): HIDIOCSFEATURE is 6, HIDIOCGFEATURE is 7.
fn feature_ioctl(nr: u32, len: usize) -> Result<u32, Error> {
    if len == 0 || len >= 1 << 14 {
        return Err(Error::Invalid(format!("report length {len} is not valid")));
    }
    Ok((3 << 30) | ((len as u32) << 16) | ((b'H' as u32) << 8) | nr)
}

pub(super) fn check_transfer(report: u8, expected: usize, result: isize) -> Result<(), Error> {
    if result < 0 {
        return Err(io::Error::last_os_error().into());
    }
    if result as usize != expected {
        return Err(Error::Length {
            report,
            expected,
            actual: result as usize,
        });
    }
    Ok(())
}

pub struct Hidraw {
    file: File,
    /// The vendor interface of the same keyboard, which holds the live switch.
    pub keyboard: Keyboard,
    pub node: String,
    pub name: String,
    pub descriptor: Vec<u8>,
}

impl Hidraw {
    /// Opens the keyboard's LampArray interface, found by its descriptor rather
    /// than by a node number, which changes between boots.
    pub fn open() -> Result<Self, Error> {
        for entry in fs::read_dir("/sys/class/hidraw")?.flatten() {
            let device = entry.path().join("device");
            let uevent = fs::read_to_string(device.join("uevent")).unwrap_or_default();
            if !uevent.lines().any(|l| l == HID_ID) {
                continue;
            }
            let descriptor = fs::read(device.join("report_descriptor")).unwrap_or_default();
            if super::protocol::Reports::parse(&descriptor).is_err() {
                continue;
            }
            let node = format!("/dev/{}", entry.file_name().to_string_lossy());
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&node)
                .map_err(|e| match e.kind() {
                    io::ErrorKind::PermissionDenied => Error::Permission(node.clone()),
                    _ => e.into(),
                })?;
            let name = uevent
                .lines()
                .find_map(|l| l.strip_prefix("HID_NAME="))
                .unwrap_or("unknown")
                .to_string();
            return Ok(Hidraw {
                file,
                keyboard: Keyboard::open().map_err(Error::Invalid)?,
                node,
                name,
                descriptor,
            });
        }
        Err(Error::NotFound)
    }
}

impl FeatureIo for Hidraw {
    fn set_feature(&self, report: &[u8]) -> Result<(), Error> {
        let request = feature_ioctl(6, report.len())?;
        // SAFETY: the request encodes the buffer's exact length, and the kernel only
        // reads from it for HIDIOCSFEATURE.
        let r = unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, report.as_ptr()) };
        check_transfer(report[0], report.len(), r as isize)
    }

    fn get_feature(&self, report: &mut [u8]) -> Result<(), Error> {
        let request = feature_ioctl(7, report.len())?;
        let id = report[0];
        // SAFETY: the request encodes the buffer's exact length, so the kernel cannot
        // write past it.
        let r = unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, report.as_mut_ptr()) };
        check_transfer(id, report.len(), r as isize)?;
        if report[0] != id {
            return Err(Error::Reply(format!("report {} for {id}", report[0])));
        }
        Ok(())
    }

    fn set_live(&self, live: bool) -> Result<(), Error> {
        self.keyboard.set_live(live).map_err(Error::Invalid)
    }
}

/// One value inside a feature report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    pub report: u8,
    /// Usage page in the high 16 bits, usage in the low 16.
    pub usage: u32,
    /// Usage of the innermost collection holding the field.
    pub collection: u32,
    /// Position from the start of the report, counting the report ID byte.
    pub bit: usize,
    pub bits: usize,
    pub logical_max: i64,
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u32,
    logical_max: i64,
    size: usize,
    count: usize,
    report: u8,
}

/// Lists every feature field in a report descriptor (HID 1.11, section 6.2.2).
pub fn feature_fields(descriptor: &[u8]) -> Result<Vec<Field>, Error> {
    if descriptor.is_empty() || descriptor.len() > MAX_DESCRIPTOR {
        return Err(Error::Descriptor("bad length"));
    }
    let mut fields = Vec::new();
    let mut lengths = [0usize; 256];
    let mut global = Globals::default();
    let mut saved = Vec::new();
    let mut usages: Vec<u32> = Vec::new();
    let mut collections: Vec<u32> = Vec::new();
    let mut rest = descriptor;

    while let Some((&prefix, tail)) = rest.split_first() {
        if prefix == 0xFE {
            // A long item: size byte, tag byte, then data. None are defined, so skip it.
            let size = *tail.first().ok_or(Error::Descriptor("cut short"))? as usize;
            rest = tail.get(2 + size..).ok_or(Error::Descriptor("cut short"))?;
            continue;
        }
        let size = [0, 1, 2, 4][(prefix & 3) as usize];
        let data = tail.get(..size).ok_or(Error::Descriptor("cut short"))?;
        rest = &tail[size..];
        let mut raw = [0; 4];
        raw[..size].copy_from_slice(data);
        let value = u32::from_le_bytes(raw);
        let signed = match size {
            1 => i64::from(value as u8 as i8),
            2 => i64::from(value as u16 as i16),
            _ => i64::from(value as i32),
        };

        match prefix & 0xFC {
            0x04 => global.page = value << 16,
            0x24 => global.logical_max = signed,
            0x74 => global.size = value as usize,
            0x94 => global.count = value as usize,
            0x84 => {
                global.report = match value {
                    1..=255 => value as u8,
                    _ => return Err(Error::Descriptor("bad report ID")),
                }
            }
            0xA4 => saved.push(global),
            0xB4 => global = saved.pop().ok_or(Error::Descriptor("pop without a push"))?,
            0x08 if size == 4 => usages.push(value),
            0x08 => usages.push(global.page | value),
            0xA0 => {
                collections.push(usages.last().copied().unwrap_or(0));
                usages.clear();
            }
            0xC0 => {
                collections
                    .pop()
                    .ok_or(Error::Descriptor("unbalanced collections"))?;
                usages.clear();
            }
            0xB0 => {
                let used = &mut lengths[global.report as usize];
                let bits = global
                    .size
                    .checked_mul(global.count)
                    .filter(|bits| bits + *used <= MAX_REPORT_BITS && global.size > 0)
                    .ok_or(Error::Descriptor("bad field size"))?;
                for i in 0..global.count {
                    // When there are fewer usages than values, the last one repeats.
                    if let Some(&usage) = usages.get(i).or(usages.last()) {
                        fields.push(Field {
                            report: global.report,
                            usage,
                            collection: collections.last().copied().unwrap_or(0),
                            bit: 8 + *used + i * global.size,
                            bits: global.size,
                            logical_max: global.logical_max,
                        });
                    }
                }
                *used += bits;
                usages.clear();
            }
            0x80 | 0x90 => usages.clear(),
            _ => {}
        }
    }
    if !collections.is_empty() {
        return Err(Error::Descriptor("unbalanced collections"));
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_offsets_and_repeats_the_last_usage() {
        // Page 0x59, collection 1, report 9: one 8-bit usage 3, then 3 x 16-bit usage 0x21.
        let d = [
            0x05, 0x59, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x09, 0x25, 0x08, 0x75, 0x08, 0x95, 0x01,
            0x09, 0x03, 0xB1, 0x02, 0x75, 0x10, 0x95, 0x03, 0x09, 0x21, 0xB1, 0x02, 0xC0,
        ];
        let f = feature_fields(&d).unwrap();
        assert_eq!(f.len(), 4);
        assert_eq!((f[0].report, f[0].bit, f[0].logical_max), (9, 8, 8));
        assert_eq!(f[0].collection, 0x59_0001);
        assert!(f[1..].iter().all(|f| f.usage == 0x59_0021 && f.bits == 16));
        assert_eq!([f[1].bit, f[2].bit, f[3].bit], [16, 32, 48]);
    }

    #[test]
    fn rejects_malformed_descriptors() {
        let cases: [&[u8]; 9] = [
            &[],
            &[0x05],                                     // item without its data
            &[0xC0],                                     // end without a collection
            &[0xA1, 0x01],                               // collection never closed
            &[0xB4],                                     // pop without a push
            &[0x85, 0x00],                               // report ID 0 is reserved
            &[0xFE, 0x05, 0x00],                         // long item cut short
            &[0x75, 0x08, 0x96, 0xFF, 0xFF, 0xB1, 0x02], // 64 KiB report
            &[0x95, 0x01, 0xB1, 0x02],                   // zero-sized field
        ];
        for d in cases {
            assert!(
                matches!(feature_fields(d), Err(Error::Descriptor(_))),
                "{d:02x?}"
            );
        }
        assert!(feature_fields(&[0; MAX_DESCRIPTOR + 1]).is_err());
    }

    #[test]
    fn checks_transfer_results() {
        assert!(check_transfer(4, 51, 51).is_ok());
        for actual in [0, 50, 52] {
            assert!(matches!(
                check_transfer(4, 51, actual),
                Err(Error::Length {
                    report: 4,
                    expected: 51,
                    ..
                })
            ));
        }
        let gone = Error::from(io::Error::from_raw_os_error(libc::ENODEV));
        assert!(matches!(gone, Error::Disconnected));
        let other = Error::from(io::Error::from_raw_os_error(libc::EPIPE));
        assert!(matches!(other, Error::Io(_)));
    }

    #[test]
    fn ioctl_numbers_match_the_kernel_header() {
        assert_eq!(feature_ioctl(6, 2).unwrap(), 0xC002_4806);
        assert_eq!(feature_ioctl(7, 51).unwrap(), 0xC033_4807);
        assert!(feature_ioctl(6, 0).is_err());
        assert!(feature_ioctl(6, 1 << 14).is_err());
    }
}
