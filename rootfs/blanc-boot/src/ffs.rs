//! USB functions that a program in user space provides, added to the running gadget.

use crate::{log, os, usb};
use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::{fd::AsRawFd, unix::fs::symlink};
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

/// Creates the function `name` and mounts its files at `at` for the program that runs as `user`.
pub fn mount(name: &str, at: &str, user: u32) -> io::Result<()> {
    fs::create_dir_all(format!("{}/functions/ffs.{name}", usb::GADGET))?;
    fs::create_dir_all(at)?;
    if Path::new(at).join("ep0").exists() {
        return Ok(());
    }
    let c = |s: &str| CString::new(s).expect("no zero byte");
    // no_disconnect: a program that ends must not take the USB network with it.
    let options = c(&format!("uid={user},gid={user},no_disconnect=1"));
    // SAFETY: all strings outlive the call.
    os(unsafe { libc::mount(c(name).as_ptr(), c(at).as_ptr(), c("functionfs").as_ptr(), 0, options.as_ptr().cast()) })
}

/// Adds the function to the gadget or removes it. The computer sees the phone reconnect.
pub fn attach(name: &str, on: bool) -> io::Result<()> {
    // Two services may want to change the gadget at once. The lock ends with the file.
    fs::create_dir_all("/run/blanc")?;
    let lock = File::create("/run/blanc/gadget.lock")?;
    // SAFETY: a valid descriptor.
    os(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) })?;

    let link = format!("{}/configs/c.1/ffs.{name}", usb::GADGET);
    if Path::new(&link).exists() == on {
        return Ok(());
    }
    let port = format!("{}/UDC", usb::GADGET);
    let _ = fs::write(&port, "\n");
    let changed = if on { symlink(format!("{}/functions/ffs.{name}", usb::GADGET), &link) } else { fs::remove_file(&link) };
    let bound = bind(&port);
    if bound.is_ok() {
        return changed;
    }
    // The kernel refuses the whole gadget when one function is not ready. The USB network is the way in
    // for repairs, so it comes back without the functions that depend on a program.
    for entry in fs::read_dir(format!("{}/configs/c.1", usb::GADGET))?.flatten() {
        if entry.file_name().to_string_lossy().starts_with("ffs.") {
            let _ = fs::remove_file(entry.path());
        }
    }
    bind(&port)?;
    log(&format!("USB: started again without {name}"));
    bound
}

fn bind(port: &str) -> io::Result<()> {
    let mut r = Ok(());
    for _ in 0..5 {
        r = fs::write(port, usb::UDC);
        if r.is_ok() {
            break;
        }
        sleep(Duration::from_millis(200));
    }
    r
}
