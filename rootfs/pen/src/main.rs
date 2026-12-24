//! Makes the pen usable in Ubuntu Touch, whose display server knows no pens.
//!
//! The tip is passed on as a one-finger touchscreen called `blanc-pen`. Hovering, pressure, tilt and
//! the side buttons have nowhere to go yet and are dropped. The touch driver itself ignores fingers
//! and palm while the pen is near.
//!
//! The driver only looks for a pen in "pen mode", and leaves that mode whenever the screen goes off.
//! So it is switched on at start and each time the backlight comes back.
//!
//! usage: `blanc-pen [event device]`; without one, the inner display's pen.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::thread::sleep;
use std::time::Duration;

const PEN: &str = "goodix_stylus_input";
const PEN_MODE: &str = "/sys/class/touchscreen/primary/stylus_mode";
const BACKLIGHT: &str = "/sys/class/backlight/panel0-backlight/brightness";

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;
const BTN_TOUCH: u16 = 0x14a;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
const INPUT_PROP_DIRECT: libc::c_ulong = 1;

/// Request number of an ioctl, as `_IOC` builds it on arm64 and x86. `dir`: 0 none, 1 write, 2 read.
const fn ioc(dir: u32, group: u8, nr: u32, size: usize) -> u32 {
    dir << 30 | (size as u32) << 16 | (group as u32) << 8 | nr
}
const UI_DEV_CREATE: u32 = ioc(0, b'U', 1, 0);
const UI_DEV_SETUP: u32 = ioc(1, b'U', 3, size_of::<libc::uinput_setup>());
const UI_ABS_SETUP: u32 = ioc(1, b'U', 4, size_of::<libc::uinput_abs_setup>());
const UI_SET_EVBIT: u32 = ioc(1, b'U', 100, 4);
const UI_SET_KEYBIT: u32 = ioc(1, b'U', 101, 4);
const UI_SET_PROPBIT: u32 = ioc(1, b'U', 110, 4);
const fn eviocgabs(axis: u16) -> u32 {
    ioc(2, b'E', 0x40 + axis as u32, size_of::<libc::input_absinfo>())
}
const KEY_BYTES: usize = 96;
const EVIOCGKEY: u32 = ioc(2, b'E', 0x18, KEY_BYTES);

/// Calls an ioctl with a pointer to `arg`.
fn ioctl<T>(f: &File, request: u32, arg: &mut T) -> io::Result<()> {
    // SAFETY: every caller passes the type whose size is encoded in the request.
    ok(unsafe { libc::ioctl(f.as_raw_fd(), request as _, arg as *mut T) })
}
/// Calls an ioctl that takes a number.
fn ioctl_value(f: &File, request: u32, value: libc::c_ulong) -> io::Result<()> {
    // SAFETY: these requests take no pointer.
    ok(unsafe { libc::ioctl(f.as_raw_fd(), request as _, value) })
}
fn ok(ret: libc::c_int) -> io::Result<()> {
    if ret < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn event(kind: u16, code: u16, value: i32) -> libc::input_event {
    // SAFETY: plain numbers. The kernel fills in the time.
    let mut e: libc::input_event = unsafe { zeroed() };
    (e.type_, e.code, e.value) = (kind, code, value);
    e
}

/// The pen as far as it matters for touch.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Tip {
    down: bool,
    x: i32,
    y: i32,
}

/// Turns pen events into touch events.
#[derive(Default)]
struct Converter {
    now: Tip,
    sent: Tip,
    id: i32,
    /// The kernel dropped events: everything until the next report is incomplete.
    lost: bool,
}

impl Converter {
    /// Takes one event. `query` reads the pen's actual state after a loss.
    fn take(&mut self, e: (u16, u16, i32), query: impl FnOnce() -> Tip) -> Vec<(u16, u16, i32)> {
        match e {
            (EV_SYN, SYN_DROPPED, _) => self.lost = true,
            (EV_SYN, SYN_REPORT, _) => {
                if std::mem::take(&mut self.lost) {
                    self.now = query();
                }
                return self.report();
            }
            _ if self.lost => {}
            (EV_KEY, BTN_TOUCH, v) => self.now.down = v != 0,
            (EV_ABS, ABS_X, v) => self.now.x = v,
            (EV_ABS, ABS_Y, v) => self.now.y = v,
            _ => {}
        }
        Vec::new()
    }

    fn report(&mut self) -> Vec<(u16, u16, i32)> {
        let (now, sent) = (self.now, self.sent);
        // While hovering, only the position changes, and nobody needs to know.
        if !now.down && !sent.down || now == sent {
            return Vec::new();
        }
        self.sent = now;
        let mut out = vec![(EV_ABS, ABS_MT_SLOT, 0)];
        if now.down != sent.down {
            self.id = (self.id + 1) & 0xffff;
            out.push((EV_ABS, ABS_MT_TRACKING_ID, if now.down { self.id } else { -1 }));
            out.push((EV_KEY, BTN_TOUCH, now.down.into()));
        }
        if now.down {
            for (axis, v) in [(ABS_MT_POSITION_X, now.x), (ABS_MT_POSITION_Y, now.y), (ABS_X, now.x), (ABS_Y, now.y)] {
                out.push((EV_ABS, axis, v));
            }
        }
        out.push((EV_SYN, SYN_REPORT, 0));
        out
    }
}

fn axis(pen: &File, axis: u16) -> io::Result<libc::input_absinfo> {
    // SAFETY: plain numbers.
    let mut info: libc::input_absinfo = unsafe { zeroed() };
    ioctl(pen, eviocgabs(axis), &mut info)?;
    Ok(info)
}

fn state(pen: &File) -> Tip {
    let mut keys = [0u8; KEY_BYTES];
    let read = ioctl(pen, EVIOCGKEY, &mut keys).and_then(|()| Ok((axis(pen, ABS_X)?.value, axis(pen, ABS_Y)?.value)));
    let down = keys[usize::from(BTN_TOUCH) / 8] >> (BTN_TOUCH % 8) & 1 == 1;
    // An unreadable pen is a lifted pen.
    read.map(|(x, y)| Tip { down, x, y }).unwrap_or_default()
}

fn touchscreen(pen: &File) -> io::Result<File> {
    let out = OpenOptions::new().write(true).open("/dev/uinput")?;
    ioctl_value(&out, UI_SET_EVBIT, EV_KEY.into())?;
    ioctl_value(&out, UI_SET_EVBIT, EV_ABS.into())?;
    ioctl_value(&out, UI_SET_KEYBIT, BTN_TOUCH.into())?;
    ioctl_value(&out, UI_SET_PROPBIT, INPUT_PROP_DIRECT)?;
    let (x, y) = (axis(pen, ABS_X)?.maximum, axis(pen, ABS_Y)?.maximum);
    for (code, maximum) in [
        (ABS_X, x),
        (ABS_Y, y),
        (ABS_MT_SLOT, 0),
        (ABS_MT_POSITION_X, x),
        (ABS_MT_POSITION_Y, y),
        (ABS_MT_TRACKING_ID, 0xffff),
    ] {
        // SAFETY: plain numbers.
        let mut setup: libc::uinput_abs_setup = unsafe { zeroed() };
        setup.code = code;
        setup.absinfo.maximum = maximum;
        ioctl(&out, UI_ABS_SETUP, &mut setup)?;
    }
    // SAFETY: plain numbers.
    let mut setup: libc::uinput_setup = unsafe { zeroed() };
    setup.id.bustype = 0x06; // BUS_VIRTUAL
    for (to, from) in setup.name.iter_mut().zip(b"blanc-pen") {
        *to = *from as _;
    }
    ioctl(&out, UI_DEV_SETUP, &mut setup)?;
    ioctl_value(&out, UI_DEV_CREATE, 0)?;
    Ok(out)
}

/// The device appears when Android's side has loaded the touch driver.
fn find_pen() -> String {
    loop {
        for entry in fs::read_dir("/sys/class/input").into_iter().flatten().flatten() {
            let node = entry.file_name().to_string_lossy().into_owned();
            let name = fs::read_to_string(entry.path().join("device/name")).unwrap_or_default();
            if node.starts_with("event") && name.trim_end() == PEN {
                return format!("/dev/input/{node}");
            }
        }
        sleep(Duration::from_secs(1));
    }
}

/// Socket with the kernel's device messages. Changing the backlight sends one.
fn uevents() -> io::Result<File> {
    // SAFETY: a new socket, owned by the returned file; the address outlives the call.
    unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_KOBJECT_UEVENT);
        ok(fd)?;
        let socket = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_nl = zeroed();
        addr.nl_family = libc::AF_NETLINK as _;
        addr.nl_groups = 1;
        ok(libc::bind(fd, (&raw const addr).cast(), size_of::<libc::sockaddr_nl>() as _))?;
        Ok(socket.into())
    }
}

fn screen_on() -> bool {
    fs::read_to_string(BACKLIGHT).is_ok_and(|v| v.trim() != "0")
}

fn pen_mode() {
    if let Err(e) = fs::write(PEN_MODE, "1") {
        eprintln!("cannot switch on pen mode: {e}");
    }
}

fn run() -> io::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(find_pen);
    let mut pen = File::open(&path)?;
    let mut touch = touchscreen(&pen)?;
    let mut messages = uevents()?;
    let mut lit = screen_on();
    pen_mode();
    println!("passing on {path}");
    let mut converter = Converter::default();
    let mut buffer = [0u8; 8192];
    loop {
        let mut wait = [&pen, &messages].map(|f| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        // SAFETY: `wait` is a valid array of its length.
        if unsafe { libc::poll(wait.as_mut_ptr(), wait.len() as _, -1) } < 0 {
            match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => continue,
                e => return Err(e),
            }
        }
        if wait[1].revents != 0 {
            match messages.read(&mut buffer) {
                Ok(n) if !buffer[..n].windows(10).any(|w| w == b"/backlight") => {}
                // Also when messages were lost: this only compares the state.
                _ => {
                    let was = std::mem::replace(&mut lit, screen_on());
                    if lit && !was {
                        pen_mode();
                    }
                }
            }
        }
        if wait[0].revents != 0 {
            const SIZE: usize = size_of::<libc::input_event>();
            let n = pen.read(&mut buffer[..SIZE * 64])?;
            let mut out = Vec::new();
            for raw in buffer[..n].as_chunks::<SIZE>().0 {
                // SAFETY: SIZE bytes, any value of which is a valid event.
                let e: libc::input_event = unsafe { raw.as_ptr().cast::<libc::input_event>().read_unaligned() };
                for (kind, code, value) in converter.take((e.type_, e.code, e.value), || state(&pen)) {
                    let e = event(kind, code, value);
                    // SAFETY: the bytes of an initialised struct without padding.
                    out.extend_from_slice(unsafe { std::slice::from_raw_parts((&raw const e).cast::<u8>(), SIZE) });
                }
            }
            if !out.is_empty() {
                touch.write_all(&out)?;
            }
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("failed: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: (u16, u16, i32) = (EV_SYN, SYN_REPORT, 0);

    fn feed(c: &mut Converter, events: &[(u16, u16, i32)]) -> Vec<(u16, u16, i32)> {
        events.iter().flat_map(|&e| c.take(e, || Tip { down: false, x: 7, y: 7 })).collect()
    }

    #[test]
    fn request_numbers_match_the_kernel_headers() {
        assert_eq!(UI_DEV_CREATE, 0x5501);
        assert_eq!(UI_DEV_SETUP, 0x405c_5503);
        assert_eq!(UI_ABS_SETUP, 0x401c_5504);
        assert_eq!(UI_SET_PROPBIT, 0x4004_556e);
        assert_eq!(eviocgabs(ABS_X), 0x8018_4540);
    }

    #[test]
    fn hovering_stays_silent() {
        let mut c = Converter::default();
        assert!(feed(&mut c, &[(EV_ABS, ABS_X, 5), (EV_ABS, ABS_Y, 6), REPORT, (EV_ABS, ABS_X, 9), REPORT]).is_empty());
    }

    #[test]
    fn a_stroke_goes_down_moves_and_lifts() {
        let mut c = Converter::default();
        let down = feed(&mut c, &[(EV_ABS, ABS_X, 5), (EV_ABS, ABS_Y, 6), (EV_KEY, BTN_TOUCH, 1), REPORT]);
        assert!(down.contains(&(EV_ABS, ABS_MT_TRACKING_ID, 1)) && down.contains(&(EV_ABS, ABS_MT_POSITION_Y, 6)));
        let moved = feed(&mut c, &[(EV_ABS, ABS_X, 8), REPORT, REPORT]);
        assert!(moved.contains(&(EV_ABS, ABS_MT_POSITION_X, 8)));
        assert!(!moved.iter().any(|e| e.1 == ABS_MT_TRACKING_ID && e.0 == EV_ABS));
        assert_eq!(moved.iter().filter(|&&e| e == REPORT).count(), 1);
        let up = feed(&mut c, &[(EV_KEY, BTN_TOUCH, 0), REPORT]);
        assert_eq!(up, [(EV_ABS, ABS_MT_SLOT, 0), (EV_ABS, ABS_MT_TRACKING_ID, -1), (EV_KEY, BTN_TOUCH, 0), REPORT]);
    }

    #[test]
    fn lost_events_cannot_leave_the_pen_down() {
        let mut c = Converter::default();
        feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), REPORT]);
        let out = feed(&mut c, &[(EV_SYN, SYN_DROPPED, 0), (EV_ABS, ABS_X, 3), REPORT]);
        assert!(out.contains(&(EV_ABS, ABS_MT_TRACKING_ID, -1)));
    }
}
