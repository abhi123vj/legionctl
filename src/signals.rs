//! Turns termination signals into something a program can wait for, so that it can
//! hand the keyboard back before it exits.
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::time::Duration;

/// Ctrl+Z is included because a stopped process would leave the lamps as they are.
const SIGNALS: [libc::c_int; 5] = [
    libc::SIGINT,
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGTSTP,
];

#[derive(Debug, PartialEq)]
pub enum Event {
    Signal,
    Readable,
    Timeout,
}

pub struct Signals(OwnedFd);

impl Signals {
    /// From here on the signals no longer end the process. Call it from the only thread.
    pub fn catch() -> io::Result<Self> {
        // SAFETY: `set` is initialised by sigemptyset before use, and a successful
        // signalfd returns a new descriptor that nothing else owns.
        unsafe {
            let mut set = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for signal in SIGNALS {
                libc::sigaddset(&mut set, signal);
            }
            let error = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            match libc::signalfd(-1, &set, libc::SFD_CLOEXEC) {
                -1 => Err(io::Error::last_os_error()),
                fd => Ok(Signals(OwnedFd::from_raw_fd(fd))),
            }
        }
    }

    /// Sleeps until a signal, input on `fd`, or the timeout. A signal wins over input.
    pub fn wait(&self, fd: Option<RawFd>, timeout: Option<Duration>) -> io::Result<Event> {
        let entry = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // poll ignores negative descriptors.
        let mut fds = [entry(self.0.as_raw_fd()), entry(fd.unwrap_or(-1))];
        let time = timeout.map(|t| libc::timespec {
            tv_sec: t.as_secs() as _,
            tv_nsec: t.subsec_nanos() as _,
        });
        let time = time.as_ref().map_or(std::ptr::null(), |t| t as *const _);
        // SAFETY: `fds` holds two entries, and `time` is null or points to a live value.
        let n = unsafe { libc::ppoll(fds.as_mut_ptr(), 2, time, std::ptr::null()) };
        match n {
            -1 => Err(io::Error::last_os_error()),
            0 => Ok(Event::Timeout),
            _ if fds[0].revents != 0 => Ok(Event::Signal),
            _ => Ok(Event::Readable),
        }
    }
}
