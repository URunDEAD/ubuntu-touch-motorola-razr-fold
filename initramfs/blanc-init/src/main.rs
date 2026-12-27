//! Diagnostic init (PID 1) for the Motorola Razr Fold, run from an initramfs embedded in the kernel.
//!
//! It mounts pseudo filesystems, marks every disk read-only, loads the modules that the stock
//! recovery loads, and offers a root shell over USB (network and serial).
//! With `blanc.ram=`, `blanc.trial=` or `blanc.disk=` and `storage|container|ui` on the command line it
//! then starts Ubuntu Touch, see boot.rs. Only `blanc.disk=` mounts storage. A phone that was off when the
//! charger was plugged in only charges, see charge.rs.
//! Unless /tmp/keep exists, it restarts into the bootloader after ten minutes, so a hung test frees itself.

mod boot;
mod charge;
mod modules;
mod reset;
mod slot;

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

const MODULES: &str = "/lib/modules";
const GADGET: &str = "/sys/kernel/config/usb_gadget/g1";
const SSUSB_MODE: &str = "/sys/bus/platform/devices/a600000.ssusb/mode";
const LIMIT: Duration = Duration::from_secs(600);
const BLKROSET: libc::c_ulong = 0x125d;

fn log(msg: &str) {
    if let Ok(mut k) = File::options().write(true).open("/dev/kmsg") {
        // One write per record: the kernel ends a record at every write.
        let _ = k.write_all(format!("<5>blanc-init: {msg}\n").as_bytes());
    }
}

fn check(what: &str, r: io::Result<()>) {
    if let Err(e) = r {
        log(&format!("{what}: {e}"));
    }
}

fn os(ret: libc::c_long) -> io::Result<()> {
    if ret < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn cstr(s: &str) -> CString {
    CString::new(s).expect("no NUL in constant strings")
}

fn mount(kind: &str, at: &str, opts: &str) -> io::Result<()> {
    fs::create_dir_all(at)?;
    let (k, a, o) = (cstr(kind), cstr(at), cstr(opts));
    os(unsafe { libc::mount(k.as_ptr(), a.as_ptr(), k.as_ptr(), 0, o.as_ptr().cast()) } as libc::c_long)
}

fn set_read_only(name: &str, on: bool) -> io::Result<()> {
    let ro = libc::c_int::from(on);
    let f = File::open(format!("/dev/{name}"))?;
    os(unsafe { libc::ioctl(f.as_raw_fd(), BLKROSET as _, &ro) } as libc::c_long)
}

/// Refuse writes at the block layer, for whole disks and partitions alike.
fn lock_disks() -> usize {
    let mut locked = 0;
    for entry in fs::read_dir("/sys/class/block").into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("sd") {
            continue;
        }
        match set_read_only(&name, true) {
            Ok(()) => locked += 1,
            Err(e) => log(&format!("could not write-protect {name}: {e}")),
        }
    }
    locked
}

fn load_modules() {
    let read = |n: &str| fs::read_to_string(format!("{MODULES}/{n}")).unwrap_or_default();
    let order = modules::load_order(&read("modules.load.recovery"), &read("modules.dep"), &read("modules.blocklist"));
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let (mut ok, total) = (0, order.len());
    for m in &order {
        let options = cstr(&modules::options(m, &cmdline));
        let r = File::open(format!("{MODULES}/{m}"))
            .and_then(|f| os(unsafe { libc::syscall(libc::SYS_finit_module, f.as_raw_fd(), options.as_ptr(), 0) }));
        match r {
            Ok(()) => ok += 1,
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => ok += 1,
            Err(e) => log(&format!("module {m}: {e}")),
        }
    }
    log(&format!("{ok} of {total} modules loaded"));
}

/// The stock kernel command line starts every core at its lowest speed and leaves the rest to Android.
fn cpu_speed() {
    for e in fs::read_dir("/sys/devices/system/cpu/cpufreq").into_iter().flatten().flatten() {
        check("cpu governor", fs::write(e.path().join("scaling_governor"), "schedutil"));
    }
}

fn wait_for(path: &str, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while !Path::new(path).exists() {
        if Instant::now() > end {
            log(&format!("timed out waiting for {path}"));
            return false;
        }
        sleep(Duration::from_millis(100));
    }
    true
}

fn usb_gadget() -> io::Result<()> {
    wait_for(SSUSB_MODE, 20);
    check("ssusb mode", fs::write(SSUSB_MODE, "peripheral"));
    let w = |p: &str, v: &str| fs::write(format!("{GADGET}/{p}"), v);
    for d in ["strings/0x409", "configs/c.1/strings/0x409", "functions/ncm.usb0", "functions/acm.usb0"] {
        fs::create_dir_all(format!("{GADGET}/{d}")).or_else(|e| {
            log(&format!("gadget {d}: {e}"));
            if d.starts_with("functions/acm") { Ok(()) } else { Err(e) }
        })?;
    }
    w("idVendor", "0x1d6b")?;
    w("idProduct", "0x0104")?;
    w("strings/0x409/manufacturer", "blanc")?;
    w("strings/0x409/product", "blanc diagnostic shell")?;
    w("strings/0x409/serialnumber", "blanc-ram")?;
    check("dev_addr", w("functions/ncm.usb0/dev_addr", "02:00:00:00:42:01"));
    check("host_addr", w("functions/ncm.usb0/host_addr", "02:00:00:00:42:02"));
    for f in ["ncm.usb0", "acm.usb0"] {
        let from = format!("{GADGET}/functions/{f}");
        if Path::new(&from).exists() {
            std::os::unix::fs::symlink(from, format!("{GADGET}/configs/c.1/{f}"))?;
        }
    }
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(udc) = fs::read_dir("/sys/class/udc")?.flatten().next() {
            return w("UDC", &udc.file_name().to_string_lossy());
        }
        if Instant::now() > end {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no USB device controller"));
        }
        sleep(Duration::from_millis(200));
    }
}

fn busybox(args: &[&str]) {
    let r = Command::new("/bin/busybox").args(args).env("PATH", "/bin").status();
    check(&args.join(" "), r.and_then(|s| if s.success() { Ok(()) } else { Err(io::Error::other(s.to_string())) }));
}

fn reboot(target: &str) -> ! {
    let t = cstr(target);
    unsafe {
        libc::syscall(
            libc::SYS_reboot,
            libc::LINUX_REBOOT_MAGIC1,
            libc::LINUX_REBOOT_MAGIC2,
            libc::LINUX_REBOOT_CMD_RESTART2,
            t.as_ptr(),
        );
    }
    loop {
        sleep(Duration::from_secs(1));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if unsafe { libc::getpid() } != 1 {
        match args.get(1).map(String::as_str) {
            Some("reboot") => reboot(args.get(2).map_or("", String::as_str)),
            _ => {
                eprintln!("usage: blanc-init reboot [bootloader]");
                std::process::exit(2);
            }
        }
    }
    // Its own thread, so that a module that hangs while loading cannot block it.
    std::thread::spawn(|| {
        sleep(LIMIT);
        while Path::new("/tmp/keep").exists() {
            sleep(Duration::from_secs(5));
        }
        log("time limit reached, restarting into the bootloader");
        reboot("bootloader");
    });
    check("dev", mount("devtmpfs", "/dev", "mode=0755"));
    check("proc", mount("proc", "/proc", ""));
    check("sys", mount("sysfs", "/sys", ""));
    check("tmp", mount("tmpfs", "/tmp", "mode=1777"));
    check("devpts", mount("devpts", "/dev/pts", ""));
    log("started");
    busybox(&["--install", "-s", "/bin"]);
    load_modules();
    cpu_speed();
    check("configfs", mount("configfs", "/sys/kernel/config", ""));
    log(&format!("{} disks and partitions write-protected", lock_disks()));
    check("usb gadget", usb_gadget());
    busybox(&["ip", "addr", "add", "172.16.42.1/24", "dev", "usb0"]);
    busybox(&["ip", "link", "set", "usb0", "up"]);
    busybox(&["telnetd", "-l", "/bin/sh", "-b", "172.16.42.1"]);
    log("shell ready on 172.16.42.1:23");
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    if let Some((mode, stage)) = boot::requested(&cmdline) {
        let bootconfig = fs::read_to_string("/proc/bootconfig").unwrap_or_default();
        if mode == boot::Mode::Installed && charge::requested(&bootconfig, &cmdline) {
            charge::run(cmdline.split_whitespace().any(|w| w == "blanc.failsafe"));
        }
        boot::start(mode, stage);
    }
    loop {
        // Reap orphans; as PID 1 we inherit them.
        while unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
        lock_disks_if_new();
        sleep(Duration::from_secs(1));
    }
}

/// Disks can appear late, once the storage driver finishes probing.
fn lock_disks_if_new() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    let now = fs::read_dir("/sys/class/block").map_or(0, |d| d.count());
    if SEEN.swap(now, Ordering::Relaxed) != now {
        log(&format!("{} disks and partitions write-protected", lock_disks()));
    }
}
