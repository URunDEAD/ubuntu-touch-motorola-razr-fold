//! Makes the pen usable in Ubuntu Touch, whose display server knows no pens.
//!
//! Each display has a pen device of its own. The tip is passed on as a one-finger touchscreen called
//! `blanc-pen` (inner display) or `blanc-pen1` (cover), which also has the pressure
//! (`rootfs/panel-switch` hands it to the display server). Pressing the pen's button away from the glass
//! takes a screenshot. Hovering and tilt have nowhere to go yet and are dropped. The touch driver itself
//! ignores fingers and palm while the pen is near.
//!
//! The driver reports `BTN_TOUCH` as soon as the pen is near, so only pressure tells whether it touches the glass.
//!
//! The driver only looks for a pen in "pen mode", and leaves that mode whenever the display goes to
//! sleep: with the screen, and when the phone is folded or unfolded. So it is switched on again after each.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::mem::{size_of, zeroed};
use std::thread;
use std::time::Duration;

use crate::evdev::*;

/// Each pen device and the touchscreen made from it: inner display, cover display.
const PENS: [(&str, &str); 2] = [("goodix_stylus_input", "blanc-pen"), ("goodix_stylus_input1", "blanc-pen1")];
const PEN_MODES: [&str; 2] = ["/sys/class/touchscreen/primary/stylus_mode", "/sys/class/touchscreen/secondary/stylus_mode"];
const HINGE: &str = "MotFlip_LID";
/// The Print key, with which the shell takes a screenshot.
const KEY_SYSRQ: u16 = 99;
const SYN_DROPPED: u16 = 3;
const BTN_TOUCH: u16 = 0x14a;
/// The driver declares three buttons. Motorola's key layout uses this one.
const BTN_STYLUS: u16 = 0x14b;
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
    /// The pen is at least near. It touches the glass when there is pressure as well.
    near: bool,
    sent: Tip,
    id: i32,
    /// The kernel dropped events: everything until the next report is incomplete.
    lost: bool,
    /// The button went down since the last report.
    pressed: bool,
    /// The button was pressed in the air, and nobody has asked yet.
    clicked: bool,
}

impl Converter {
    /// Takes one event. `query` reads the pen's actual state after a loss.
    fn take(&mut self, e: (u16, u16, i32), query: impl FnOnce() -> Tip) -> Vec<(u16, u16, i32)> {
        match e {
            (EV_SYN, SYN_DROPPED, _) => self.lost = true,
            (EV_SYN, SYN_REPORT, _) => {
                if std::mem::take(&mut self.lost) {
                    self.now = query();
                    self.near = self.now.down;
                }
                self.now.down = self.near && self.now.pressure > 0;
                // While writing, a press is most likely an accident.
                self.clicked |= std::mem::take(&mut self.pressed) && !self.now.down;
                return self.report();
            }
            _ if self.lost => {}
            (EV_KEY, BTN_TOUCH, v) => self.near = v != 0,
            (EV_KEY, BTN_STYLUS, 1) => self.pressed = true,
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
    let near = keys[usize::from(BTN_TOUCH) / 8] >> (BTN_TOUCH % 8) & 1 == 1;
    // An unreadable pen is a lifted pen. `down` only means near here, the converter looks at the pressure.
    read.map(|(x, y)| Tip { down: near, x, y, pressure }).unwrap_or_default()
}

fn touchscreen(pen: &File, name: &str) -> io::Result<File> {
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
    virtual_device(name, &[BTN_TOUCH], &axes, Some(INPUT_PROP_DIRECT))
}

fn pen_mode(on: bool) {
    for path in PEN_MODES {
        if let Err(e) = fs::write(path, if on { "1" } else { "0" }) {
            eprintln!("cannot switch pen mode in {path}: {e}");
        }
    }
}

/// Switches pen mode on, now and whenever a display may have left it.
fn keep_pen_mode() -> io::Result<()> {
    let mut hinge = File::open(find(HINGE))?;
    let mut messages = uevents()?;
    let mut lit = screen_on();
    let mut buffer = [0u8; 8192];
    loop {
        // A display falls asleep some time after the hinge moves, and forgets the mode only then. A
        // sleeping display takes the mode when it wakes, and one that has it already ignores this.
        for pause in [0, 1, 2] {
            thread::sleep(Duration::from_secs(pause));
            pen_mode(true);
        }
        loop {
            let ready = wait(&[&hinge, &messages])?;
            if ready[0] {
                // Only that it moved counts.
                let _ = hinge.read(&mut buffer[..EVENT_SIZE * 64])?;
                break;
            }
            match messages.read(&mut buffer) {
                Ok(n) if !buffer[..n].windows(10).any(|w| w == b"/backlight") => {}
                // Also when messages were lost: this only compares the state.
                _ => {
                    let was = std::mem::replace(&mut lit, screen_on());
                    if lit && !was {
                        break;
                    }
                }
            }
        }
    }
}

fn pass_on(path: &str, name: &str, mut button: &File) -> io::Result<()> {
    let mut pen = File::open(path)?;
    let mut touch = touchscreen(&pen, name)?;
    println!("passing on {path} as {name}");
    let mut converter = Converter::default();
    let mut buffer = [0u8; EVENT_SIZE * 64];
    loop {
        let n = pen.read(&mut buffer)?;
        let mut out = Vec::new();
        for e in events(&buffer[..n]) {
            for (kind, code, value) in converter.take(e, || state(&pen)) {
                out.extend_from_slice(bytes(&event(kind, code, value)));
            }
        }
        if !out.is_empty() {
            touch.write_all(&out)?;
        }
        if std::mem::take(&mut converter.clicked) {
            for value in [1, 0] {
                button.write_all(bytes(&event(EV_KEY, KEY_SYSRQ, value)))?;
                button.write_all(bytes(&event(EV_SYN, SYN_REPORT, 0)))?;
            }
        }
    }
}

/// `path`: only this pen device, for tests, without touching pen mode.
pub fn run(path: Option<String>) -> io::Result<()> {
    let button: &File = Box::leak(Box::new(virtual_device("blanc-pen-button", &[KEY_SYSRQ], &[], None)?));
    if let Some(path) = path {
        return pass_on(&path, PENS[0].1, button);
    }
    // One thread each: a missing pen device must not stop the other.
    let mut threads = vec![thread::spawn(|| ("pen mode", keep_pen_mode()))];
    threads.extend(PENS.map(|(device, name)| thread::spawn(move || (name, pass_on(&find(device), name, button)))));
    for t in threads {
        if let Ok((name, Err(e))) = t.join() {
            eprintln!("{name}: {e}");
        }
    }
    Err(io::Error::other("all pens are gone"))
}

/// Leaves pen mode, for when the pen is no longer passed on.
pub fn off() -> io::Result<()> {
    pen_mode(false);
    Ok(())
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
        // What the driver really sends for a pen that is only near.
        assert!(feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), (EV_ABS, ABS_X, 5), REPORT, (EV_ABS, ABS_X, 9), REPORT]).is_empty());
    }

    #[test]
    fn a_stroke_goes_down_moves_and_lifts() {
        let mut c = Converter::default();
        let down = feed(&mut c, &[(EV_ABS, ABS_X, 5), (EV_ABS, ABS_Y, 6), (EV_ABS, ABS_PRESSURE, 50), (EV_KEY, BTN_TOUCH, 1), REPORT]);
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
    fn strokes_end_while_the_pen_stays_near() {
        let mut c = Converter::default();
        feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), (EV_ABS, ABS_PRESSURE, 900), REPORT]);
        assert!(feed(&mut c, &[(EV_ABS, ABS_PRESSURE, 0), REPORT]).contains(&(EV_ABS, ABS_MT_TRACKING_ID, -1)));
        assert!(feed(&mut c, &[(EV_ABS, ABS_X, 9), REPORT]).is_empty());
        assert!(feed(&mut c, &[(EV_ABS, ABS_PRESSURE, 700), REPORT]).contains(&(EV_KEY, BTN_TOUCH, 1)));
    }

    #[test]
    fn the_button_counts_only_in_the_air() {
        let mut c = Converter::default();
        assert!(feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), (EV_KEY, BTN_STYLUS, 1), REPORT]).is_empty());
        assert!(std::mem::take(&mut c.clicked));
        feed(&mut c, &[REPORT, (EV_KEY, BTN_STYLUS, 0), REPORT]);
        assert!(!c.clicked, "one press, one click");
        feed(&mut c, &[(EV_KEY, BTN_STYLUS, 1), (EV_ABS, ABS_PRESSURE, 50), REPORT]);
        assert!(!c.clicked, "while writing");
        feed(&mut c, &[(EV_ABS, ABS_PRESSURE, 0), REPORT]);
        assert!(!c.clicked, "held since writing");
    }

    #[test]
    fn lost_events_cannot_leave_the_pen_down() {
        let mut c = Converter::default();
        feed(&mut c, &[(EV_KEY, BTN_TOUCH, 1), (EV_ABS, ABS_PRESSURE, 50), REPORT]);
        let out = feed(&mut c, &[(EV_SYN, SYN_DROPPED, 0), (EV_ABS, ABS_X, 3), REPORT]);
        assert!(out.contains(&(EV_ABS, ABS_MT_TRACKING_ID, -1)));
    }
}
