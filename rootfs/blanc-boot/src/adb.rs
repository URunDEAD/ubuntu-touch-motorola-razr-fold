//! Adds Ubuntu Touch's own `adbd` to the USB port. Usually `usb-moded` does that.
//!
//! systemd runs these three around `adbd.service`, see `blanc-adb.service` in the overlay.

use crate::{PHABLET, ffs, usb};
use std::fs;
use std::io;

/// Where `adbd` looks.
const DEV: &str = "/dev/usb-ffs/adb";
/// The Android container has already taken the name "adb", and the kernel allows each name once.
const NAME: &str = "ut-adb";

pub fn mount() -> io::Result<()> {
    ffs::mount(NAME, DEV, PHABLET)
}

/// The files can be there before the kernel accepts the function.
fn ready() -> io::Result<()> {
    let file = format!("{}/functions/ffs.{NAME}/ready", usb::GADGET);
    for _ in 0..50 {
        if fs::read_to_string(&file)?.trim() == "1" {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(io::Error::other("adbd is not ready"))
}

pub fn start() -> io::Result<()> {
    if !usb::wait_for(&format!("{DEV}/ep1"), 10) {
        return Err(io::Error::other("adbd did not describe its USB function"));
    }
    ready()?;
    ffs::attach(NAME, true)
}

pub fn stop() -> io::Result<()> {
    ffs::attach(NAME, false)
}
