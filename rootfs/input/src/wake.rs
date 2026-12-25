//! Wakes the phone on a double tap and on unfolding.
//!
//! With the screen off, the touch driver recognises the double tap and reports it on an input device of
//! its own, with a gamepad button that the display server ignores. This passes it on as the wake-up key,
//! which can only switch the screen on, never off. Whether the driver looks for double taps at all is
//! the user's choice: Ubuntu Touch's setting writes to the driver (`DoubleTapToWake` in `blanc.yaml`).
//!
//! The vendor's `sensors.moto.so` would take these devices for itself. The port's `hals.conf` leaves it out.

use std::fs::File;
use std::io::{self, Read, Write};
use std::thread;

use crate::evdev::*;

type Event = (u16, u16, i32);
/// Inner display, cover display, hinge. The first two send BTN_TRIGGER_HAPPY6, the last SW_LID.
const DEVICES: [(&str, Event); 3] = [
    ("double-tap", (EV_KEY, 0x2c5, 1)),
    ("s-double-tap", (EV_KEY, 0x2c5, 1)),
    ("MotFlip_LID", (5, 0, 0)),
];
const KEY_WAKEUP: u16 = 143;

fn watch(name: &str, wanted: Event, mut key: &File) -> io::Result<()> {
    let mut device = File::open(find(name))?;
    println!("watching {name}");
    let mut buffer = [0u8; EVENT_SIZE * 64];
    loop {
        let n = device.read(&mut buffer)?;
        if events(&buffer[..n]).any(|e| e == wanted) {
            println!("woken by {name}");
            for value in [1, 0] {
                key.write_all(bytes(&event(EV_KEY, KEY_WAKEUP, value)))?;
                key.write_all(bytes(&event(EV_SYN, SYN_REPORT, 0)))?;
            }
        }
    }
}

pub fn run() -> io::Result<()> {
    let key: &File = Box::leak(Box::new(virtual_device("blanc-wake", &[KEY_WAKEUP], &[], None)?));
    // One thread each: a device that never appears must not stop the others.
    let watchers = DEVICES.map(|(name, wanted)| thread::spawn(move || (name, watch(name, wanted, key))));
    for watcher in watchers {
        if let Ok((name, Err(e))) = watcher.join() {
            eprintln!("{name}: {e}");
        }
    }
    Err(io::Error::other("all devices are gone"))
}
