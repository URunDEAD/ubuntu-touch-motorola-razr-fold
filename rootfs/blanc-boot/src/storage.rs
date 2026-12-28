//! Write guard and Android partition mounts, before anything else touches them.

use crate::{dm, lp, log, os};
use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const BLKROSET: libc::c_ulong = 0x125d;
const BLKROGET: libc::c_ulong = 0x125e;
/// Extra partition names that may be written, one per line. Absent by default.
const ALLOW: &str = "/usr/share/blanc/write-allow";
const RUN: &str = "/run/blanc";

/// The running slot's suffix, "_a" or "_b". This bootloader passes it in bootconfig.
pub fn slot_suffix(bootconfig: &str, cmdline: &str) -> io::Result<String> {
    let value = bootconfig
        .lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == "androidboot.slot_suffix")
        .map(|(_, v)| v.trim().trim_matches('"'))
        .or_else(|| cmdline.split_whitespace().find_map(|w| w.strip_prefix("androidboot.slot_suffix=")));
    match value {
        Some(s @ ("_a" | "_b")) => Ok(s.into()),
        other => Err(lp::bad(format!("running slot unknown: {other:?}"))),
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Disk {
    name: String,
    partname: String,
    dev: String,
    parent: Option<String>,
}

/// Names of the nodes to write-protect. A whole disk stays writable only if a partition on it does.
fn to_protect(disks: &[Disk], writable: impl Fn(&Disk) -> bool) -> Vec<String> {
    let open: Vec<&Disk> = disks.iter().filter(|d| d.parent.is_some() && writable(d)).collect();
    disks
        .iter()
        .filter(|d| !open.iter().any(|o| o.name == d.name || o.parent.as_ref() == Some(&d.name)))
        .map(|d| d.name.clone())
        .collect()
}

fn disks() -> io::Result<Vec<Disk>> {
    let mut out = Vec::new();
    for e in fs::read_dir("/sys/class/block")? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("sd") || name.starts_with("mmcblk")) {
            continue;
        }
        let uevent = fs::read_to_string(e.path().join("uevent"))?;
        let partname = uevent.lines().find_map(|l| l.strip_prefix("PARTNAME=")).unwrap_or("").to_string();
        let parent = e.path().join("partition").exists().then(|| fs::canonicalize(e.path())).transpose()?;
        let parent = parent.and_then(|p| Some(p.parent()?.file_name()?.to_string_lossy().into_owned()));
        out.push(Disk { name, partname, dev: fs::read_to_string(e.path().join("dev"))?.trim().into(), parent });
    }
    Ok(out)
}

fn protect(name: &str) -> io::Result<()> {
    let f = File::open(format!("/dev/{name}"))?;
    let (ro, mut now): (libc::c_int, libc::c_int) = (1, 0);
    os(unsafe { libc::ioctl(f.as_raw_fd(), BLKROSET as _, &ro) })?;
    os(unsafe { libc::ioctl(f.as_raw_fd(), BLKROGET as _, &mut now) })?;
    if now == 0 { Err(lp::bad("still writable")) } else { Ok(()) }
}

fn dev_of(path: &str) -> io::Result<String> {
    let d = fs::metadata(path)?.dev();
    Ok(format!("{}:{}", libc::major(d), libc::minor(d)))
}

/// Is this mounted from the partition `userdata` itself, and not from memory?
pub fn on_flash(path: &str) -> io::Result<bool> {
    let dev = dev_of(path)?;
    Ok(disks()?.iter().any(|d| d.partname == "userdata" && d.dev == dev))
}

fn guard(disks: &[Disk]) -> io::Result<()> {
    let userdata = dev_of("/userdata")?;
    let allow = fs::read_to_string(ALLOW).unwrap_or_default();
    let allow: Vec<&str> = allow.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    // userdata counts only while it is really mounted from flash; in a RAM boot nothing is writable.
    let writable = |d: &Disk| (d.partname == "userdata" && d.dev == userdata) || allow.contains(&d.partname.as_str());
    let list = to_protect(disks, writable);
    let failed: Vec<String> =
        list.iter().filter_map(|n| protect(n).err().map(|e| format!("{n}: {e}"))).collect();
    let open: Vec<&str> = disks.iter().filter(|d| writable(d)).map(|d| d.partname.as_str()).collect();
    log(&format!("{} of {} block devices write-protected; still writable: {open:?}", list.len() - failed.len(), disks.len()));
    if failed.is_empty() { Ok(()) } else { Err(lp::bad(format!("write guard incomplete: {}", failed.join(", ")))) }
}

pub fn mounted(path: &str) -> bool {
    fs::read_to_string("/proc/self/mountinfo")
        .is_ok_and(|m| m.lines().any(|l| l.split(' ').nth(4) == Some(path)))
}

pub fn mount(src: &str, at: &str, kind: &str, flags: libc::c_ulong, opts: &str) -> io::Result<()> {
    let c = |s: &str| CString::new(s).map_err(io::Error::other);
    let (s, a, k, o) = (c(src)?, c(at)?, c(kind)?, c(opts)?);
    os(unsafe { libc::mount(s.as_ptr(), a.as_ptr(), k.as_ptr(), flags, o.as_ptr().cast()) })
        .map_err(|e| io::Error::other(format!("mount {src} on {at}: {e}")))
}

/// Shows the partition's content, but sends every write to memory.
fn throwaway(label: &str, disks: &[Disk], at: &str) -> io::Result<()> {
    if mounted(at) {
        return Ok(());
    }
    fs::create_dir_all(at)?;
    let base = format!("{RUN}/{label}");
    for d in ["lower", "upper", "work"] {
        fs::create_dir_all(format!("{base}/{d}"))?;
    }
    let disk = disks.iter().find(|d| d.partname == label).ok_or_else(|| lp::bad(format!("no partition {label}")))?;
    let lower = format!("{base}/lower");
    // noload: a dirty journal must not be replayed, that would be a write.
    let ro = libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV;
    if !mounted(&lower) {
        mount(&format!("/dev/{}", disk.name), &lower, "ext4", ro, "noload")?;
    }
    let owner = fs::metadata(&lower)?;
    std::os::unix::fs::chown(format!("{base}/upper"), Some(owner.uid()), Some(owner.gid()))?;
    fs::set_permissions(format!("{base}/upper"), owner.permissions())?;
    let opts = format!("lowerdir={lower},upperdir={base}/upper,workdir={base}/work");
    mount("overlay", at, "overlay", libc::MS_NOSUID | libc::MS_NODEV, &opts)
}

fn scratch(at: &str, size: &str) -> io::Result<()> {
    if mounted(at) {
        return Ok(());
    }
    fs::create_dir_all(at)?;
    mount("blanc", at, "tmpfs", libc::MS_NOSUID | libc::MS_NODEV, &format!("size={size},mode=0771"))
}

pub fn running_slot() -> io::Result<String> {
    slot_suffix(
        &fs::read_to_string("/proc/bootconfig").unwrap_or_default(),
        &fs::read_to_string("/proc/cmdline").unwrap_or_default(),
    )
}

pub fn run() -> io::Result<()> {
    // First, so that running this by mistake on a computer stops here.
    let suffix = running_slot()?;
    fs::create_dir_all(RUN)?;
    let disks = disks()?;
    guard(&disks)?;

    let sup = disks.iter().find(|d| d.partname == "super").ok_or_else(|| lp::bad("no super partition"))?;
    let parts = lp::read(&mut File::open(format!("/dev/{}", sup.name))?, u32::from(suffix == "_b"))?;
    let misc = disks.iter().find(|d| d.partname == "misc").ok_or_else(|| lp::bad("no misc partition"))?;
    let merged = lp::merge_finished(&mut File::open(format!("/dev/{}", misc.name))?)?;
    for name in ["vendor", "odm", "vendor_dlkm", "system_dlkm"] {
        let at = format!("/android/{name}");
        if mounted(&at) {
            log(&format!("{at} was already mounted by the initramfs; check that it is slot {suffix}"));
            continue;
        }
        let full = format!("{name}{suffix}");
        let node = dm::map(&format!("blanc-{full}"), &sup.dev, &lp::find(&parts, &full, merged)?.extents)?;
        mount(&node, &at, "erofs", libc::MS_RDONLY, "")?;
        log(&format!("{full} mounted read-only on {at}"));
    }

    // The stock fstab mounts these read-write. mount-android-partitions skips what is mounted already.
    scratch("/android/metadata", "16m")?;
    if !mounted("/android/mnt") {
        mount("android_mnt", "/android/mnt", "tmpfs", 0, "mode=0755")?;
        mount("/android/mnt", "/mnt", "", libc::MS_BIND | libc::MS_REC, "")?;
    }
    scratch("/android/mnt/product/logks", "16m")?;
    for (label, at) in [("persist", "/android/mnt/vendor/persist"), ("prodpersist", "/android/mnt/product/persist")] {
        if let Err(e) = throwaway(label, &disks, at) {
            log(&format!("{label}: {e}; using an empty directory instead"));
            scratch(at, "32m")?;
        }
    }
    if !Path::new("/android/vendor/etc/fstab.qcom").exists() {
        return Err(lp::bad("/android/vendor does not look like this phone's vendor partition"));
    }
    // Without these only NFC and the mobile network are missing, so this is not fatal.
    let flash = |n: &str| disks.iter().find(|d| d.partname == n).map(|d| format!("/dev/{}", d.name));
    if let Err(e) = crate::ramcopy::run(flash) {
        log(&format!("RAM copies: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(name: &str, partname: &str, parent: Option<&str>) -> Disk {
        Disk { name: name.into(), partname: partname.into(), dev: String::new(), parent: parent.map(Into::into) }
    }

    #[test]
    fn slot_from_bootconfig_then_cmdline() {
        let b = "androidboot.x = \"1\"\nandroidboot.slot_suffix = \"_b\"\n";
        assert_eq!(slot_suffix(b, "androidboot.slot_suffix=_a").unwrap(), "_b");
        assert_eq!(slot_suffix("", "quiet androidboot.slot_suffix=_a").unwrap(), "_a");
        assert!(slot_suffix("", "quiet").is_err());
        assert!(slot_suffix("androidboot.slot_suffix = \"\"", "").is_err());
    }

    #[test]
    fn only_userdata_and_its_disk_stay_writable() {
        let all = [
            d("sda", "", None),
            d("sda1", "hw", Some("sda")),
            d("sde", "", None),
            d("sde2", "persist", Some("sde")),
            d("sde37", "userdata", Some("sde")),
        ];
        assert_eq!(to_protect(&all, |d| d.partname == "userdata"), ["sda", "sda1", "sde2"]);
        assert_eq!(to_protect(&all, |_| false).len(), 5);
        // A disk without a partition name must never count as writable by itself.
        assert_eq!(to_protect(&all, |d| d.partname.is_empty()).len(), 5);
    }
}
