//! Live control of individual lamps through the standard HID LampArray interface.
//!
//! Written from the "Lighting And Illumination" page (0x59) of the USB HID Usage
//! Tables 1.6, section 26. Nothing here touches the profile stored in the keyboard.

pub mod effects;
pub mod engine;
pub mod hid;
pub mod lamparray;
pub mod layout;
pub mod protocol;

use std::{fmt, io};

#[derive(Debug)]
pub enum Error {
    NotFound,
    /// The device node that could not be opened.
    Permission(String),
    Disconnected,
    Io(io::Error),
    /// The kernel moved fewer or more bytes than the report holds.
    Length {
        report: u8,
        expected: usize,
        actual: usize,
    },
    Descriptor(&'static str),
    /// The device answered with something the specification does not allow.
    Reply(String),
    /// The caller asked for something the device cannot do.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotFound => write!(f, "no Legion 5 Gen 10 LampArray (048d:c195) found"),
            Error::Permission(node) => write!(
                f,
                "no permission to open {node}; use sudo or install 70-legionctl.rules"
            ),
            Error::Disconnected => write!(f, "the keyboard was disconnected"),
            Error::Io(e) => write!(f, "keyboard: {e}"),
            Error::Length {
                report,
                expected,
                actual,
            } => write!(
                f,
                "keyboard: report {report} moved {actual} of {expected} bytes"
            ),
            Error::Descriptor(what) => write!(f, "unsupported LampArray descriptor: {what}"),
            Error::Reply(what) => write!(f, "unexpected reply from the keyboard: {what}"),
            Error::Invalid(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.raw_os_error() {
            Some(libc::ENODEV | libc::ENXIO | libc::ESHUTDOWN) => Error::Disconnected,
            _ => Error::Io(e),
        }
    }
}
