//! Wakes the phone on a double tap.
//!
//! With the screen off, the touch driver recognises the double tap and reports it on an input device of
//! its own, with a gamepad button that the display server ignores. This passes it on as the wake-up key,
//! which can only switch the screen on, never off. Whether the driver looks for double taps at all is
//! the user's choice: Ubuntu Touch's setting writes to the driver (`DoubleTapToWake` in `blanc.yaml`).
//!
//! The vendor's `sensors.moto.so` would take these devices for itself. The port's `hals.conf` leaves it out.

use std::fs::File;
use std::io::{self, Read, Write};

use crate::evdev::*;

/// Inner display and cover.
const DEVICES: [&str; 2] = ["double-tap", "s-double-tap"];
const DOUBLE_TAP: u16 = 0x2c5; // BTN_TRIGGER_HAPPY6
const KEY_WAKEUP: u16 = 143;

fn is_double_tap(data: &[u8]) -> bool {
    events(data).any(|e| e == (EV_KEY, DOUBLE_TAP, 1))
}

pub fn run() -> io::Result<()> {
    let mut taps = [File::open(find(DEVICES[0]))?, File::open(find(DEVICES[1]))?];
    let mut key = virtual_device("blanc-wake", KEY_WAKEUP, &[], None)?;
    println!("waiting for double taps");
    let mut buffer = [0u8; EVENT_SIZE * 64];
    loop {
        let ready = wait(&[&taps[0], &taps[1]])?;
        for (tap, _) in taps.iter_mut().zip(ready).filter(|(_, ready)| *ready) {
            let n = tap.read(&mut buffer)?;
            if is_double_tap(&buffer[..n]) {
                println!("double tap");
                for value in [1, 0] {
                    key.write_all(bytes(&event(EV_KEY, KEY_WAKEUP, value)))?;
                    key.write_all(bytes(&event(EV_SYN, SYN_REPORT, 0)))?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_double_tap_wakes() {
        let data = |code, value| bytes(&event(EV_KEY, code, value)).to_vec();
        assert!(is_double_tap(&data(DOUBLE_TAP, 1)));
        assert!(!is_double_tap(&data(DOUBLE_TAP, 0)));
        assert!(!is_double_tap(&data(DOUBLE_TAP - 3, 1))); // single tap
    }
}
