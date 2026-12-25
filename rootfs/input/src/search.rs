//! Lets the AI key open the app drawer with its search field.
//!
//! The key is a plain search key, which Lomiri ignores. Lomiri opens the drawer for Super + A, so that
//! is what this sends. With the screen off, the key switches it on instead, as on Android.

use std::fs::{self, File};
use std::io::{self, Read, Write};

use crate::evdev::*;

const KEY_A: u16 = 30;
const KEY_LEFTMETA: u16 = 125;
const KEY_WAKEUP: u16 = 143;
const KEY_SEARCH: u16 = 217;

/// `mask` is the kernel's list of a device's keys: 64-bit words in hex, highest first.
fn has_key(mask: &str, key: u16) -> bool {
    let word = mask.split_whitespace().rev().nth(key as usize / 64);
    word.and_then(|w| u64::from_str_radix(w, 16).ok()).is_some_and(|w| w >> (key % 64) & 1 == 1)
}

pub fn run() -> io::Result<()> {
    // The volume key's device has the same name.
    let path = find_with("gpio-keys", |d| fs::read_to_string(d.join("capabilities/key")).is_ok_and(|m| has_key(&m, KEY_SEARCH)));
    let mut device = File::open(path)?;
    let mut out = virtual_device("blanc-search", &[KEY_A, KEY_LEFTMETA, KEY_WAKEUP], &[], None)?;
    let mut buffer = [0u8; EVENT_SIZE * 64];
    loop {
        let n = device.read(&mut buffer)?;
        if !events(&buffer[..n]).any(|e| e == (EV_KEY, KEY_SEARCH, 1)) {
            continue;
        }
        let keys: &[_] = if screen_on() { &[(KEY_LEFTMETA, 1), (KEY_A, 1), (KEY_A, 0), (KEY_LEFTMETA, 0)] } else { &[(KEY_WAKEUP, 1), (KEY_WAKEUP, 0)] };
        for &(key, value) in keys {
            out.write_all(bytes(&event(EV_KEY, key, value)))?;
            out.write_all(bytes(&event(EV_SYN, SYN_REPORT, 0)))?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_in_the_kernels_list() {
        assert!(has_key("2000000 0 0 0", KEY_SEARCH));
        assert!(!has_key("8000000000000 0", KEY_SEARCH));
        assert!(has_key("8000000000000 0", 115));
    }
}
