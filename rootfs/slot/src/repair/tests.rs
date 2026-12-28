//! Power cuts and faulty writes, on a disk with the phone's layout in memory.

use std::collections::BTreeMap;
use std::io;

use super::*;
use crate::gpt::{crc32, ENTRY, PRIORITY};

const BLOCKS: u64 = 307_200;
/// Slot b's disk: names, first and last block as in Motorola's published layout.
pub const LAYOUT: [(&str, u64, u64); 43] = [
    ("uefi_b", 32, 2591), ("xbl_ramdump_b", 2592, 3103), ("aop_b", 3104, 3231), ("aop_config_b", 3232, 3359), ("tz_b", 3360, 4383),
    ("tz_qti_config_b", 4384, 4415), ("hyp_b", 4416, 6463), ("storsec_b", 6464, 6495), ("devcfg_b", 6496, 6623), ("keymaster_b", 6624, 6751),
    ("spuservice_b", 6752, 6879), ("prov_b", 6880, 6943), ("abl_b", 6944, 7199), ("cpucp_b", 7200, 7711), ("cpucp_dtb_b", 7712, 7967),
    ("soccp_b", 7968, 8223), ("soccp_debug_b", 8224, 8479), ("soccp_dcd_b", 8480, 8495), ("pdp_b", 8496, 9519), ("pdp_cdb_b", 9520, 9551),
    ("tz_ac_config_b", 9552, 9583), ("hyp_ac_config_b", 9584, 9615), ("dcp_b", 9616, 10639), ("secretkeeper_b", 10640, 10703), ("qupfw_b", 10704, 10735),
    ("uefisecapp_b", 10736, 11247), ("spss_b", 11248, 11503), ("vbmeta_b", 11504, 11519), ("vbmeta_system_b", 11520, 11535), ("fsg_b", 11536, 20479),
    ("modem_b", 20480, 118783), ("bluetooth_b", 118784, 122879), ("dsp_b", 122880, 173823), ("logo_b", 173824, 190207), ("boot_b", 190208, 214783),
    ("init_boot_b", 214784, 216831), ("recovery_b", 216832, 242431), ("vendor_boot_b", 242432, 267007), ("dtbo_b", 267008, 273151), ("pvmfw_b", 273152, 273407),
    ("pvmfw_signed_b", 273408, 293119), ("mot_reserved_b", 293120, 301311), ("last_parti5", 301312, 301311),
];

/// Attributes as they should be now: Android's marks everywhere, `boot_b` flashed since and started six times.
fn attributes(name: &str) -> u64 {
    match name {
        "boot_b" => 0x1000_0000_0000_0048 | PRIORITY | ACTIVE | 1 << 51,
        n if n.ends_with("_b") => 0x1000_0000_0000_0068 | SUCCESSFUL,
        _ => 0x48,
    }
}

/// A whole table for a disk. `count` entries, backup entries directly before the header or `gap` blocks earlier.
pub fn tables(count: usize, gap: u64, boot_b: Option<u64>) -> Vec<(u64, Vec<u8>)> {
    let mut entries = vec![0u8; (count * ENTRY).next_multiple_of(BLOCK)];
    for (i, (name, first, last)) in LAYOUT.iter().enumerate() {
        let e = &mut entries[i * ENTRY..(i + 1) * ENTRY];
        e[..16].fill(0x20 + i as u8);
        e[16..32].fill(0x80 + i as u8);
        e[32..40].copy_from_slice(&first.to_le_bytes());
        e[40..48].copy_from_slice(&last.to_le_bytes());
        let a = if *name == "boot_b" { boot_b.unwrap_or(attributes(name)) } else { attributes(name) };
        e[48..56].copy_from_slice(&a.to_le_bytes());
        for (n, u) in name.encode_utf16().enumerate() {
            e[56 + 2 * n..58 + 2 * n].copy_from_slice(&u.to_le_bytes());
        }
    }
    let blocks = (entries.len() / BLOCK) as u64;
    let backup_entries = BLOCKS - 1 - gap - blocks;
    let header = |my: u64, other: u64, at: u64| {
        let mut h = vec![0u8; BLOCK];
        h[..8].copy_from_slice(b"EFI PART");
        for (at, v) in [(8, 0x1_0000u32), (12, 92), (80, count as u32), (84, 128), (88, crc32(&entries[..count * ENTRY]))] {
            h[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (o, v) in [(24, my), (32, other), (40, 6u64.max(2 + blocks)), (48, backup_entries - 1), (72, at)] {
            h[o..o + 8].copy_from_slice(&v.to_le_bytes());
        }
        h[56..72].copy_from_slice(b"RAZR-TEST-DISK-F");
        let crc = crc32(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    };
    let mut out = vec![(1, header(1, BLOCKS - 1, 2)), (BLOCKS - 1, header(BLOCKS - 1, 1, backup_entries))];
    for (i, b) in entries.chunks(BLOCK).enumerate() {
        out.push((2 + i as u64, b.to_vec()));
        out.push((backup_entries + i as u64, b.to_vec()));
    }
    out
}

/// What goes wrong at write number `at`, counted in requests.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    None,
    /// The request fails and nothing arrives.
    Error { at: usize },
    /// It says all is well, but one bit is wrong on the medium, once.
    Flipped { at: usize },
    /// It says all is well and does nothing, from then on.
    Ignored { from: usize },
    /// Requests that begin in this half of the disk fail for good.
    Half { end: bool },
}

#[derive(Clone)]
pub struct Memory {
    blocks: BTreeMap<u64, Vec<u8>>,
    log: Vec<(u64, Vec<u8>)>,
    fault: Fault,
    /// Blocks that cannot be read until they are written.
    unreadable: std::collections::BTreeSet<u64>,
}

impl Memory {
    pub fn new(count: usize, gap: u64, boot_b: Option<u64>) -> Self {
        Self { blocks: tables(count, gap, boot_b).into_iter().collect(), log: vec![], fault: Fault::None, unreadable: Default::default() }
    }
    /// Blocks that were never written read as zero.
    fn same_as(&self, other: &Self) -> bool {
        let full = |m: &Self| m.blocks.iter().filter(|b| b.1.iter().any(|x| *x != 0)).map(|(k, v)| (*k, v.clone())).collect::<Vec<_>>();
        full(self) == full(other)
    }
    fn set(&mut self, first: u64, data: &[u8]) {
        for (i, b) in data.chunks(BLOCK).enumerate() {
            self.blocks.insert(first + i as u64, b.to_vec());
            self.unreadable.remove(&(first + i as u64));
        }
    }
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        BLOCKS
    }
    fn read(&mut self, first: u64, count: usize) -> io::Result<Vec<u8>> {
        if self.unreadable.range(first..first + count as u64).next().is_some() {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        Ok((first..first + count as u64).flat_map(|b| self.blocks.get(&b).cloned().unwrap_or(vec![0; BLOCK])).collect())
    }
    fn write(&mut self, first: u64, data: &[u8]) -> io::Result<()> {
        let n = self.log.len();
        self.log.push((first, data.to_vec()));
        let mut data = data.to_vec();
        match self.fault {
            Fault::Error { at } if at == n => return Err(io::Error::other("the disk refuses")),
            Fault::Ignored { from } if n >= from => return Ok(()),
            Fault::Half { end } if end == (first > BLOCKS / 2) => return Err(io::Error::other("the disk refuses")),
            Fault::Flipped { at } if at == n => data[BLOCK + 7] ^= 1,
            _ => {}
        }
        self.set(first, &data);
        Ok(())
    }
}

/// All states a power cut can leave: before, and for each request any set of its blocks, one of them possibly half written.
pub fn after_power_cut(start: &Memory, log: &[(u64, Vec<u8>)]) -> Vec<(String, Memory)> {
    let mut out = vec![("untouched".to_string(), start.clone())];
    let mut before = start.clone();
    for (n, (first, data)) in log.iter().enumerate() {
        let count = data.len() / BLOCK;
        for set in 0..1u32 << count {
            for torn in 0..=count {
                if torn > 0 && set & 1 << (torn - 1) == 0 {
                    continue;
                }
                let mut d = before.clone();
                for i in (0..count).filter(|i| set & 1 << i != 0) {
                    let at = first + i as u64;
                    let mut block = data[i * BLOCK..(i + 1) * BLOCK].to_vec();
                    if torn == i + 1 {
                        // Half of the block is lost and reads as zero.
                        block[..BLOCK / 2].fill(0);
                    }
                    d.blocks.insert(at, block);
                }
                out.push((format!("write{n}-blocks{set:0count$b}-torn{torn}"), d));
            }
        }
        before.set(*first, data);
    }
    out
}

fn repaired(start: &Memory) -> (Memory, Tables, Tables, Result<(), Failure>) {
    let mut d = start.clone();
    let old = Tables::read(&mut d).unwrap();
    let new = plan(&old).unwrap();
    let r = write(&mut d, &old, &new);
    (d, old, new, r)
}

#[test]
fn changes_one_bit_and_the_checksums() {
    let start = Memory::new(43, 0, None);
    let (mut d, old, new, r) = repaired(&start);
    assert_eq!(r, Ok(()));
    assert_eq!(Tables::read(&mut d).unwrap(), new);
    let i = new.primary.find("boot_b").unwrap().unwrap();
    assert_eq!(new.primary.attributes(i), old.primary.attributes(i) | SUCCESSFUL);
    assert_eq!(d.log.len(), 2, "one request for each copy");
    assert!(d.log[0].0 > 6, "the backup comes first");
    let changed: Vec<_> = d.blocks.iter().filter(|(k, v)| start.blocks.get(k) != Some(v)).map(|(k, _)| *k).collect();
    assert_eq!(changed, [1, 3, BLOCKS - 2, BLOCKS - 1], "header and one block of entries in each copy");
}

#[test]
fn a_power_cut_always_leaves_a_whole_copy() {
    for (count, gap) in [(43, 0), (43, 3), (128, 0)] {
        let start = Memory::new(count, gap, None);
        let (done, old, new, _) = repaired(&start);
        let states = after_power_cut(&start, &done.log);
        assert!(states.len() > 20);
        for (name, mut d) in states {
            let (p, b) = (read_copy(&mut d, Copy::Primary), read_copy(&mut d, Copy::Backup));
            match (&p, &b) {
                (Ok(p), _) => assert!(*p == old.primary || *p == new.primary, "{name}"),
                (Err(_), Ok(b)) => assert!(*b == new.backup, "{name}: a broken primary needs the new backup"),
                (Err(p), Err(b)) => panic!("{name}: nothing left: {p}; {b}"),
            }
            // The saved table can be put back from every such state, and the result is the old disk.
            restore(&mut d, &old).unwrap();
            assert!(d.same_as(&start), "{name}");
        }
    }
}

#[test]
fn a_bad_write_stops_before_the_other_copy() {
    let start = Memory::new(43, 0, None);
    let old = Tables::read(&mut start.clone()).unwrap();
    let new = plan(&old).unwrap();
    // One failure is repaired by the second try.
    for fault in [Fault::Error { at: 0 }, Fault::Flipped { at: 0 }, Fault::Error { at: 1 }, Fault::Flipped { at: 1 }] {
        let mut d = Memory { fault, ..start.clone() };
        assert_eq!(write(&mut d, &old, &new), Ok(()), "{fault:?}");
        assert_eq!(Tables::read(&mut d).unwrap(), new);
    }
    // A backup that never arrives leaves the primary alone.
    let mut d = Memory { fault: Fault::Ignored { from: 0 }, ..start.clone() };
    assert!(matches!(write(&mut d, &old, &new), Err(Failure::Backup(_))));
    assert!(d.log.iter().all(|w| w.0 > 6), "the primary must not be written");
    assert!(d.same_as(&start));
    let mut d = Memory { fault: Fault::Ignored { from: 1 }, ..start.clone() };
    assert!(matches!(write(&mut d, &old, &new), Err(Failure::Primary(_))));
}

fn broken(d: &mut Memory, blocks: &[u64]) {
    for b in blocks {
        d.blocks.get_mut(b).unwrap()[100] ^= 1;
        d.blocks.get_mut(b).unwrap()[20] ^= 1;
    }
}

#[test]
fn restores_what_can_be_restored() {
    let start = Memory::new(43, 0, None);
    let old = Tables::read(&mut start.clone()).unwrap();
    // Both copies broken, one half of the disk refuses: the other copy must still come back.
    for end in [false, true] {
        let mut d = Memory { fault: Fault::Half { end }, ..start.clone() };
        broken(&mut d, &[1, BLOCKS - 1]);
        assert!(restore(&mut d, &old).is_err());
        assert_eq!(read_copy(&mut d, if end { Copy::Primary } else { Copy::Backup }).unwrap(), if end { old.primary.clone() } else { old.backup.clone() });
    }
    // One copy broken and it cannot be written: the whole one is not touched.
    for (block, end) in [(1, false), (BLOCKS - 1, true)] {
        let mut d = Memory { fault: Fault::Half { end }, ..start.clone() };
        broken(&mut d, &[block]);
        assert!(restore(&mut d, &old).is_err());
        assert!(d.log.iter().all(|w| (w.0 > BLOCKS / 2) == end), "the whole copy was written");
    }
    // Blocks that cannot be read, but written.
    for lost in [vec![1], vec![2, 3], vec![BLOCKS - 1], vec![1, 2, 3, BLOCKS - 3, BLOCKS - 2, BLOCKS - 1]] {
        let mut d = start.clone();
        d.unreadable.extend(&lost);
        restore(&mut d, &old).unwrap();
        assert!(d.same_as(&start), "{lost:?}");
    }
}

#[test]
fn keeps_blocks_between_entries_and_header() {
    let mut start = Memory::new(43, 3, None);
    for b in 2..5 {
        start.blocks.insert(BLOCKS - b, vec![b as u8; BLOCK]);
    }
    let (d, _, _, r) = repaired(&start);
    assert_eq!(r, Ok(()));
    assert!((2..5).all(|b| d.blocks[&(BLOCKS - b)] == vec![b as u8; BLOCK]));
}

#[test]
fn refuses_every_other_state() {
    let ok = attributes("boot_b");
    let refused = |a: u64| plan(&Tables::read(&mut Memory::new(43, 0, Some(a))).unwrap()).is_err();
    assert!(!refused(ok));
    assert!(refused(ok | SUCCESSFUL) && refused(ok | UNBOOTABLE) && refused(ok & !ACTIVE) && refused(ok & !RETRY));
}

#[test]
fn refuses_damaged_or_different_tables() {
    let start = Memory::new(43, 0, None);
    for (block, at) in [(1, 30), (1, 90), (2, 10), (3, 5), (BLOCKS - 1, 60), (BLOCKS - 2, 40), (BLOCKS - 3, 1)] {
        let mut d = start.clone();
        d.blocks.get_mut(&block).unwrap()[at] ^= 4;
        assert!(Tables::read(&mut d).is_err(), "block {block} byte {at}");
    }
    // Two whole copies that differ: the backup is from the repaired disk.
    let (done, ..) = repaired(&start);
    let mut d = start.clone();
    for b in [BLOCKS - 3, BLOCKS - 2, BLOCKS - 1] {
        d.blocks.insert(b, done.blocks[&b].clone());
    }
    assert!(read_copy(&mut d, Copy::Backup).is_ok());
    assert_eq!(Tables::read(&mut d).unwrap_err(), "primary and backup table do not agree");
}

#[test]
fn refuses_when_the_disk_changed_since_the_check() {
    let start = Memory::new(43, 0, None);
    let old = Tables::read(&mut start.clone()).unwrap();
    let new = plan(&old).unwrap();
    let mut d = Memory::new(43, 0, Some(attributes("boot_b") & !RETRY));
    assert!(matches!(write(&mut d, &old, &new), Err(Failure::Untouched(_))));
    assert!(d.log.is_empty());
}

/// Writes the states for other programs to judge: `BLANC_SLOT_STATES=<dir> cargo test export -- --ignored`.
#[test]
#[ignore]
fn export() {
    let dir = std::path::PathBuf::from(std::env::var("BLANC_SLOT_STATES").unwrap());
    let start = Memory::new(43, 0, None);
    let (done, ..) = repaired(&start);
    let mut all = after_power_cut(&start, &done.log);
    all.push(("repaired".into(), done));
    for (name, d) in all {
        let mut out = vec![];
        for (at, b) in &d.blocks {
            out.extend(at.to_le_bytes());
            out.extend(b);
        }
        std::fs::write(dir.join(name), out).unwrap();
    }
}
