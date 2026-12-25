//! File transfer (MTP) next to the USB network.
//!
//! The kernel has no MTP function, which Ubuntu Touch's `mtp-server` needs. So this runs uMTP-Responder,
//! which talks USB from user space, and adds it to the running gadget. The folders are only offered
//! while the screen is unlocked. If the responder ends, the gadget goes back to network and log console.

use crate::{PHABLET, ffs, log, usb};
use std::io::{self, BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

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
    ffs::attach("mtp", true)?;
    log("MTP: added to the USB port");
    thread::spawn(follow_lock_screen);
    Err(io::Error::other(format!("the responder ended: {}", responder.wait()?)))
}

pub fn run() -> io::Result<()> {
    ffs::mount("mtp", DEV, PHABLET)?;
    let mut responder = as_phablet("/usr/bin/umtprd").stdout(Stdio::null()).spawn()?;
    let r = serve(&mut responder);
    let _ = responder.kill();
    let _ = responder.wait();
    ffs::attach("mtp", false)?;
    r
}

/// For the end of the service, however it ended.
pub fn stop() -> io::Result<()> {
    ffs::attach("mtp", false)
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
