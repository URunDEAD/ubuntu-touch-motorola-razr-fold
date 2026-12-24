//! Starts Ubuntu Touch entirely from memory. Nothing on flash is mounted here or written.
//!
//! The computer sends a compressed root image to TCP port 9100, checks it, then creates /tmp/go.
//! This does what Halium's initramfs does with writable paths, with /userdata as a tmpfs.

use crate::{busybox, check, log, os, reboot};
use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::fs::{lchown, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

pub const IMAGE: &str = "/img/ubuntu.img";
const ROOT: &str = "/root";
/// Reboot after this long unless /run/blanc-keep exists, so a hung boot frees itself.
const FAILSAFE_SECS: u32 = 1200;

#[derive(Debug, PartialEq)]
pub struct Entry {
    target: String,
    /// Path below /userdata; None for a tmpfs.
    source: Option<String>,
    copy: bool,
    options: String,
}

/// Parses /etc/system-image/writable-paths: `<target> <source> <kind> <copy> <options>`.
pub fn parse_writable(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let [target, source, kind, copy, options] = f[..] else { return None };
            if !target.starts_with('/') {
                return None;
            }
            let source = match kind {
                "temporary" => None,
                "persistent" | "synced" if source == "auto" => Some(format!("system-data{target}")),
                "persistent" | "synced" => Some(source.to_string()),
                _ => return None,
            };
            Some(Entry {
                target: target.into(),
                source,
                copy: copy == "transition" || kind == "synced",
                options: options.into(),
            })
        })
        .collect()
}

/// The fstab line that systemd mounts, or None when we must bind it ourselves (everything in /etc).
pub fn fstab_line(e: &Entry) -> Option<String> {
    match &e.source {
        None => Some(format!("tmpfs {} tmpfs {} 0 0\n", e.target, e.options)),
        Some(_) if e.target.starts_with("/etc/") => None,
        Some(s) => {
            let extra = if e.options == "none" { String::new() } else { format!(",{}", e.options) };
            Some(format!("/userdata/{s} {} none bind{extra} 0 0\n", e.target))
        }
    }
}

fn mount(src: &str, at: &str, kind: &str, flags: libc::c_ulong, opts: &str) -> io::Result<()> {
    let c = |s: &str| CString::new(s).map_err(io::Error::other);
    let (s, a, k, o) = (c(src)?, c(at)?, c(kind)?, c(opts)?);
    os(unsafe { libc::mount(s.as_ptr(), a.as_ptr(), k.as_ptr(), flags, o.as_ptr().cast()) } as libc::c_long)
        .map_err(|e| io::Error::other(format!("mount {src} on {at}: {e}")))
}

fn run(args: &[&str]) -> io::Result<()> {
    let s = Command::new("/bin/busybox").args(args).status()?;
    if s.success() { Ok(()) } else { Err(io::Error::other(format!("{args:?}: {s}"))) }
}

fn prepare(e: &Entry) -> io::Result<()> {
    let Some(source) = &e.source else { return Ok(()) };
    let (dst, src) = (PathBuf::from(format!("{ROOT}{}", e.target)), PathBuf::from(format!("{ROOT}/userdata/{source}")));
    if !src.exists() {
        fs::create_dir_all(src.parent().unwrap_or(Path::new("/")))?;
        let meta = fs::metadata(&dst)?;
        if e.copy {
            run(&["cp", "-a", &dst.to_string_lossy(), &src.to_string_lossy()])?;
        } else {
            if meta.is_dir() { fs::create_dir(&src)? } else { drop(File::create(&src)?) }
            lchown(&src, Some(meta.uid()), Some(meta.gid()))?;
            fs::set_permissions(&src, fs::Permissions::from_mode(meta.mode() & 0o7777))?;
        }
    }
    if e.target.starts_with("/etc/") {
        mount(&src.to_string_lossy(), &dst.to_string_lossy(), "", libc::MS_BIND, "")?;
    }
    Ok(())
}

/// A child that outlives this program and reboots the phone if nobody confirms the boot.
fn failsafe() -> io::Result<()> {
    let run_dir = File::open(format!("{ROOT}/run"))?.into_raw_fd();
    let keep = c"blanc-keep";
    // Only async-signal-safe calls in the child: this process has other threads.
    unsafe {
        match libc::fork() {
            -1 => return Err(io::Error::last_os_error()),
            0 => {
                libc::setsid();
                let mut left = FAILSAFE_SECS;
                while left > 0 {
                    left = libc::sleep(left);
                }
                while libc::faccessat(run_dir, keep.as_ptr(), libc::F_OK, 0) == 0 {
                    libc::sleep(5);
                }
                libc::syscall(
                    libc::SYS_reboot,
                    libc::LINUX_REBOOT_MAGIC1,
                    libc::LINUX_REBOOT_MAGIC2,
                    libc::LINUX_REBOOT_CMD_RESTART,
                    0,
                );
                libc::_exit(1);
            }
            _ => libc::close(run_dir),
        };
    }
    Ok(())
}

fn switch(stage: &str) -> io::Result<()> {
    fs::create_dir_all(ROOT)?;
    run(&["mount", "-t", "ext4", "-o", "loop,rw", IMAGE, ROOT])?;
    mount("userdata", &format!("{ROOT}/userdata"), "tmpfs", 0, "mode=0755,size=4g")?;
    mount("run", &format!("{ROOT}/run"), "tmpfs", libc::MS_NOSUID | libc::MS_NODEV, "mode=0755")?;
    if matches!(stage, "container" | "ui") {
        File::create(format!("{ROOT}/userdata/.blanc-container"))?;
    }
    if stage == "ui" {
        File::create(format!("{ROOT}/userdata/.blanc-ui"))?;
    }
    let mut fstab = String::from("/dev/root / rootfs defaults 0 0\n");
    for e in parse_writable(&fs::read_to_string(format!("{ROOT}/etc/system-image/writable-paths"))?) {
        if !Path::new(&format!("{ROOT}{}", e.target)).exists() {
            continue;
        }
        match prepare(&e) {
            Ok(()) => fstab.extend(fstab_line(&e)),
            Err(err) => log(&format!("writable path {}: {err}", e.target)),
        }
    }
    fs::write(format!("{ROOT}/run/image.fstab"), fstab)?;
    mount(&format!("{ROOT}/run/image.fstab"), &format!("{ROOT}/etc/fstab"), "", libc::MS_BIND, "")?;
    if Path::new("/first_stage_ramdisk").exists() {
        run(&["cp", "-a", "/first_stage_ramdisk", &format!("{ROOT}/run/first_stage_ramdisk")])?;
    }
    failsafe()?;
    // Hand the USB port over; blanc-boot sets up its own gadget.
    check("release USB", fs::write(format!("{}/UDC", crate::GADGET), "\n"));
    busybox(&["killall", "telnetd", "nc"]);
    for d in ["dev", "proc", "sys"] {
        mount(&format!("/{d}"), &format!("{ROOT}/{d}"), "", libc::MS_MOVE, "")?;
    }
    let console = File::options().read(true).write(true).open(format!("{ROOT}/dev/null"))?;
    for fd in 0..3 {
        unsafe { libc::dup2(console.as_raw_fd(), fd) };
    }
    Err(Command::new("/bin/busybox").args(["switch_root", ROOT, "/sbin/init"]).exec())
}

/// Waits for the image and the go-ahead, then becomes Ubuntu Touch. Returns only never.
pub fn run_from_memory(stage: &str) -> ! {
    check("image tmpfs", crate::mount("tmpfs", "/img", "size=7g"));
    let receiver = format!("/bin/busybox nc -l -p 9100 | /bin/busybox gunzip -c > {IMAGE} && /bin/busybox touch /tmp/received");
    check("receiver", Command::new("/bin/busybox").args(["sh", "-c", &receiver]).spawn().map(drop));
    log(&format!("waiting for a root image, stage {stage}"));
    while !Path::new("/tmp/go").exists() {
        while unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
        crate::lock_disks_if_new();
        sleep(Duration::from_millis(500));
    }
    log("starting Ubuntu Touch from memory");
    let e = switch(stage).expect_err("switch only returns on failure");
    log(&format!("could not start: {e}; rebooting in 60 s"));
    sleep(Duration::from_secs(60));
    reboot("")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# comment line here x y\n/home user-data persistent transition none\n/tmp none temporary none defaults\n/etc/ssh auto persistent transition none\n/var/lib/systemd auto synced none none\nbroken line\n";

    #[test]
    fn writable_paths() {
        let e = parse_writable(SAMPLE);
        assert_eq!(e.len(), 4);
        assert_eq!(e[0], Entry { target: "/home".into(), source: Some("user-data".into()), copy: true, options: "none".into() });
        assert_eq!(e[1].source, None);
        assert!(e[3].copy, "synced paths are copied");
    }

    #[test]
    fn fstab_matches_halium() {
        let l: Vec<_> = parse_writable(SAMPLE).iter().map(fstab_line).collect();
        assert_eq!(l[0].as_deref(), Some("/userdata/user-data /home none bind 0 0\n"));
        assert_eq!(l[1].as_deref(), Some("tmpfs /tmp tmpfs defaults 0 0\n"));
        assert_eq!(l[2], None, "paths in /etc are bound before systemd starts");
        assert_eq!(l[3].as_deref(), Some("/userdata/system-data/var/lib/systemd /var/lib/systemd none bind 0 0\n"));
    }
}
