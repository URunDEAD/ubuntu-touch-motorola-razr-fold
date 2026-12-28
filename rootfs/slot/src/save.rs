//! Saved tables: for each disk the blocks before the first and after the last partition, and a list with checksums.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use crate::disk::{Device, Disk, Unlocked};
use crate::gpt::{Copy, Table, BLOCK};
use crate::repair::{bootable, read_copy, restore, Tables};
use crate::sha256;

/// Never more than this many blocks at either end: behind them are partitions, some with personal data.
const MOST: u64 = 32;

fn ends(d: &mut Device) -> Result<(u64, u64), String> {
    let (p, b) = (read_copy(d, Copy::Primary), read_copy(d, Copy::Backup));
    let t = p.as_ref().or(b.as_ref()).map_err(Clone::clone)?;
    // The header's word on where partitions may be is not enough: look at where they are.
    let (first, last) = t.used().unwrap_or((t.header.first_usable, t.header.last_usable));
    let (first, last) = (first.min(t.header.first_usable), last.max(t.header.last_usable));
    if last >= d.blocks() {
        return Err("a partition reaches beyond the disk".into());
    }
    Ok((first.min(MOST), (d.blocks() - 1 - last).min(MOST)))
}

fn save(dir: &Path, name: &str, data: &[u8]) -> Result<String, String> {
    let path = dir.join(name);
    let write = || -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&path)?;
        f.write_all(data)?;
        f.sync_all()
    };
    write().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("{}  {name}\n", sha256::hex(data)))
}

pub fn dump(all: &mut [Device], dir: &Path) -> Result<(), String> {
    if all.is_empty() {
        return Err("no disks".into());
    }
    fs::create_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut sums = String::new();
    for d in all {
        let name = d.name();
        let (head, tail) = ends(d).map_err(|e| format!("{name}: {e}"))?;
        let read = |e: std::io::Error| format!("{name}: {e}");
        let first = d.read(0, head as usize).map_err(read)?;
        let last = d.read(d.blocks() - tail, tail as usize).map_err(read)?;
        if first != d.read(0, head as usize).map_err(read)? || last != d.read(d.blocks() - tail, tail as usize).map_err(read)? {
            return Err(format!("{name}: two readings differ"));
        }
        let state = Tables::read(d).map_or_else(|e| e, |_| "both copies are right and agree".into());
        say!("{name}: {} blocks, saved {head} at the start and {tail} at the end; {state}", d.blocks());
        sums += &save(dir, &format!("{name}-first.bin"), &first)?;
        sums += &save(dir, &format!("{name}-last.bin"), &last)?;
        sums += &save(dir, &format!("{name}-size.txt"), format!("{}\n", d.blocks()).as_bytes())?;
    }
    save(dir, "SHA256SUMS", sums.as_bytes())?;
    File::open(dir).and_then(|f| f.sync_all()).map_err(|e| e.to_string())?;
    say!("{}", sums.trim_end());
    Ok(())
}

/// The saved table of one disk, after checking the checksums.
fn saved(dir: &Path, name: &str) -> Result<(Tables, u64), String> {
    let sums = fs::read_to_string(dir.join("SHA256SUMS")).map_err(|e| format!("{}: {e}", dir.display()))?;
    let load = |file: String| -> Result<Vec<u8>, String> {
        let data = fs::read(dir.join(&file)).map_err(|e| format!("{file}: {e}"))?;
        if !sums.lines().any(|l| l == format!("{}  {file}", sha256::hex(&data))) {
            return Err(format!("{file} does not match SHA256SUMS"));
        }
        Ok(data)
    };
    let (first, last) = (load(format!("{name}-first.bin"))?, load(format!("{name}-last.bin"))?);
    let blocks: u64 = String::from_utf8_lossy(&load(format!("{name}-size.txt"))?).trim().parse().map_err(|_| "bad size".to_string())?;
    let start = blocks - (last.len() / BLOCK) as u64;
    let cut = |data: &[u8], at: u64, count: u64| -> Result<Vec<u8>, String> {
        let at = at as usize * BLOCK;
        data.get(at..at + count as usize * BLOCK).map(<[u8]>::to_vec).ok_or("the saved part is too short".to_string())
    };
    let one = cut(&first, 1, 1)?;
    let h = crate::gpt::header(&one, Copy::Primary, blocks)?;
    let primary = Table::new(&one, &cut(&first, h.entries_block, h.entry_blocks())?, Copy::Primary, blocks)?;
    let one = cut(&last, blocks - 1 - start, 1)?;
    let h = crate::gpt::header(&one, Copy::Backup, blocks)?;
    let at = h.entries_block.checked_sub(start).ok_or("the saved part is too short")?;
    let backup = Table::new(&one, &cut(&last, at, h.entry_blocks())?, Copy::Backup, blocks)?;
    let t = Tables { primary, backup };
    t.agree()?;
    Ok((t, blocks))
}

pub fn same_as_saved(d: &mut Device, dir: &Path, now: &Tables) -> Result<(), String> {
    let (t, blocks) = saved(dir, &d.name())?;
    if t != *now || blocks != d.blocks() {
        return Err("the saved table is not the one on the disk; run `dump` again".into());
    }
    Ok(())
}

/// The saved table that has `boot_b`. Disks can have other names after a restart, so all saved tables are looked at.
///
/// The last value is the number of disks that were saved.
fn saved_target(dir: &Path) -> Result<(Tables, u64, usize), String> {
    let (mut found, mut disks) = (None, 0);
    for e in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let file = e.map_err(|e| e.to_string())?.file_name().to_string_lossy().into_owned();
        let Some(name) = file.strip_suffix("-size.txt") else { continue };
        disks += 1;
        // Tables of other disks may be damaged for all we know; they are not needed here.
        if let Ok((t, blocks)) = saved(dir, name) {
            if t.primary.find("boot_b")?.is_some() && found.replace((t, blocks)).is_some() {
                return Err("boot_b is in two saved tables".into());
            }
        }
    }
    let (t, blocks) = found.ok_or("no saved table with boot_b is whole")?;
    Ok((t, blocks, disks))
}

/// The disk a saved table belongs to: by the disk's own number in either copy, or, if no copy can be read, as the only
/// disk of that size without a table. That counts only if as many disks are here as were saved: the right one may be missing.
fn disk_of(all: &mut [Device], t: &Tables, blocks: u64, saved_disks: usize) -> Result<usize, String> {
    let (mut same, mut blank) = (vec![], vec![]);
    for (n, d) in all.iter_mut().enumerate() {
        let copies = [read_copy(d, Copy::Primary), read_copy(d, Copy::Backup)];
        if copies.iter().flatten().any(|c| c.header.disk_guid == t.primary.header.disk_guid) {
            same.push(n);
        } else if copies.iter().all(Result::is_err) && d.blocks() == blocks {
            blank.push(n);
        }
    }
    match (&same[..], &blank[..]) {
        ([n], _) if all[*n].blocks() == blocks => Ok(*n),
        ([], [n]) if all.len() == saved_disks => Ok(*n),
        _ => Err("cannot tell which disk the saved table belongs to".into()),
    }
}

/// Puts the saved copies back. Works also when neither copy on the disk can be read.
pub fn undo(all: &mut [Device], dir: &Path, may_write: bool) -> Result<(), String> {
    let (t, blocks, disks) = saved_target(dir)?;
    let n = disk_of(all, &t, blocks, disks)?;
    let d = &mut all[n];
    let (p, b) = (read_copy(d, Copy::Primary), read_copy(d, Copy::Backup));
    say!("{}: primary {}, backup {}", d.path.display(), p.as_ref().err().map_or("whole", |e| e), b.as_ref().err().map_or("whole", |e| e));
    if [&p, &b].into_iter().flatten().any(|now| !now.same_layout(&t.primary)) {
        return Err("nothing written: the disk has other partitions than the saved table".into());
    }
    // With no copy left any table is better than none.
    if (p.is_ok() || b.is_ok()) && !bootable(&t)? {
        return Err("nothing written: with the saved table the phone would not start slot b".into());
    }
    if !may_write {
        return Err("nothing written: --write is missing".into());
    }
    say!("opening {} for writing", d.path.display());
    let mut open = Unlocked::new(d, true).map_err(|e| format!("nothing written: {e}"))?;
    let result = restore(open.device, &t);
    let locked = open.lock();
    result.map_err(|e| format!("DO NOT RESTART THE PHONE. {e}"))?;
    locked.map_err(|e| format!("the saved table is back, but the write protection is not: {e}"))?;
    say!("the saved table is back, read from the disk, both copies are right; write protection is back");
    Ok(())
}
