//! USB functions that a program in user space provides, added to the running gadget.

use crate::{log, os, usb};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::{fd::AsRawFd, unix::fs::symlink};
use std::path::{Path, PathBuf};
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

/// Two services may want to change the gadget at once. The lock ends with the file.
fn lock() -> io::Result<File> {
    fs::create_dir_all("/run/blanc")?;
    let lock = File::create("/run/blanc/gadget.lock")?;
    // SAFETY: a valid descriptor.
    os(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) })?;
    Ok(lock)
}

fn port() -> String {
    format!("{}/UDC", usb::GADGET)
}

/// The functions of this kind that are part of the gadget.
fn linked() -> io::Result<Vec<PathBuf>> {
    let all = fs::read_dir(format!("{}/configs/c.1", usb::GADGET))?;
    Ok(all.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("ffs.")).map(|e| e.path()).collect())
}

/// Turns the port on. The kernel refuses the whole gadget when one function is not ready, so after a
/// while this goes on without the functions that depend on a program: the network is the way in for repairs.
fn bind() -> io::Result<()> {
    // A program notices that the port went off, closes its files and opens them again. If the port is on
    // by then, the kernel turns all of it off. So give the programs time to finish that.
    sleep(Duration::from_millis(400));
    for _ in 0..30 {
        let ready = linked()?.iter().all(|f| fs::read_to_string(f.join("ready")).is_ok_and(|r| r.trim() == "1"));
        if ready && fs::write(port(), usb::UDC).is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    for f in linked()? {
        log(&format!("USB: going on without {}", f.display()));
        fs::remove_file(f)?;
    }
    fs::write(port(), usb::UDC)
}

/// Exists while the function is meant to be part of the gadget.
fn wanted(name: &str) -> String {
    format!("/run/blanc/wanted/{name}")
}

/// Adds the function to the gadget or removes it. The computer sees the phone reconnect.
pub fn attach(name: &str, on: bool) -> io::Result<()> {
    let _lock = lock()?;
    fs::create_dir_all("/run/blanc/wanted")?;
    if on {
        fs::write(wanted(name), "")?;
    } else {
        let _ = fs::remove_file(wanted(name));
    }
    switch(name, on)
}

fn switch(name: &str, on: bool) -> io::Result<()> {
    let link = format!("{}/configs/c.1/ffs.{name}", usb::GADGET);
    if Path::new(&link).exists() == on {
        return Ok(());
    }
    let _ = fs::write(port(), "\n");
    let changed = if on { symlink(format!("{}/functions/ffs.{name}", usb::GADGET), &link) } else { fs::remove_file(&link) };
    bind()?;
    changed?;
    if Path::new(&link).exists() == on { Ok(()) } else { Err(io::Error::other(format!("the kernel did not accept {name}"))) }
}

/// A function that is wanted and ready but was left out in an emergency.
fn missing() -> Option<String> {
    let mut names = fs::read_dir("/run/blanc/wanted").ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    names.find(|n| {
        let ready = fs::read_to_string(format!("{}/functions/ffs.{n}/ready", usb::GADGET));
        !Path::new(&format!("{}/configs/c.1/ffs.{n}", usb::GADGET)).exists() && ready.is_ok_and(|r| r.trim() == "1")
    })
}

/// Turns the port on again whenever it is off, whatever the reason. Does not end.
pub fn watch() -> io::Result<()> {
    let mut state = File::open(format!("/sys/class/udc/{}/state", usb::UDC))?;
    // Each attempt interrupts the network for a moment, so their number is limited.
    let mut attempts = 0;
    loop {
        {
            let _lock = lock()?;
            if fs::read_to_string(port())?.trim().is_empty() {
                log(&format!("USB: the port was off, turning it on: {:?}", bind()));
            } else if let Some(name) = missing().filter(|_| attempts < 10) {
                attempts += 1;
                log(&format!("USB: adding {name} again: {:?}", switch(&name, true)));
            }
        }
        // Reading arms the notification. The time limit is for changes that send none.
        let mut text = String::new();
        state.seek(SeekFrom::Start(0))?;
        state.read_to_string(&mut text)?;
        let mut p = libc::pollfd { fd: state.as_raw_fd(), events: libc::POLLPRI, revents: 0 };
        // SAFETY: one valid entry.
        unsafe { libc::poll(&mut p, 1, 20_000) };
        sleep(Duration::from_millis(500));
    }
}
