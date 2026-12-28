//! While `boot` holds Android's kernel, a plain restart would start Android without its data. It then may offer a
//! factory reset, which would erase Ubuntu Touch. So such a restart goes to the bootloader instead.

use crate::{log, storage};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// The command line of a boot image (header version 3 or 4), if it starts Ubuntu Touch from `userdata`.
fn ours(image: &mut (impl Read + Seek)) -> io::Result<Option<String>> {
    let mut header = [0u8; 44 + 1536];
    image.seek(SeekFrom::Start(0))?;
    image.read_exact(&mut header)?;
    let cmdline = String::from_utf8_lossy(&header[44..]);
    let cmdline = cmdline.trim_end_matches('\0');
    let starts_us = &header[..8] == b"ANDROID!" && header[40] >= 3 && cmdline.split_whitespace().any(|w| w.starts_with("blanc.disk="));
    Ok(starts_us.then(|| cmdline.to_string()))
}

/// The partition `boot` of the running slot.
pub fn boot() -> io::Result<File> {
    let name = format!("PARTNAME=boot{}", storage::running_slot()?);
    for e in fs::read_dir("/sys/class/block")? {
        let e = e?;
        if fs::read_to_string(e.path().join("uevent")).is_ok_and(|t| t.lines().any(|l| l == name)) {
            return File::open(Path::new("/dev").join(e.file_name()));
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, name))
}

pub fn our_cmdline() -> io::Result<Option<String>> {
    ours(&mut boot()?)
}

/// Runs as the last thing before a restart. A restart with a target of its own is left alone, except for the
/// recovery: that is Android's too, and all it offers is to erase the phone.
pub fn guard() -> io::Result<()> {
    let target = fs::read_to_string("/run/systemd/reboot-param").unwrap_or_default();
    if !matches!(target.trim(), "" | "recovery") {
        return Ok(());
    }
    match our_cmdline() {
        Ok(Some(_)) => return Ok(()),
        Ok(None) => log("boot holds Android's kernel: restarting into the bootloader"),
        // The bootloader is safe in both cases.
        Err(e) => log(&format!("cannot tell what boot holds ({e}): restarting into the bootloader")),
    }
    unsafe {
        libc::sync();
        libc::syscall(
            libc::SYS_reboot,
            libc::LINUX_REBOOT_MAGIC1,
            libc::LINUX_REBOOT_MAGIC2,
            libc::LINUX_REBOOT_CMD_RESTART2,
            c"bootloader".as_ptr(),
        );
    }
    Err(io::Error::last_os_error())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn image(version: u8, cmdline: &str) -> Cursor<Vec<u8>> {
        let mut v = vec![0u8; 4096];
        v[..8].copy_from_slice(b"ANDROID!");
        v[40] = version;
        v[44..44 + cmdline.len()].copy_from_slice(cmdline.as_bytes());
        Cursor::new(v)
    }

    #[test]
    fn recognises_our_boot_image() {
        assert_eq!(ours(&mut image(4, "rdinit=/blanc-init blanc.disk=ui panic=10")).unwrap().as_deref(), Some("rdinit=/blanc-init blanc.disk=ui panic=10"));
        assert!(ours(&mut image(4, "")).unwrap().is_none());
        assert!(ours(&mut image(4, "rdinit=/blanc-init blanc.ram=ui")).unwrap().is_none());
        assert!(ours(&mut Cursor::new(vec![0u8; 4096])).unwrap().is_none());
        assert!(ours(&mut Cursor::new(vec![0u8; 100])).is_err());
    }
}
