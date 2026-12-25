//! File transfer (MTP) next to the USB network.
//!
//! The kernel has no MTP function, which Ubuntu Touch's `mtp-server` needs. So this runs uMTP-Responder,
//! which talks USB from user space, and adds it to the running gadget. The folders are only offered
//! while the screen is unlocked. If the responder ends, the gadget goes back to network and log console.

use crate::{log, os, usb};
use std::ffi::CString;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::os::unix::{fs::symlink, process::CommandExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

const PHABLET: u32 = 32011;
/// As in `/etc/umtprd/umtprd.conf`.
const DEV: &str = "/dev/ffs-mtp";
const STORAGE: &str = "Razr Fold";
const GREETER: &str = "com.lomiri.LomiriGreeter";
const GREETER_PATH: &str = "/com/lomiri/LomiriGreeter";

fn as_phablet(program: &str) -> Command {
    let mut c = Command::new(program);
    c.uid(PHABLET).gid(PHABLET).current_dir("/").env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path=/run/user/{PHABLET}/bus"));
    c
}

fn mount() -> io::Result<()> {
    fs::create_dir_all(DEV)?;
    if Path::new(DEV).join("ep0").exists() {
        return Ok(());
    }
    let c = |s: &str| CString::new(s).expect("no zero byte");
    // no_disconnect: a responder that ends must not take the USB network with it.
    let options = c(&format!("uid={PHABLET},gid={PHABLET},no_disconnect=1"));
    // SAFETY: all strings outlive the call.
    os(unsafe { libc::mount(c("mtp").as_ptr(), c(DEV).as_ptr(), c("functionfs").as_ptr(), 0, options.as_ptr().cast()) })
}

/// Adds the function to the gadget or removes it. The computer sees the phone reconnect.
fn attach(on: bool) -> io::Result<()> {
    let link = format!("{}/configs/c.1/ffs.mtp", usb::GADGET);
    if Path::new(&link).exists() == on {
        return Ok(());
    }
    let port = format!("{}/UDC", usb::GADGET);
    let _ = fs::write(&port, "\n");
    let changed = if on { symlink(format!("{}/functions/ffs.mtp", usb::GADGET), &link) } else { fs::remove_file(&link) };
    let bound = fs::write(&port, usb::UDC);
    if on && bound.is_err() {
        fs::remove_file(&link)?;
        fs::write(&port, usb::UDC)?;
    }
    changed.and(bound)
}

/// What a line of `gdbus monitor` says about the lock screen: locked, unlocked, "ask", or nothing.
#[derive(Debug, PartialEq)]
enum Said {
    Locked(bool),
    Ask,
    Nothing,
}

fn said(line: &str) -> Said {
    if line.contains("'IsActive': <true>") || line.contains("does not have an owner") {
        Said::Locked(true)
    } else if line.contains("'IsActive': <false>") {
        Said::Locked(false)
    } else if line.contains("is owned by") {
        Said::Ask
    } else {
        Said::Nothing
    }
}

/// Anything but a clear "no" counts as locked.
fn locked_now() -> bool {
    let out = as_phablet("/usr/bin/busctl").args(["--user", "get-property", GREETER, GREETER_PATH, GREETER, "IsActive"]).output();
    !out.is_ok_and(|o| o.stdout.trim_ascii() == b"b false")
}

fn offer(on: bool) {
    let command = format!("-cmd:{}:{STORAGE}", if on { "mount" } else { "unmount" });
    let r = as_phablet("/usr/bin/umtprd").arg(command).stdout(Stdio::null()).status();
    log(&format!("MTP: folders {}: {r:?}", if on { "offered" } else { "withdrawn" }));
}

fn follow_lock_screen() {
    let mut offered = false;
    let mut set = |on: bool| {
        if on != offered {
            offer(on);
            offered = on;
        }
    };
    loop {
        let monitor = as_phablet("/usr/bin/gdbus")
            .args(["monitor", "--session", "--dest", GREETER, "--object-path", GREETER_PATH])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut monitor) = monitor {
            for line in BufReader::new(monitor.stdout.take().expect("piped")).lines().map_while(Result::ok) {
                match said(&line) {
                    Said::Locked(locked) => set(!locked),
                    Said::Ask => set(!locked_now()),
                    Said::Nothing => {}
                }
            }
            let _ = monitor.wait();
        }
        // The user's session is not there yet, or it ended.
        set(false);
        thread::sleep(Duration::from_secs(5));
    }
}

fn serve(responder: &mut Child) -> io::Result<()> {
    if !usb::wait_for(&format!("{DEV}/ep1"), 10) {
        return Err(io::Error::other("the responder did not describe its USB function"));
    }
    attach(true)?;
    log("MTP: added to the USB port");
    thread::spawn(follow_lock_screen);
    Err(io::Error::other(format!("the responder ended: {}", responder.wait()?)))
}

pub fn run() -> io::Result<()> {
    fs::create_dir_all(format!("{}/functions/ffs.mtp", usb::GADGET))?;
    mount()?;
    let mut responder = as_phablet("/usr/bin/umtprd").stdout(Stdio::null()).spawn()?;
    let r = serve(&mut responder);
    let _ = responder.kill();
    let _ = responder.wait();
    attach(false)?;
    r
}

/// For the end of the service, however it ended.
pub fn stop() -> io::Result<()> {
    attach(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_screen_messages() {
        let change = |v| format!("{GREETER_PATH}: org.freedesktop.DBus.Properties.PropertiesChanged ('{GREETER}', {{'IsActive': <{v}>}}, @as [])");
        assert_eq!(said(&change("true")), Said::Locked(true));
        assert_eq!(said(&change("false")), Said::Locked(false));
        assert_eq!(said("The name com.lomiri.LomiriGreeter does not have an owner"), Said::Locked(true));
        assert_eq!(said("The name com.lomiri.LomiriGreeter is owned by :1.5"), Said::Ask);
        assert_eq!(said("Monitoring signals on object"), Said::Nothing);
    }
}
