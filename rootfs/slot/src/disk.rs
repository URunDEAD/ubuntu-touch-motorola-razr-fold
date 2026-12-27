//! Disks: the phone's block devices, and image files for tests.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::gpt::BLOCK;

const BLKROSET: libc::c_ulong = 0x125d;
const BLKROGET: libc::c_ulong = 0x125e;
const BLKSSZGET: libc::c_ulong = 0x1268;
const BLKGETSIZE64: libc::c_ulong = 0x8008_1272;

/// What the repair needs of a disk. The tests bring one that loses its power.
pub trait Disk {
    fn blocks(&self) -> u64;
    /// From the medium, not from a cache of the kernel.
    fn read(&mut self, first: u64, count: usize) -> io::Result<Vec<u8>>;
    /// Returns when the data is on the medium.
    fn write(&mut self, first: u64, data: &[u8]) -> io::Result<()>;
}

/// Memory aligned for reads and writes past the kernel's cache.
#[repr(C, align(4096))]
#[derive(Clone)]
struct Aligned([u8; BLOCK]);

fn bytes(b: &[Aligned]) -> &[u8] {
    // SAFETY: `Aligned` is exactly one block of bytes, without padding.
    unsafe { std::slice::from_raw_parts(b.as_ptr().cast(), b.len() * BLOCK) }
}

fn bytes_mut(b: &mut [Aligned]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr().cast(), b.len() * BLOCK) }
}

pub struct Device {
    pub path: PathBuf,
    reader: File,
    writer: Option<File>,
    blocks: u64,
    is_block_device: bool,
}

fn ioctl<T>(f: &File, request: libc::c_ulong, value: &mut T) -> io::Result<()> {
    // SAFETY: each request here reads or writes one value of type T.
    match unsafe { libc::ioctl(f.as_raw_fd(), request as _, value as *mut T) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

impl Device {
    /// Opens for reading only.
    pub fn open(path: &Path) -> io::Result<Self> {
        let reader = OpenOptions::new().read(true).custom_flags(libc::O_DIRECT | libc::O_CLOEXEC).open(path)?;
        let kind = reader.metadata()?.file_type();
        let mut size = reader.metadata()?.len();
        if kind.is_block_device() {
            let mut sector: libc::c_int = 0;
            ioctl(&reader, BLKSSZGET, &mut sector)?;
            if sector as usize != BLOCK {
                return Err(io::Error::other(format!("blocks of {sector} bytes")));
            }
            ioctl(&reader, BLKGETSIZE64, &mut size)?;
        } else if !kind.is_file() {
            return Err(io::Error::other("neither a disk nor a file"));
        }
        if size % BLOCK as u64 != 0 || size < 64 * BLOCK as u64 {
            return Err(io::Error::other(format!("size {size}")));
        }
        Ok(Self { path: path.into(), reader, writer: None, blocks: size / BLOCK as u64, is_block_device: kind.is_block_device() })
    }

    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// The kernel refuses this while any partition of the disk is mounted or otherwise taken.
    fn open_for_writing(&mut self) -> io::Result<()> {
        let flags = libc::O_DIRECT | libc::O_DSYNC | libc::O_CLOEXEC | if self.is_block_device { libc::O_EXCL } else { 0 };
        self.writer = Some(OpenOptions::new().read(true).write(true).custom_flags(flags).open(&self.path)?);
        Ok(())
    }
}

impl Disk for Device {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, first: u64, count: usize) -> io::Result<Vec<u8>> {
        let mut b = vec![Aligned([0; BLOCK]); count];
        self.reader.read_exact_at(bytes_mut(&mut b), first * BLOCK as u64)?;
        Ok(bytes(&b).to_vec())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> io::Result<()> {
        let f = self.writer.as_ref().ok_or_else(|| io::Error::other("not open for writing"))?;
        assert!(data.len().is_multiple_of(BLOCK) && first + (data.len() / BLOCK) as u64 <= self.blocks);
        let mut b = vec![Aligned([0; BLOCK]); data.len() / BLOCK];
        bytes_mut(&mut b).copy_from_slice(data);
        // One request for all blocks: the time in which header and entries do not match is as short as the disk can make it.
        let n = f.write_at(bytes(&b), first * BLOCK as u64)?;
        f.sync_all()?;
        if n != data.len() {
            return Err(io::Error::other(format!("only {n} of {} bytes were taken", data.len())));
        }
        Ok(())
    }
}

/// The write protection of a disk and its partitions, as the kernel reports it.
pub fn is_read_only(path: &Path) -> io::Result<bool> {
    let mut ro: libc::c_int = 0;
    ioctl(&File::open(path)?, BLKROGET, &mut ro)?;
    Ok(ro != 0)
}

fn set_read_only(path: &Path, on: bool) -> io::Result<()> {
    let mut ro: libc::c_int = on.into();
    ioctl(&File::open(path)?, BLKROSET, &mut ro)?;
    if is_read_only(path)? != on {
        return Err(io::Error::other("the write protection did not change"));
    }
    Ok(())
}

/// All disks `sd*` and their partitions, with their write protection.
pub fn protection() -> io::Result<Vec<(PathBuf, bool)>> {
    let mut all = vec![];
    for e in fs::read_dir("/sys/class/block")? {
        let name = e?.file_name().to_string_lossy().into_owned();
        if name.starts_with("sd") {
            let path = Path::new("/dev").join(name);
            let ro = is_read_only(&path)?;
            all.push((path, ro));
        }
    }
    all.sort();
    Ok(all)
}

fn writable() -> io::Result<Vec<PathBuf>> {
    Ok(protection()?.into_iter().filter(|p| !p.1).map(|p| p.0).collect())
}

/// Holds back all signals that can be held back, so that a lost terminal cannot end the program between unlocking and locking.
/// They stay held back until the program ends, which it does right after: the person must get to read how the write went.
fn hold_signals() -> io::Result<()> {
    // SAFETY: a plain value, filled by the first call.
    unsafe {
        let mut all: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        match libc::sigprocmask(libc::SIG_SETMASK, &all, std::ptr::null_mut()) {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// The one exception from the write protection: this disk, not its partitions, for as long as this value lives.
pub struct Unlocked<'a> {
    pub device: &'a mut Device,
    locked: bool,
}

impl<'a> Unlocked<'a> {
    /// `left_open`: the disk itself may be writable already, left so by a program that was killed.
    pub fn new(device: &'a mut Device, left_open: bool) -> io::Result<Self> {
        let own = [device.path.clone()];
        if device.is_block_device {
            let open = writable()?;
            if !(open.is_empty() || left_open && open == own) {
                return Err(io::Error::other(format!("not write-protected before we began: {open:?}")));
            }
        }
        // While the disk is still protected: this is refused if anything on it is in use.
        device.open_for_writing()?;
        // From here on the protection comes back whatever happens: `u` puts it back when it goes away.
        hold_signals()?;
        let u = Self { device, locked: false };
        if u.device.is_block_device {
            set_read_only(&u.device.path, false)?;
            // A protected disk makes the kernel call its partitions protected too. Only now their own flags can be seen.
            let open = writable()?;
            if open != own {
                return Err(io::Error::other(format!("partitions without a write protection of their own: {open:?}")));
            }
        }
        Ok(u)
    }

    /// Closes the exception and proves that everything is protected again.
    pub fn lock(&mut self) -> io::Result<()> {
        self.device.writer = None;
        if self.device.is_block_device {
            set_read_only(&self.device.path, true)?;
            let open = writable()?;
            if !open.is_empty() {
                return Err(io::Error::other(format!("NOT write-protected: {open:?}")));
            }
        }
        self.locked = true;
        Ok(())
    }
}

impl Drop for Unlocked<'_> {
    fn drop(&mut self) {
        if !self.locked {
            if let Err(e) = self.lock() {
                crate::say!("WRITE PROTECTION OF {} IS NOT BACK: {e}", self.device.path.display());
            }
        }
    }
}
