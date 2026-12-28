//! Changes one flag in both copies of a table, or puts saved copies back.
//!
//! The backup copy is written first. Whoever reads the table looks at the primary copy first, so while the backup is being
//! written nobody depends on it, and the first write to this disk ever done by us happens where a mistake costs nothing.
//! Only when the backup has been read back from the disk and is right does the primary follow. At every moment at least one
//! copy is whole, and a power cut can leave only the old state, the new state, or a broken primary with a new backup.
//! Stock Android and the bootloader write the primary first; then a cut leaves a broken primary with an old backup.

use crate::disk::Disk;
use crate::gpt::{Copy, Table, ACTIVE, BLOCK, RETRY, SUCCESSFUL, UNBOOTABLE};

/// Both copies of one table.
#[derive(Clone, PartialEq, Debug)]
pub struct Tables {
    pub primary: Table,
    pub backup: Table,
}

impl Tables {
    /// Reads both copies and refuses unless each is right by itself and they say the same.
    pub fn read(disk: &mut impl Disk) -> Result<Self, String> {
        let t = Self { primary: read_copy(disk, Copy::Primary)?, backup: read_copy(disk, Copy::Backup)? };
        t.agree()?;
        Ok(t)
    }

    pub fn agree(&self) -> Result<(), String> {
        let (p, b) = (&self.primary.header, &self.backup.header);
        let same = p.disk_guid == b.disk_guid && p.count == b.count && (p.first_usable, p.last_usable) == (b.first_usable, b.last_usable);
        let n = p.entry_bytes();
        if !same || self.primary.entries()[..n] != self.backup.entries()[..n.min(self.backup.entries().len())] {
            return Err("primary and backup table do not agree".into());
        }
        Ok(())
    }

    fn with_bits(&self, i: usize, bits: u64) -> Self {
        Self { primary: self.primary.with_bits(i, bits), backup: self.backup.with_bits(i, bits) }
    }
}

pub fn read_copy(disk: &mut impl Disk, copy: Copy) -> Result<Table, String> {
    let blocks = disk.blocks();
    let at = if copy == Copy::Primary { 1 } else { blocks - 1 };
    let mut read = |first, count| disk.read(first, count).map_err(|e| format!("{copy:?}: {e}"));
    let block = read(at, 1)?;
    let h = crate::gpt::header(&block, copy, blocks).map_err(|e| format!("{copy:?}: {e}"))?;
    let entries = read(h.entries_block, h.entry_blocks() as usize)?;
    Table::new(&block, &entries, copy, blocks).map_err(|e| format!("{copy:?}: {e}"))
}

/// Finds `boot_b` and refuses unless its state is the one this repair was made for.
pub fn expected_state(t: &Tables) -> Result<usize, String> {
    let i = t.primary.find("boot_b")?.ok_or("there is no boot_b on this disk")?;
    let a = t.primary.attributes(i);
    let state = crate::gpt::describe(a);
    if a & SUCCESSFUL != 0 {
        return Err(format!("nothing to do, boot_b is marked successful already: {state}"));
    }
    if a & ACTIVE == 0 || a & UNBOOTABLE != 0 || a & RETRY == 0 {
        return Err(format!("boot_b is not active, bootable and with attempts left: {state}"));
    }
    Ok(i)
}

/// The tables with `boot_b` marked successful, checked to differ in one bit and the checksums only.
pub fn plan(old: &Tables) -> Result<Tables, String> {
    let i = expected_state(old)?;
    let new = old.with_bits(i, SUCCESSFUL);
    new.agree()?;
    for (o, n) in [(&old.primary, &new.primary), (&old.backup, &new.backup)] {
        let (header, entries) = o.differences(n);
        let allowed = Table::checksum_bytes();
        if header.iter().any(|at| !allowed.iter().any(|r| r.contains(at))) || entries != [Table::flag_byte(i)] {
            return Err(format!("the plan would change other bytes: {header:?} {entries:?}"));
        }
        if o.entries()[entries[0]] ^ n.entries()[entries[0]] != (SUCCESSFUL >> 48) as u8 {
            return Err("the plan would change other bits".into());
        }
    }
    Ok(new)
}

/// How far a write got, for the message to the person.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The disk is as it was.
    Untouched(String),
    /// The primary copy is whole, the backup is not certain.
    Backup(String),
    /// The backup is whole and new, the primary is not certain.
    Primary(String),
}

/// Writes both copies, backup first, each read back from the disk before the next step.
pub fn write(disk: &mut impl Disk, old: &Tables, new: &Tables) -> Result<(), Failure> {
    match Tables::read(disk) {
        Ok(now) if now == *old => {}
        Ok(_) => return Err(Failure::Untouched("the table is no longer the one that was checked".into())),
        Err(e) => return Err(Failure::Untouched(e)),
    }
    put(disk, &new.backup, Copy::Backup).map_err(Failure::Backup)?;
    put(disk, &new.primary, Copy::Primary).map_err(Failure::Primary)?;
    match Tables::read(disk) {
        Ok(now) if now == *new => Ok(()),
        Ok(_) => Err(Failure::Primary("both copies are whole but not what was written".into())),
        Err(e) => Err(Failure::Primary(e)),
    }
}

/// Writes one copy, tries a second time if it does not read back right.
pub fn put(disk: &mut impl Disk, t: &Table, copy: Copy) -> Result<(), String> {
    let (first, data) = layout(t, copy);
    let count = data.len();
    let mut image = vec![];
    for (i, new) in data.iter().enumerate() {
        match new {
            Some(new) => image.extend_from_slice(new),
            // Blocks between the entries and the header stay as they are. Only these are read: a block of the table itself
            // that cannot be read can often still be written.
            None => image.extend(disk.read(first + i as u64, 1).map_err(|e| format!("block {} between entries and header: {e}", first + i as u64))?),
        }
    }
    let mut last = String::new();
    for _ in 0..2 {
        let result = disk.write(first, &image);
        match (result, disk.read(first, count), read_copy(disk, copy)) {
            (Ok(()), Ok(back), Ok(table)) if back == image && table == *t => return Ok(()),
            (r, back, table) => last = format!("write {r:?}, read back equal: {}, table: {:?}", back.is_ok_and(|b| b == image), table.err()),
        }
    }
    Err(last)
}

/// Whether the bootloader would start slot b with this table.
pub fn bootable(t: &Tables) -> Result<bool, String> {
    let i = t.primary.find("boot_b")?.ok_or("no boot_b")?;
    let a = t.primary.attributes(i);
    Ok(a & UNBOOTABLE == 0 && a & ACTIVE != 0 && (a & SUCCESSFUL != 0 || a & RETRY != 0))
}

/// Puts saved tables back. The broken copy first, so that a whole one stays until then; with both whole, the backup first as
/// always; with both broken, each is tried whatever becomes of the other.
pub fn restore(disk: &mut impl Disk, saved: &Tables) -> Result<(), String> {
    let (primary, backup) = (read_copy(disk, Copy::Primary).is_ok(), read_copy(disk, Copy::Backup).is_ok());
    let order = if !primary && backup { [Copy::Primary, Copy::Backup] } else { [Copy::Backup, Copy::Primary] };
    let mut failed = vec![];
    for copy in order {
        if let Err(e) = put(disk, if copy == Copy::Primary { &saved.primary } else { &saved.backup }, copy) {
            failed.push(format!("{copy:?} copy: {e}"));
            // The other copy is the only whole one then, and must not be risked.
            if primary || backup {
                break;
            }
        }
    }
    if !failed.is_empty() {
        return Err(failed.join("; "));
    }
    match Tables::read(disk) {
        Ok(now) if now == *saved => Ok(()),
        Ok(_) => Err("the table does not read back as saved".into()),
        Err(e) => Err(e),
    }
}

/// First block and contents of one copy: entries and header in one piece. `None` for blocks that do not belong to it.
fn layout(t: &Table, copy: Copy) -> (u64, Vec<Option<&[u8]>>) {
    let entries = t.entries().chunks(BLOCK).map(Some);
    match copy {
        Copy::Primary => (1, std::iter::once(Some(t.header_block())).chain(entries).collect()),
        Copy::Backup => {
            let gap = (t.header.my_block - t.header.entries_block - t.header.entry_blocks()) as usize;
            (t.header.entries_block, entries.chain(std::iter::repeat_n(None, gap)).chain([Some(t.header_block())]).collect())
        }
    }
}

#[cfg(test)]
pub mod tests;
