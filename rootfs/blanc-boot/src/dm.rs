//! Read-only linear device-mapper nodes, through the kernel's ioctl interface.

use crate::lp::Extent;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

const HEADER: usize = 312;
const SPEC: usize = 40;
const READONLY: u32 = 1;
const CREATE: u64 = 3;
const REMOVE: u64 = 4;
const SUSPEND: u64 = 6; // without the suspend flag this activates the table
const LOAD: u64 = 9;

fn header(name: &str, size: usize, targets: usize, flags: u32) -> Vec<u8> {
    let mut b = vec![0u8; size];
    for (i, v) in [4u32, 0, 0, size as u32, HEADER as u32, targets as u32, 0, flags].iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[48..48 + name.len()].copy_from_slice(name.as_bytes());
    b
}

fn table(name: &str, backing: &str, extents: &[Extent]) -> Vec<u8> {
    let params: Vec<String> = extents.iter().map(|e| format!("{backing} {}", e.start)).collect();
    let step = |p: &String| SPEC + (p.len() + 8) / 8 * 8; // NUL terminated, 8-byte aligned
    let mut b = header(name, HEADER + params.iter().map(step).sum::<usize>(), extents.len(), READONLY);
    let (mut at, mut sector) = (HEADER, 0u64);
    for (e, p) in extents.iter().zip(&params) {
        b[at..at + 8].copy_from_slice(&sector.to_le_bytes());
        b[at + 8..at + 16].copy_from_slice(&e.len.to_le_bytes());
        b[at + 20..at + 24].copy_from_slice(&(step(p) as u32).to_le_bytes());
        b[at + 24..at + 30].copy_from_slice(b"linear");
        b[at + SPEC..at + SPEC + p.len()].copy_from_slice(p.as_bytes());
        at += step(p);
        sector += e.len;
    }
    b
}

fn call(control: &File, cmd: u64, buf: &mut [u8]) -> io::Result<()> {
    let request = (3 << 30) | ((HEADER as u64) << 16) | (0xfd << 8) | cmd;
    let r = unsafe { libc::ioctl(control.as_raw_fd(), request as _, buf.as_mut_ptr()) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Maps `extents` of the device `backing` ("major:minor") and returns the new node's path.
pub fn map(name: &str, backing: &str, extents: &[Extent]) -> io::Result<String> {
    let control = File::options().read(true).write(true).open("/dev/mapper/control")?;
    let mut b = header(name, HEADER, 0, 0);
    if call(&control, CREATE, &mut b).is_err() {
        // Left over from an earlier run of this unit. Fails if it is still in use.
        call(&control, REMOVE, &mut header(name, HEADER, 0, 0))?;
        b = header(name, HEADER, 0, 0);
        call(&control, CREATE, &mut b)?;
    }
    call(&control, LOAD, &mut table(name, backing, extents))?;
    call(&control, SUSPEND, &mut header(name, HEADER, 0, READONLY))?;
    let dev = u64::from_le_bytes(b[40..48].try_into().expect("8 bytes"));
    Ok(format!("/dev/dm-{}", (dev & 0xff) | ((dev >> 12) & 0xfff00)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_layout() {
        let b = table("blanc-x", "8:68", &[Extent { start: 2048, len: 16 }, Extent { start: 9999, len: 8 }]);
        let u32s = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let u64s = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        assert_eq!((u32s(12) as usize, u32s(16), u32s(20), u32s(28)), (b.len(), 312, 2, READONLY));
        assert_eq!(&b[48..56], b"blanc-x\0");
        assert_eq!((u64s(312), u64s(320), u32s(332)), (0, 16, 56));
        assert_eq!(&b[352..362], b"8:68 2048\0");
        assert_eq!((u64s(368), u64s(376)), (16, 8));
        assert_eq!(b.len() % 8, 0);
    }
}
