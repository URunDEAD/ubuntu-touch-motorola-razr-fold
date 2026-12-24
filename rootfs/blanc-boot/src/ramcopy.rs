//! RAM copies of the small partitions that Android's side insists on writing.
//!
//! Motorola's `utags` driver and hardware script use `hw` and `utags`; the modem's file server
//! `rmt_storage` uses `modemst1`, `modemst2` and `fsc`. All of them fail on write-protected flash.
//! They get loop devices with fixed numbers over copies in /run instead. The kernel driver looks
//! the names up here, on the Ubuntu side; the container's names are redirected by
//! vendor.qti.rmt_storage.rc.

use crate::{log, lp, os};
use std::fs::{self, File, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{symlink, PermissionsExt};

const LOOP_CTL_ADD: libc::c_ulong = 0x4c80;
const LOOP_SET_FD: libc::c_ulong = 0x4c00;
const DIR: &str = "/run/blanc/parts";
const NAMES: &str = "/dev/block/by-name";
/// Also used in vendor.qti.rmt_storage.rc.
const COPIES: [(&str, u32); 6] =
    [("hw", 100), ("utags", 101), ("utagsBackup", 102), ("modemst1", 103), ("modemst2", 104), ("fsc", 105)];

fn attach(number: u32, image: &str) -> io::Result<String> {
    let control = File::options().read(true).write(true).open("/dev/loop-control")?;
    if let Err(e) = os(unsafe { libc::ioctl(control.as_raw_fd(), LOOP_CTL_ADD as _, libc::c_ulong::from(number)) }) {
        if e.raw_os_error() != Some(libc::EEXIST) {
            return Err(e);
        }
    }
    let node = format!("/dev/loop{number}");
    let (dev, file) = (File::options().read(true).write(true).open(&node)?, File::options().read(true).write(true).open(image)?);
    os(unsafe { libc::ioctl(dev.as_raw_fd(), LOOP_SET_FD as _, file.as_raw_fd()) })?;
    Ok(node)
}

/// `find` gives the flash node of a partition name.
pub fn run(find: impl Fn(&str) -> Option<String>) -> io::Result<()> {
    fs::create_dir_all(DIR)?;
    fs::set_permissions(DIR, Permissions::from_mode(0o700))?;
    fs::create_dir_all(NAMES)?;
    for (name, number) in COPIES {
        let link = format!("{NAMES}/{name}");
        if fs::symlink_metadata(&link).is_ok() {
            continue; // already done
        }
        let flash = find(name).ok_or_else(|| lp::bad(format!("no partition {name}")))?;
        let image = format!("{DIR}/{name}");
        io::copy(&mut File::open(flash)?, &mut File::create(&image)?)?;
        symlink(attach(number, &image)?, &link)?;
    }
    log("hw, utags and modem storage are RAM copies; changes to them are lost on reboot");
    // The driver was loaded before the names existed.
    for tree in ["hw", "config"] {
        let reload = format!("/proc/{tree}/reload");
        if let Err(e) = fs::write(&reload, "1") {
            log(&format!("{reload}: {e}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_container_uses_the_same_loop_numbers() {
        let rc = include_str!("../../../overlay/system/usr/share/halium-overlay/vendor/etc/init/vendor.qti.rmt_storage.rc");
        for (name, number) in COPIES {
            for dir in ["by-name", "bootdevice/by-name"] {
                let line = format!("symlink /dev/block/loop{number} /dev/block/{dir}/{name}");
                assert!(rc.lines().any(|l| l.trim() == line), "missing: {line}");
            }
        }
        // The service must not start by itself, before the names point at the copies.
        assert!(rc.lines().any(|l| l.trim() == "disabled"));
    }
}
