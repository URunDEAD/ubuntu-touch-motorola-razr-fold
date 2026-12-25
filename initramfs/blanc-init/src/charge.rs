//! Charging while the phone is "switched off".
//!
//! When a cable is plugged into a phone that is off, the bootloader starts the system anyway and says
//! `androidboot.mode = "charger"`. Ubuntu Touch would hand that to its Android container, which then
//! starts nothing but Android's charging screen, and the phone would sit there half started.
//! So nothing is started here: the phone's own firmware does the charging, the screens are dark and
//! the notification light is red, or green when full. Holding the power key starts Ubuntu Touch,
//! and pulling the cable switches the phone off. No storage is mounted.

use crate::{busybox, check, lock_disks_if_new, log, reboot};
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

const SUPPLY: &str = "/sys/class/power_supply";
const LEDS: &str = "/sys/class/leds";
const LED_BRIGHTNESS: &str = "40";
const KEY_POWER: u16 = 116;
/// Pulled for this long means pulled; a loose plug or a charger renegotiating does not.
const UNPLUGGED: Duration = Duration::from_secs(10);
const HOLD: Duration = Duration::from_secs(1);

/// `blanc.charger` on the command line does the same as the bootloader's word, for tests.
pub fn requested(bootconfig: &str, cmdline: &str) -> bool {
    let mode = |l: &str| l.split_once('=').is_some_and(|(k, v)| k.trim() == "androidboot.mode" && v.trim().trim_matches('"') == "charger");
    bootconfig.lines().any(mode) || cmdline.split_whitespace().any(|w| w == "blanc.charger" || mode(w))
}

/// Whether any charger is connected; None while the driver has not said anything yet.
fn plugged(supply: &Path) -> Option<bool> {
    let read = |n: &str| fs::read_to_string(supply.join(n).join("online")).ok().map(|s| s.trim() != "0");
    match (read("usb"), read("wireless")) {
        (None, None) => None,
        (a, b) => Some(a == Some(true) || b == Some(true)),
    }
}

/// Decides when the cable counts as pulled.
#[derive(Default)]
struct Cable {
    gone_since: Option<Duration>,
}

impl Cable {
    /// An unknown state never switches the phone off: an empty battery may need this charger.
    fn pulled(&mut self, now: Duration, plugged: Option<bool>) -> bool {
        if plugged != Some(false) {
            self.gone_since = None;
            return false;
        }
        now.saturating_sub(*self.gone_since.get_or_insert(now)) >= UNPLUGGED
    }
}

/// The new state of the power key, if these input events (struct input_event, 24 bytes each) change it.
fn power_key(events: &[u8]) -> Option<bool> {
    events.as_chunks::<24>().0.iter().rev().find_map(|e| {
        let (kind, code) = (u16::from_ne_bytes([e[16], e[17]]), u16::from_ne_bytes([e[18], e[19]]));
        let value = i32::from_ne_bytes([e[20], e[21], e[22], e[23]]);
        (kind == 1 && code == KEY_POWER).then_some(value != 0)
    })
}

/// A key bitmap in sysfs: hexadecimal words of 64 bits, the highest first.
fn has_key(bitmap: &str, key: u16) -> bool {
    let word = bitmap.split_whitespace().rev().nth(usize::from(key / 64));
    word.and_then(|w| u64::from_str_radix(w, 16).ok()).is_some_and(|w| w >> (key % 64) & 1 == 1)
}

fn open_power_key() -> Option<File> {
    fs::read_dir("/sys/class/input").ok()?.flatten().find_map(|e| {
        let keys = fs::read_to_string(e.path().join("device/capabilities/key")).ok()?;
        let node = format!("/dev/input/{}", e.file_name().to_string_lossy());
        has_key(&keys, KEY_POWER).then(|| File::options().read(true).custom_flags(libc::O_NONBLOCK).open(node).ok())?
    })
}

fn led(full: bool) {
    for (color, on) in [("red", !full), ("green", full)] {
        check("light", fs::write(format!("{LEDS}/{color}/brightness"), if on { LED_BRIGHTNESS } else { "0" }));
    }
}

fn screens_off() {
    for e in fs::read_dir("/sys/class/backlight").into_iter().flatten().flatten() {
        check("backlight", fs::write(e.path().join("brightness"), "0"));
    }
}

fn wait_readable(f: Option<&File>, ms: libc::c_int) {
    // A negative descriptor is ignored, so this just waits as long as there is no key.
    let mut p = libc::pollfd { fd: f.map_or(-1, |f| f.as_raw_fd()), events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut p, 1, ms) };
}

fn power_off() -> ! {
    unsafe { libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF) };
    reboot("")
}

/// Never returns: ends with a restart or with the phone switched off.
/// `test` leaves the time limit in main.rs running, which ends in the bootloader.
pub fn run(test: bool) -> ! {
    log("charging only");
    if !test {
        check("keep", fs::write("/tmp/keep", ""));
        // The USB port stays on, because computers give more power to a device they know, but without a shell.
        busybox(&["killall", "telnetd"]);
    }
    screens_off();
    let started = Instant::now();
    let (mut cable, mut key, mut held, mut full) = (Cable::default(), None, None::<Instant>, None);
    loop {
        while unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
        lock_disks_if_new();
        if key.is_none() {
            key = open_power_key();
        }
        wait_readable(key.as_ref(), if held.is_some() { 100 } else { 1000 });
        let mut events = [0u8; 24 * 64];
        if let Some(n) = key.as_mut().and_then(|k| k.read(&mut events).ok()) {
            match power_key(&events[..n]) {
                Some(true) => held = held.or(Some(Instant::now())),
                Some(false) => held = None,
                None => {}
            }
        }
        if held.is_some_and(|t| t.elapsed() >= HOLD) {
            log("power key held, starting");
            reboot("");
        }
        if cable.pulled(started.elapsed(), plugged(Path::new(SUPPLY))) {
            log("charger gone, switching off");
            power_off();
        }
        let level = fs::read_to_string(format!("{SUPPLY}/battery/capacity")).ok().and_then(|s| s.trim().parse::<u32>().ok());
        if let Some(level) = level {
            if full != Some(level >= 100) {
                full = Some(level >= 100);
                log(&format!("battery at {level} %"));
                led(level >= 100);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_comes_from_the_bootloader() {
        assert!(requested("androidboot.bootreason = \"usb\"\nandroidboot.mode = \"charger\"\n", ""));
        assert!(!requested("androidboot.mode = \"normal\"\nandroidboot.veritymode = \"charger\"\n", "blanc.disk=ui"));
        assert!(requested("", "blanc.disk=ui androidboot.mode=charger"));
        assert!(requested("", "blanc.disk=ui blanc.charger"));
        assert!(!requested("", ""));
    }

    #[test]
    fn a_short_break_is_not_unplugging() {
        let s = Duration::from_secs;
        let mut c = Cable::default();
        assert!(!c.pulled(s(0), Some(false)));
        assert!(!c.pulled(s(9), Some(false)));
        assert!(!c.pulled(s(10), Some(true)));
        assert!(!c.pulled(s(11), Some(false)));
        assert!(!c.pulled(s(20), Some(false)));
        assert!(c.pulled(s(21), Some(false)));
    }

    #[test]
    fn an_unknown_charger_never_switches_off() {
        let mut c = Cable::default();
        assert!((0..1000).all(|t| !c.pulled(Duration::from_secs(t), None)));
        assert_eq!(plugged(Path::new("/nonexistent")), None);
    }

    #[test]
    fn wireless_counts_as_plugged() {
        let at = std::env::temp_dir().join(format!("blanc-charge-{}", std::process::id()));
        for (n, v) in [("usb", "0\n"), ("wireless", "1\n")] {
            fs::create_dir_all(at.join(n)).unwrap();
            fs::write(at.join(n).join("online"), v).unwrap();
        }
        assert_eq!(plugged(&at), Some(true));
        fs::write(at.join("wireless/online"), "0\n").unwrap();
        assert_eq!(plugged(&at), Some(false));
        fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn power_key_is_found_and_read() {
        // The bitmaps of this phone's power key, volume key and touchscreen.
        assert!(has_key("10000000000000 0", KEY_POWER));
        assert!(!has_key("4000000000000 0", KEY_POWER));
        assert!(!has_key("400000420 0 0 8000 0 0", KEY_POWER));
        let event = |kind: u16, code: u16, value: i32| {
            let mut e = vec![0u8; 16];
            e.extend(kind.to_ne_bytes());
            e.extend(code.to_ne_bytes());
            e.extend(value.to_ne_bytes());
            e
        };
        let press = [event(1, KEY_POWER, 1), event(0, 0, 0)].concat();
        assert_eq!(power_key(&press), Some(true));
        assert_eq!(power_key(&[press, event(1, KEY_POWER, 0)].concat()), Some(false));
        assert_eq!(power_key(&event(1, 114, 1)), None);
        assert_eq!(power_key(&[]), None);
    }
}
