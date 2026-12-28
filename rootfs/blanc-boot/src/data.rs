//! A filesystem of its own for Android's /data.
//!
//! When Android's init ends in an orderly way and cannot unmount /data, it orders the kernel to shut that filesystem down
//! (EXT4_IOC_SHUTDOWN). /data used to be a folder of `userdata`, so /home and the system image went down with it.
//! Now it lies in the file `blanc-data.img` in that same folder, `android-data`, so a reset erases it like before.

use crate::{log, lp, os, storage::{mount, mounted}};
use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{chown, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const FOLDER: &str = "/userdata/android-data";
/// writable-paths binds the folder here. The filesystem goes on top.
const AT: &str = "/var/lib/android-data";
/// Where Ubuntu Touch binds it on, in this order.
const VIEWS: [&str; 2] = ["/android/data", "/var/lib/lxc/android/rootfs/data"];
const IMAGE: &str = "blanc-data.img";
const UNFINISHED: &str = "blanc-data.img.new";
/// Ubuntu Touch's own /cache. An order to reset the phone lies in there and must be found without the image.
const CACHE: &str = "cache";
const RUN: &str = "/run/blanc/data";
/// Lies over /proc/sysrq-trigger in the container, see rootfs/build-rootfs.
const NO_ORDERS: &str = "/run/blanc/sysrq-trigger";
const MIB: u64 = 1 << 20;
const USUAL: u64 = 2048 * MIB;
/// What stays free for the rest of the system.
const SPARE: u64 = 256 * MIB;

fn run(program: &str, args: &[&str]) -> io::Result<String> {
    let o = Command::new(program).args(args).output()?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
    }
    Err(lp::bad(format!("{program}: {}: {}", o.status, String::from_utf8_lossy(&o.stderr).trim())))
}

fn device(path: &str) -> io::Result<u64> {
    Ok(fs::metadata(path)?.dev())
}

fn separate(path: &str) -> io::Result<bool> {
    Ok(device(path)? != device(FOLDER)?)
}

fn statfs(path: &str) -> io::Result<libc::statfs> {
    let c = CString::new(path).map_err(io::Error::other)?;
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    os(unsafe { libc::statfs(c.as_ptr(), &mut s) })?;
    Ok(s)
}

/// False after the order to shut down, and after errors that made the kernel stop writing.
fn alive() -> bool {
    let probe = format!("{AT}/.blanc-probe");
    let r = File::create(&probe).and_then(|f| f.sync_all());
    let _ = fs::remove_file(&probe);
    !matches!(r.map_err(|e| e.raw_os_error()), Err(Some(libc::EIO | libc::EROFS | libc::ESHUTDOWN)))
}

fn detach(path: &str) -> io::Result<()> {
    let c = CString::new(path).map_err(io::Error::other)?;
    os(unsafe { libc::umount2(c.as_ptr(), libc::MNT_DETACH) }).map_err(|e| io::Error::other(format!("unmount {path}: {e}")))
}

/// Sizes to try: room to grow, or what the content needs.
fn sizes(used: u64) -> [u64; 2] {
    [USUAL.max(2 * used), used + used / 8 + 256 * MIB].map(|s| s.next_multiple_of(MIB))
}

fn choose(used: u64, free: u64) -> Option<u64> {
    sizes(used).into_iter().find(|s| s + SPARE <= free)
}

/// One per 16 KiB as usual, or room for twice the files.
fn inodes(size: u64, files: u64) -> u64 {
    (size / 16384).max(2 * files + 1024)
}

/// Everything in the folder that belongs into the image.
fn old_entries(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all = fs::read_dir(folder)?.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>()?;
    all.retain(|p| ![IMAGE, UNFINISHED, CACHE].iter().any(|n| p.ends_with(n)));
    Ok(all)
}

/// A loop device of its own each time: `mount -o loop` would take the old one again, with the filesystem that was shut down.
fn mount_image(image: &str, at: &str) -> io::Result<()> {
    let node = run("/usr/sbin/losetup", &["--find", "--show", image])?;
    let r = mount(&node, at, "ext4", libc::MS_NOATIME | libc::MS_NOSUID | libc::MS_NODEV, "errors=remount-ro");
    if r.is_ok() {
        // Freed blocks stay with the file, or a full phone could later refuse Android a write.
        let limit = format!("/sys/block/{}/queue/discard_max_bytes", node.trim_start_matches("/dev/"));
        if let Err(e) = fs::write(&limit, "0") {
            log(&format!("{limit}: {e}"));
        }
    }
    // While it is in use, this only means: goes away with the mount.
    run("/usr/sbin/losetup", &["--detach", &node])?;
    r
}

/// Copies what is there into a new filesystem. The image gets its name when it is complete, so an interrupted copy starts anew.
fn make() -> io::Result<()> {
    let (new, at) = (format!("{FOLDER}/{UNFINISHED}"), format!("{RUN}/new"));
    let old = old_entries(Path::new(FOLDER))?;
    // Sum of all: bytes, or files.
    let total = |how: &str| -> io::Result<u64> {
        let mut du = vec!["-scx", how, "--"];
        du.extend(old.iter().filter_map(|p| p.to_str()));
        run("/usr/bin/du", &du)?.lines().last().and_then(|l| l.split_whitespace().next()?.parse().ok()).ok_or_else(|| lp::bad("du gives no sum"))
    };
    let (used, files) = if old.is_empty() { (0, 0) } else { (total("-B1")?, total("--inodes")?) };
    let s = statfs(FOLDER)?;
    let free = s.f_bavail as u64 * s.f_bsize as u64;
    let size = choose(used, free).ok_or_else(|| lp::bad(format!("{} MiB are free, not enough", free / MIB)))?;
    log(&format!("Android's data gets a filesystem of its own: {} MiB for {} MiB", size / MIB, used / MIB));
    let file = File::create(&new)?;
    // All of it now, so that it can never run out of space later.
    os(unsafe { libc::fallocate(file.as_raw_fd(), 0, 0, size as libc::off_t) })?;
    run("/usr/sbin/mke2fs", &["-q", "-F", "-t", "ext4", "-b", "4096", "-m", "0", "-O", "^orphan_file,^metadata_csum_seed", "-L", "android-data", "-N", &inodes(size, files).to_string(),
        "-E", "nodiscard,lazy_itable_init=0,lazy_journal_init=0", &new])?;
    fs::create_dir_all(&at)?;
    mount_image(&new, &at)?;
    let copied = copy(&old, &at);
    detach(&at)?;
    copied?;
    file.sync_all()?;
    fs::rename(&new, format!("{FOLDER}/{IMAGE}"))?;
    File::open(FOLDER)?.sync_all()
}

fn like(from: &str, to: &str) -> io::Result<()> {
    let m = fs::metadata(from)?;
    chown(to, Some(m.uid()), Some(m.gid()))?;
    fs::set_permissions(to, m.permissions())
}

fn copy(old: &[PathBuf], to: &str) -> io::Result<()> {
    if !old.is_empty() {
        // Owners, modes, times, links and extended attributes.
        let mut args = vec!["-a", "-t", to, "--"];
        args.extend(old.iter().map(|p| p.to_str().ok_or_else(|| lp::bad("unusual name"))).collect::<io::Result<Vec<_>>>()?);
        run("/usr/bin/cp", &args)?;
    }
    let (from, cache) = (format!("{FOLDER}/{CACHE}"), format!("{to}/{CACHE}"));
    if Path::new(&from).is_dir() {
        fs::create_dir(&cache)?;
        like(&from, &cache)?;
    }
    like(FOLDER, to)?;
    // Reports write errors too, which closing a file does not.
    os(unsafe { libc::syncfs(File::open(to)?.as_raw_fd()) })
}

fn remove(p: &Path) -> io::Result<()> {
    if fs::symlink_metadata(p)?.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }
}

fn from_image() -> io::Result<()> {
    let image = format!("{FOLDER}/{IMAGE}");
    let _ = fs::remove_file(format!("{FOLDER}/{UNFINISHED}"));
    if !Path::new(&image).exists() {
        make().inspect_err(|_| {
            let _ = fs::remove_file(format!("{FOLDER}/{UNFINISHED}"));
        })?;
    }
    // Usually this only repeats the journal. Status 1 means repaired.
    let status = |how: &str| Command::new("/usr/sbin/e2fsck").args([how, &image]).output().map(|o| o.status.code().unwrap_or(8));
    if status("-p")? > 1 {
        log(&format!("Android's data needs a repair, e2fsck -y: {}", status("-y")?));
    }
    mount_image(&image, AT)?;
    if !alive() {
        detach(AT)?;
        return Err(lp::bad("the image cannot be written"));
    }
    // Left over from the copy, or written by an older system that knows nothing of the image. The image counts.
    for p in old_entries(Path::new(FOLDER))? {
        if let Err(e) = remove(&p) {
            log(&format!("{}: {e}", p.display()));
        }
    }
    Ok(())
}

/// Android sees its old data, and what it writes is gone after a restart. Neither tmpfs nor overlayfs knows the order to shut down.
fn in_memory() -> io::Result<()> {
    if !Path::new(&format!("{FOLDER}/{IMAGE}")).exists() {
        let [upper, work] = ["upper", "work"].map(|d| format!("{RUN}/{d}"));
        fs::create_dir_all(&upper)?;
        fs::create_dir_all(&work)?;
        like(FOLDER, &upper)?;
        let options = format!("lowerdir={FOLDER},upperdir={upper},workdir={work}");
        match mount("overlay", AT, "overlay", libc::MS_NOSUID | libc::MS_NODEV, &options) {
            Ok(()) => return Ok(()),
            Err(e) => log(&e.to_string()),
        }
    }
    mount("blanc-data", AT, "tmpfs", libc::MS_NOSUID | libc::MS_NODEV, "size=512m")?;
    like(FOLDER, AT)
}

/// Before the container starts, each time. Without a filesystem of its own under /data this fails, and the container does not start.
pub fn setup() -> io::Result<()> {
    fs::create_dir_all(RUN)?;
    File::create(NO_ORDERS)?;
    // From memory, /userdata is a tmpfs.
    if statfs(FOLDER)?.f_type as u32 == libc::TMPFS_MAGIC as u32 {
        return Ok(());
    }
    let mut views = vec![];
    if separate(AT)? {
        if alive() {
            return Ok(());
        }
        log("the filesystem of Android's data was shut down; mounting it again");
        for v in VIEWS {
            if Path::new(v).is_dir() && separate(v)? {
                views.push(v);
            }
        }
        for at in VIEWS.into_iter().rev().filter(|v| views.contains(v)).chain([AT]) {
            // Unmounting one can unmount the other with it.
            let old = device(at)?;
            while device(at)? == old && mounted(at) {
                detach(at)?;
            }
        }
    }
    if device(FOLDER)? != device("/userdata")? {
        return Err(lp::bad(format!("something is mounted on {FOLDER}")));
    }
    // The bind and /userdata share their mounts: without this, the image would appear on the folder that holds it, and hide it.
    mount("", AT, "", libc::MS_PRIVATE, "")?;
    if let Err(e) = from_image() {
        log(&format!("Android's data stays in memory this time: {e}"));
        in_memory()?;
    }
    if !separate(AT)? {
        return Err(lp::bad(format!("{AT} is not a filesystem of its own")));
    }
    for v in views {
        if device(v)? != device(AT)? {
            mount(AT, v, "", libc::MS_BIND, "")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_follows_content_and_space() {
        let gib = 1024 * MIB;
        assert_eq!(choose(0, 400 * gib), Some(USUAL));
        assert_eq!(choose(3 * gib, 400 * gib), Some(6 * gib));
        assert_eq!(choose(100 * MIB, gib), Some(369 * MIB), "a nearly full phone");
        assert_eq!(choose(100 * MIB, 500 * MIB), None);
        assert_eq!(choose(gib, gib), None);
        assert_eq!((inodes(USUAL, 1500), inodes(256 * MIB, 40_000)), (131_072, 81_024));
    }

    #[test]
    fn cache_and_image_are_not_moved() {
        let at = std::env::temp_dir().join(format!("blanc-data-{}", std::process::id()));
        for d in ["cache/recovery", "vendor", "vendor_de"] {
            fs::create_dir_all(at.join(d)).unwrap();
        }
        fs::write(at.join(IMAGE), "").unwrap();
        fs::write(at.join(UNFINISHED), "").unwrap();
        let mut left = old_entries(&at).unwrap();
        left.sort();
        assert_eq!(left, [at.join("vendor"), at.join("vendor_de")]);
        fs::remove_dir_all(at).unwrap();
    }
}
