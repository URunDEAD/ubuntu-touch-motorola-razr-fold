//! Gives the cover display the brightness of the inner one.
//!
//! The power service knows one backlight, the inner display's. It also sets that one while the cover
//! display is in use. Each change is copied. A display that is off keeps the value for later.

use std::fs;
use std::io::{self, Read};

use crate::evdev::{uevents, wait};

const INNER: &str = "/sys/class/backlight/panel0-backlight/brightness";
const COVER: &str = "/sys/class/backlight/panel1-backlight/brightness";

pub fn run() -> io::Result<()> {
    let mut messages = uevents()?;
    let mut buffer = [0u8; 8192];
    let mut copied = String::new();
    loop {
        let now = fs::read_to_string(INNER)?;
        if now != copied {
            fs::write(COVER, now.trim_end())?;
            copied = now;
        }
        loop {
            wait(&[&messages])?;
            match messages.read(&mut buffer) {
                Ok(n) if !buffer[..n].windows(17).any(|w| w == b"/panel0-backlight") => {}
                // Also when messages were lost: this only compares the state.
                _ => break,
            }
        }
    }
}
