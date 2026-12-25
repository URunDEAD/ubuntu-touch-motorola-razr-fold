//! Makes the pen usable in Ubuntu Touch, whose display server knows no pens.
//!
//! The tip is passed on as a one-finger touchscreen called `blanc-pen`, which also has the pressure
//! (`rootfs/panel-switch` hands it to the display server). Hovering, tilt and the side buttons have
//! nowhere to go yet and are dropped. The touch driver itself ignores fingers
//! and palm while the pen is near.
//!
//! The driver only looks for a pen in "pen mode", and leaves that mode whenever the screen goes off.
//! So it is switched on at start and each time the backlight comes back.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::mem::{size_of, zeroed};

use crate::evdev::*;

const PEN: &str = "goodix_stylus_input";
const PEN_MODE: &str = "/sys/class/touchscreen/primary/stylus_mode";
const SYN_DROPPED: u16 = 3;
const BTN_TOUCH: u16 = 0x14a;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_PRESSURE: u16 = 0x18;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
const INPUT_PROP_DIRECT: libc::c_ulong = 1;

const KEY_BYTES: usize = 96;
const EVIOCGKEY: u32 = ioc(2, b'E', 0x18, KEY_BYTES);
const fn eviocgabs(axis: u16) -> u32 {
    ioc(2, b'E', 0x40 + axis as u32, size_of::<libc::input_absinfo>())
}

/// The pen as far as it matters for touch.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Tip {
    down: bool,
    x: i32,
    y: i32,
    pressure: i32,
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
            (EV_ABS, ABS_PRESSURE, v) => self.now.pressure = v,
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
        out.push((EV_ABS, ABS_PRESSURE, if now.down { now.pressure } else { 0 }));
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
    let pressure = axis(pen, ABS_PRESSURE).map_or(0, |a| a.value);
    let down = keys[usize::from(BTN_TOUCH) / 8] >> (BTN_TOUCH % 8) & 1 == 1;
    // An unreadable pen is a lifted pen.
    read.map(|(x, y)| Tip { down, x, y, pressure }).unwrap_or_default()
}

fn touchscreen(pen: &File) -> io::Result<File> {
    let (x, y) = (axis(pen, ABS_X)?.maximum, axis(pen, ABS_Y)?.maximum);
    // Without this axis the maximum is 0, and the display server takes a fixed pressure.
    let pressure = axis(pen, ABS_PRESSURE).map_or(0, |a| a.maximum);
    let axes = [
        (ABS_X, x),
        (ABS_Y, y),
        (ABS_PRESSURE, pressure),
        (ABS_MT_SLOT, 0),
        (ABS_MT_POSITION_X, x),
        (ABS_MT_POSITION_Y, y),
        (ABS_MT_TRACKING_ID, 0xffff),
    ];
    virtual_device("blanc-pen", &[BTN_TOUCH], &axes, Some(INPUT_PROP_DIRECT))
}

fn pen_mode() {
    if let Err(e) = fs::write(PEN_MODE, "1") {
        eprintln!("cannot switch on pen mode: {e}");
    }
}

pub fn run(path: Option<String>) -> io::Result<()> {
    let path = path.unwrap_or_else(|| find(PEN));
    let mut pen = File::open(&path)?;
    let mut touch = touchscreen(&pen)?;
    let mut messages = uevents()?;
    let mut lit = screen_on();
    pen_mode();
    println!("passing on {path}");
    let mut converter = Converter::default();
    let mut buffer = [0u8; 8192];
    loop {
        let ready = wait(&[&pen, &messages])?;
        if ready[1] {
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
        if ready[0] {
            let n = pen.read(&mut buffer[..EVENT_SIZE * 64])?;
            let mut out = Vec::new();
            for e in events(&buffer[..n]) {
                for (kind, code, value) in converter.take(e, || state(&pen)) {
                    out.extend_from_slice(bytes(&event(kind, code, value)));
                }
            }
            if !out.is_empty() {
                touch.write_all(&out)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: (u16, u16, i32) = (EV_SYN, SYN_REPORT, 0);

    fn feed(c: &mut Converter, events: &[(u16, u16, i32)]) -> Vec<(u16, u16, i32)> {
        events.iter().flat_map(|&e| c.take(e, || Tip { x: 7, y: 7, ..Tip::default() })).collect()
    }

    #[test]
    fn request_numbers_match_the_kernel_headers() {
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
        assert_eq!(up, [(EV_ABS, ABS_MT_SLOT, 0), (EV_ABS, ABS_MT_TRACKING_ID, -1), (EV_KEY, BTN_TOUCH, 0), (EV_ABS, ABS_PRESSURE, 0), REPORT]);
    }

    #[test]
    fn pressure_goes_along_and_ends_with_the_stroke() {
        let mut c = Converter::default();
        assert!(feed(&mut c, &[(EV_ABS, ABS_PRESSURE, 3), REPORT]).is_empty(), "hovering");
        let down = feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), (EV_ABS, ABS_PRESSURE, 900), REPORT]);
        assert!(down.contains(&(EV_ABS, ABS_PRESSURE, 900)));
        assert!(feed(&mut c, &[(EV_ABS, ABS_PRESSURE, 2000), REPORT]).contains(&(EV_ABS, ABS_PRESSURE, 2000)));
        assert!(feed(&mut c, &[(EV_KEY, BTN_TOUCH, 0), REPORT]).contains(&(EV_ABS, ABS_PRESSURE, 0)));
    }

    #[test]
    fn lost_events_cannot_leave_the_pen_down() {
        let mut c = Converter::default();
        feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), REPORT]);
        let out = feed(&mut c, &[(EV_SYN, SYN_DROPPED, 0), (EV_ABS, ABS_X, 3), REPORT]);
        assert!(out.contains(&(EV_ABS, ABS_MT_TRACKING_ID, -1)));
    }
}
