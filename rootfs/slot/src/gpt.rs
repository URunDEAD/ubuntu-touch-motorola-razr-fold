//! GUID partition tables, UEFI specification 2.10, chapter 5.3. Only reading and checking; nothing here touches a disk.

use std::ops::Range;

pub const BLOCK: usize = 4096;
pub const ENTRY: usize = 128;

/// Bits of an entry's attributes that Qualcomm's and Motorola's bootloaders use for the slots.
pub const PRIORITY: u64 = 3 << 48;
pub const ACTIVE: u64 = 1 << 50;
pub const RETRY: u64 = 7 << 51;
pub const SUCCESSFUL: u64 = 1 << 54;
pub const UNBOOTABLE: u64 = 1 << 55;

/// Offsets in the header.
const HEADER_CRC: usize = 16;
const ENTRIES_CRC: usize = 88;
/// Offset of the attributes in an entry.
const ATTRIBUTES: usize = 48;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Copy {
    Primary,
    Backup,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Header {
    pub my_block: u64,
    pub other_block: u64,
    pub first_usable: u64,
    pub last_usable: u64,
    pub disk_guid: [u8; 16],
    pub entries_block: u64,
    pub count: u32,
    size: usize,
}

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 })
    })
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// Reads a header block and checks everything that can be checked without the entries. `blocks` is the size of the disk.
pub fn header(block: &[u8], copy: Copy, blocks: u64) -> Result<Header, String> {
    if block.len() != BLOCK || &block[..8] != b"EFI PART" {
        return Err("no table header".into());
    }
    let size = u32_at(block, 12) as usize;
    if u32_at(block, 8) != 0x0001_0000 || size != 92 {
        return Err(format!("unknown revision or header size {size}"));
    }
    let mut plain = block[..size].to_vec();
    plain[HEADER_CRC..HEADER_CRC + 4].fill(0);
    if crc32(&plain) != u32_at(block, HEADER_CRC) {
        return Err("header checksum is wrong".into());
    }
    let h = Header {
        my_block: u64_at(block, 24),
        other_block: u64_at(block, 32),
        first_usable: u64_at(block, 40),
        last_usable: u64_at(block, 48),
        disk_guid: block[56..72].try_into().unwrap(),
        entries_block: u64_at(block, 72),
        count: u32_at(block, 80),
        size,
    };
    if u32_at(block, 84) as usize != ENTRY || h.count == 0 || h.count > 128 {
        return Err(format!("{} entries of {} bytes are not expected", h.count, u32_at(block, 84)));
    }
    let places = match copy {
        Copy::Primary => (1, blocks - 1),
        Copy::Backup => (blocks - 1, 1),
    };
    if (h.my_block, h.other_block) != places {
        return Err(format!("the headers are said to be at {} and {}, not at {places:?}", h.my_block, h.other_block));
    }
    let end = h.entries_block.checked_add(h.entry_blocks()).ok_or("the entries are beyond any disk")?;
    let entries = h.entries_block..end;
    let fits = match copy {
        Copy::Primary => entries.start == 2 && entries.end <= h.first_usable,
        Copy::Backup => entries.start > h.last_usable && entries.end < blocks,
    };
    if !fits || h.first_usable > h.last_usable || h.last_usable >= blocks {
        return Err(format!("entries at {entries:?}, usable {} to {}: does not fit", h.first_usable, h.last_usable));
    }
    Ok(h)
}

impl Header {
    pub fn entry_bytes(&self) -> usize {
        self.count as usize * ENTRY
    }
    pub fn entry_blocks(&self) -> u64 {
        self.entry_bytes().div_ceil(BLOCK) as u64
    }
}

/// One table copy: the header block and all blocks of the entries, exactly as on the disk.
#[derive(Clone, PartialEq, Debug)]
pub struct Table {
    pub header: Header,
    header_block: Vec<u8>,
    entries: Vec<u8>,
}

impl Table {
    pub fn new(header_block: &[u8], entries: &[u8], copy: Copy, blocks: u64) -> Result<Self, String> {
        let header = header(header_block, copy, blocks)?;
        if entries.len() != header.entry_blocks() as usize * BLOCK {
            return Err("wrong length of the entries".into());
        }
        if crc32(&entries[..header.entry_bytes()]) != u32_at(header_block, ENTRIES_CRC) {
            return Err("checksum of the entries is wrong".into());
        }
        Ok(Self { header, header_block: header_block.to_vec(), entries: entries.to_vec() })
    }

    pub fn header_block(&self) -> &[u8] {
        &self.header_block
    }
    pub fn entries(&self) -> &[u8] {
        &self.entries
    }

    pub fn names(&self) -> impl Iterator<Item = (usize, String)> + '_ {
        (0..self.header.count as usize).filter(|i| self.entry(*i)[..16] != [0; 16]).map(|i| {
            let units: Vec<u16> = self.entry(i)[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
            (i, String::from_utf16_lossy(&units[..end]))
        })
    }

    fn entry(&self, i: usize) -> &[u8] {
        &self.entries[i * ENTRY..(i + 1) * ENTRY]
    }

    /// The number of the entry with this name. Two of the same name are an error.
    pub fn find(&self, name: &str) -> Result<Option<usize>, String> {
        let mut found = self.names().filter(|n| n.1 == name).map(|n| n.0);
        match (found.next(), found.next()) {
            (_, Some(_)) => Err(format!("{name} is there twice")),
            (one, None) => Ok(one),
        }
    }

    /// First and last block that any partition uses. Entries without blocks do not count.
    pub fn used(&self) -> Option<(u64, u64)> {
        let places: Vec<_> = self.names().map(|(i, _)| (u64_at(self.entry(i), 32), u64_at(self.entry(i), 40))).filter(|p| p.0 <= p.1).collect();
        Some((places.iter().map(|p| p.0).min()?, places.iter().map(|p| p.1).max()?))
    }

    /// Whether two tables describe the same partitions at the same places. Attributes and checksums may differ.
    pub fn same_layout(&self, other: &Self) -> bool {
        let plain = |t: &Self| {
            let mut e = t.entries[..t.header.entry_bytes()].to_vec();
            for i in 0..t.header.count as usize {
                e[i * ENTRY + ATTRIBUTES..i * ENTRY + ATTRIBUTES + 8].fill(0);
            }
            e
        };
        let (a, b) = (&self.header, &other.header);
        (a.disk_guid, a.count, a.first_usable, a.last_usable) == (b.disk_guid, b.count, b.first_usable, b.last_usable) && plain(self) == plain(other)
    }

    pub fn attributes(&self, i: usize) -> u64 {
        u64_at(self.entry(i), ATTRIBUTES)
    }

    /// The same table with bits added to one entry's attributes, and both checksums made new.
    pub fn with_bits(&self, i: usize, bits: u64) -> Self {
        let mut t = self.clone();
        let at = i * ENTRY + ATTRIBUTES;
        let value = self.attributes(i) | bits;
        t.entries[at..at + 8].copy_from_slice(&value.to_le_bytes());
        let crc = crc32(&t.entries[..self.header.entry_bytes()]);
        t.header_block[ENTRIES_CRC..ENTRIES_CRC + 4].copy_from_slice(&crc.to_le_bytes());
        t.header_block[HEADER_CRC..HEADER_CRC + 4].fill(0);
        let crc = crc32(&t.header_block[..self.header.size]);
        t.header_block[HEADER_CRC..HEADER_CRC + 4].copy_from_slice(&crc.to_le_bytes());
        t
    }

    /// Where the two tables differ: offsets in the header block, offsets in the entries.
    pub fn differences(&self, other: &Self) -> (Vec<usize>, Vec<usize>) {
        let differ = |a: &[u8], b: &[u8]| (0..a.len().max(b.len())).filter(|i| a.get(*i) != b.get(*i)).collect();
        (differ(&self.header_block, &other.header_block), differ(&self.entries, &other.entries))
    }

    /// Bytes of the header that `with_bits` may change.
    pub fn checksum_bytes() -> [Range<usize>; 2] {
        [HEADER_CRC..HEADER_CRC + 4, ENTRIES_CRC..ENTRIES_CRC + 4]
    }
    /// The byte of the entries that holds the slot flags of entry `i`.
    pub fn flag_byte(i: usize) -> usize {
        i * ENTRY + ATTRIBUTES + 6
    }
}

pub fn describe(attributes: u64) -> String {
    let yes = |bit: u64| if attributes & bit != 0 { "yes" } else { "no" };
    format!("priority {} active {} retry {} successful {} unbootable {}", (attributes & PRIORITY) >> 48, yes(ACTIVE), (attributes & RETRY) >> 51,
            yes(SUCCESSFUL), yes(UNBOOTABLE))
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksum() {
        assert_eq!(super::crc32(b"123456789"), 0xcbf4_3926);
    }
}
