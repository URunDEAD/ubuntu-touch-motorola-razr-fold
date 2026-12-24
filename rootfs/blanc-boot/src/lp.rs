//! Android logical partition metadata (the table inside `super`), read for one given slot.

use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek, SeekFrom};

const GEOMETRY: u64 = 4096;
const FIRST_METADATA: u64 = GEOMETRY + 2 * 4096;
const DISABLED: u32 = 1 << 3;

#[derive(Debug, PartialEq, Clone)]
pub struct Extent {
    /// Both in 512-byte sectors.
    pub start: u64,
    pub len: u64,
}

#[derive(Debug, Clone)]
pub struct Partition {
    pub name: String,
    pub attributes: u32,
    pub extents: Vec<Extent>,
}

pub fn bad(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

fn num<const N: usize>(b: &[u8], at: usize) -> io::Result<[u8; N]> {
    b.get(at..).and_then(|b| b.get(..N)).and_then(|s| s.try_into().ok()).ok_or_else(|| bad("metadata is truncated"))
}
fn u32at(b: &[u8], at: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(num(b, at)?))
}
fn u64at(b: &[u8], at: usize) -> io::Result<u64> {
    Ok(u64::from_le_bytes(num(b, at)?))
}

/// `meta` starts at the metadata header. Checksums are verified.
pub fn parse(meta: &[u8]) -> io::Result<Vec<Partition>> {
    if u32at(meta, 0)? != 0x414C_5030 {
        return Err(bad("bad metadata magic"));
    }
    let header = u32at(meta, 8)? as usize;
    let tables = u32at(meta, 44)? as usize;
    let mut head = meta.get(..header).filter(|h| h.len() >= 128).ok_or_else(|| bad("bad header size"))?.to_vec();
    head[12..44].fill(0);
    if Sha256::digest(&head)[..] != meta[12..44] {
        return Err(bad("header checksum does not match"));
    }
    let body = meta.get(header..).and_then(|b| b.get(..tables)).ok_or_else(|| bad("bad table size"))?;
    if Sha256::digest(body)[..] != meta[48..80] {
        return Err(bad("table checksum does not match"));
    }
    let table = |i: usize| -> io::Result<(usize, usize, usize)> {
        let at = 80 + i * 12;
        Ok((u32at(meta, at)? as usize, u32at(meta, at + 4)? as usize, u32at(meta, at + 8)? as usize))
    };
    let ((parts, nparts, psize), (exts, nexts, esize)) = (table(0)?, table(1)?);
    let mut out = Vec::new();
    for i in 0..nparts {
        let p = parts + i * psize;
        let raw: [u8; 36] = num(body, p)?;
        let name = String::from_utf8_lossy(raw.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
        let (first, count) = (u32at(body, p + 40)? as usize, u32at(body, p + 44)? as usize);
        if first + count > nexts {
            return Err(bad(format!("{name}: extent out of range")));
        }
        let mut extents = Vec::new();
        for x in first..first + count {
            let e = exts + x * esize;
            match (u32at(body, e + 8)?, u32at(body, e + 20)?) {
                (0, 0) => extents.push(Extent { start: u64at(body, e + 12)?, len: u64at(body, e)? }),
                t => return Err(bad(format!("{name}: unsupported extent {t:?}"))),
            }
        }
        out.push(Partition { name, attributes: u32at(body, p + 36)?, extents });
    }
    Ok(out)
}

/// Reads the table for a slot (0 = a, 1 = b), falling back to its backup copy.
pub fn read(dev: &mut (impl Read + Seek), slot: u32) -> io::Result<Vec<Partition>> {
    let mut geo = [0u8; 52];
    dev.seek(SeekFrom::Start(GEOMETRY))?;
    dev.read_exact(&mut geo)?;
    if u32at(&geo, 0)? != 0x616C_4467 {
        return Err(bad("no logical partition geometry found"));
    }
    let (max, slots) = (u32at(&geo, 40)?, u32at(&geo, 44)?);
    if slot >= slots || max == 0 || max > 1 << 20 {
        return Err(bad(format!("slot {slot} not present (max size {max}, {slots} slots)")));
    }
    let mut last = bad("unreadable");
    for copy in [slot, slots + slot] {
        let mut meta = vec![0u8; max as usize];
        dev.seek(SeekFrom::Start(FIRST_METADATA + u64::from(max) * u64::from(copy)))?;
        dev.read_exact(&mut meta)?;
        match parse(&meta) {
            Ok(p) => return Ok(p),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Whether the `misc` partition says that no system update is waiting or being merged.
///
/// Finished updates leave their "-cow" entries in the table until the next update, so those alone
/// prove nothing. This is `misc_virtual_ab_message` from AOSP's bootloader_message.h, which the
/// bootloader reports as `snapshot-update-status`. Anything unknown counts as unfinished.
pub fn merge_finished(misc: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut m = [0u8; 7];
    misc.seek(SeekFrom::Start(32 * 1024))?;
    misc.read_exact(&mut m)?;
    Ok(m[..6] == [2, 0xB0, 0x0A, 0x74, 0x56, 0])
}

/// Finds `name`, refusing anything that would show stale or half-updated content.
pub fn find<'a>(parts: &'a [Partition], name: &str, merged: bool) -> io::Result<&'a Partition> {
    if let Some(cow) = parts.iter().find(|p| p.name.ends_with("-cow")).filter(|_| !merged) {
        return Err(bad(format!("{} exists and the system update is not merged yet, boot Android first", cow.name)));
    }
    let p = parts.iter().find(|p| p.name == name).ok_or_else(|| bad(format!("no partition {name}")))?;
    if p.extents.is_empty() {
        return Err(bad(format!("{name} is empty in this slot's table")));
    }
    if p.attributes & DISABLED != 0 {
        return Err(bad(format!("{name} is disabled")));
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn meta(name: &str, extents: u32) -> Vec<u8> {
        let mut m = vec![0u8; 4096];
        let mut put = |at: usize, b: &[u8]| m[at..at + b.len()].copy_from_slice(b);
        put(0, &0x414C_5030u32.to_le_bytes());
        put(8, &128u32.to_le_bytes());
        put(44, &76u32.to_le_bytes());
        for (i, v) in [0u32, 1, 52, 52, 1, 24].iter().enumerate() {
            put(80 + i * 4, &v.to_le_bytes());
        }
        put(128, name.as_bytes());
        put(128 + 44, &extents.to_le_bytes());
        put(180, &8u64.to_le_bytes());
        put(192, &2048u64.to_le_bytes());
        let t = Sha256::digest(&m[128..204]);
        m[48..80].copy_from_slice(&t);
        let h = Sha256::digest(&m[..128]);
        m[12..44].copy_from_slice(&h);
        m
    }

    fn image(slots: [Vec<u8>; 4]) -> Cursor<Vec<u8>> {
        let mut v = vec![0u8; 12288];
        v[4096..4100].copy_from_slice(&0x616C_4467u32.to_le_bytes());
        v[4136..4140].copy_from_slice(&4096u32.to_le_bytes());
        v[4140..4144].copy_from_slice(&2u32.to_le_bytes());
        slots.iter().for_each(|s| v.extend_from_slice(s));
        Cursor::new(v)
    }

    #[test]
    fn reads_the_requested_slot() {
        let mut i = image([meta("vendor_a", 1), meta("vendor_b", 1), meta("x", 1), meta("y", 1)]);
        assert_eq!(read(&mut i, 0).unwrap()[0].name, "vendor_a");
        let b = read(&mut i, 1).unwrap();
        assert_eq!(find(&b, "vendor_b", true).unwrap().extents, [Extent { start: 2048, len: 8 }]);
        assert!(find(&b, "vendor_a", true).is_err());
        assert!(read(&mut i, 2).is_err());
    }

    #[test]
    fn falls_back_to_the_backup_copy() {
        let mut broken = meta("vendor_b", 1);
        broken[130] ^= 1;
        let mut i = image([meta("a", 1), broken, meta("a", 1), meta("backup_b", 1)]);
        assert_eq!(read(&mut i, 1).unwrap()[0].name, "backup_b");
    }

    #[test]
    fn refuses_unsafe_tables() {
        assert!(parse(&[0; 200]).is_err());
        assert!(parse(&meta("v", 1)[..150]).is_err());
        assert!(parse(&meta("v", 2)).is_err());
        assert!(find(&parse(&meta("vendor_b", 0)).unwrap(), "vendor_b", true).is_err());
        let mut p = parse(&meta("vendor_b", 1)).unwrap();
        p.push(Partition { name: "vendor_b-cow".into(), attributes: 0, extents: vec![] });
        assert!(find(&p, "vendor_b", false).is_err(), "an unfinished update is refused");
        assert!(find(&p, "vendor_b", true).is_ok(), "leftovers of a finished one are not");
    }

    #[test]
    fn merge_status() {
        let misc = |b: [u8; 7]| {
            let mut v = vec![0u8; 32768];
            v.extend(b);
            Cursor::new(v)
        };
        assert!(merge_finished(&mut misc([2, 0xB0, 0x0A, 0x74, 0x56, 0, 1])).unwrap());
        for status in 1..=4 {
            assert!(!merge_finished(&mut misc([2, 0xB0, 0x0A, 0x74, 0x56, status, 1])).unwrap());
        }
        assert!(!merge_finished(&mut misc([0; 7])).unwrap(), "no record");
        assert!(merge_finished(&mut Cursor::new(vec![0u8; 100])).is_err());
    }
}
