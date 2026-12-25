//! Adds Ubuntu Touch's own `adbd` to the USB port. Usually `usb-moded` does that.
//!
//! systemd runs these three around `adbd.service`, see `blanc-adb.service` in the overlay.

use crate::{PHABLET, ffs, os, usb};
use std::fs;
use std::io;
use std::ptr::null;

const PARENT: &std::ffi::CStr = c"/dev/usb-ffs";
/// Where `adbd` looks.
const DEV: &str = "/dev/usb-ffs/adb";
/// The Android container has already taken the name "adb", and the kernel allows each name once.
const NAME: &str = "ut-adb";
/// Marks our own directory in the list of mounts.
const MARK: &std::ffi::CStr = c"blanc-adb";

/// Android mounts its own, unused ADB function at the same place, and that shows up out here too.
/// So `adbd` gets a directory of its own there that Android's mounts do not reach.
pub fn mount() -> io::Result<()> {
    let ours = MARK.to_string_lossy();
    if !fs::read_to_string("/proc/self/mounts")?.lines().any(|l| l.split(' ').next() == Some(&ours)) {
        fs::create_dir_all(PARENT.to_string_lossy().as_ref())?;
        // SAFETY: all strings outlive the calls, and null means "not given".
        unsafe {
            os(libc::mount(MARK.as_ptr(), PARENT.as_ptr(), c"tmpfs".as_ptr(), 0, c"mode=755,size=64k".as_ptr().cast()))?;
            os(libc::mount(null(), PARENT.as_ptr(), null(), libc::MS_PRIVATE, null()))?;
        }
    }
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
