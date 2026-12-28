//! Early boot helper for Ubuntu Touch on the Motorola Razr Fold.
//!
//! `storage` write-protects flash and mounts the Android partitions of the running slot read-only.
//! `data` gives Android's /data a filesystem of its own.
//! `slot` shows how many starts the bootloader still allows, `healthy` notes that this one was good.
//! `clock` gives Ubuntu Touch's timekeeper the time difference that Android saved.
//! `sensors` repairs a start in which the sensor DSP did not come up.
//! `usb` brings up a USB network and log console, `usb-watch` keeps the port on. `mtp` adds file transfer to it, `mtp-stop` removes it.
//! `adb-mount`, `adb` and `adb-stop` do the same around Ubuntu Touch's own adbd.
//! `share` gives the computer on the USB port the phone's internet connection, `share-stop` ends that.
//! `restart-guard` keeps a restart from ending in Android while `boot` is Android's.
//! `lp <super image> <a|b>` lists a slot's logical partitions; it changes nothing.

mod adb;
mod clock;
mod data;
mod dm;
mod ffs;
mod lp;
mod mtp;
mod ramcopy;
mod restart;
mod sensors;
mod share;
mod slot;
mod storage;
mod usb;

use std::fs::File;
use std::io::{self, Write};

/// Ubuntu Touch's user.
const PHABLET: u32 = 32011;

fn log(msg: &str) {
    eprintln!("{msg}");
    if let Ok(mut k) = File::options().write(true).open("/dev/kmsg") {
        // Each write becomes a line of its own.
        let _ = k.write_all(format!("<5>blanc-boot: {msg}\n").as_bytes());
    }
}

fn os(ret: libc::c_int) -> io::Result<()> {
    if ret < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn list(image: &str, slot: &str) -> io::Result<()> {
    for p in lp::read(&mut File::open(image)?, u32::from(slot == "b"))? {
        println!("{:<16} {:>12} {:?}", p.name, p.extents.iter().map(|e| e.len * 512).sum::<u64>(), p.extents);
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["storage"] => storage::run(),
        ["data"] => data::setup(),
        ["slot"] => slot::show(),
        ["healthy"] => slot::healthy(),
        ["clock"] => clock::run(),
        ["sensors"] => sensors::run(),
        ["usb"] => usb::run(),
        ["usb-watch"] => ffs::watch(),
        ["adb-mount"] => adb::mount(),
        ["adb"] => adb::start(),
        ["adb-stop"] => adb::stop(),
        ["restart-guard"] => restart::guard(),
        ["share"] => share::run(),
        ["share-stop"] => share::stop(),
        ["mtp"] => mtp::run(),
        ["mtp-stop"] => mtp::stop(),
        ["lp", image, slot @ ("a" | "b")] => list(image, slot),
        _ => Err(io::Error::other("usage: blanc-boot storage | data | slot | healthy | clock | sensors | usb | usb-watch | share | share-stop | mtp | mtp-stop | adb-mount | adb | adb-stop | restart-guard | lp <super image> <a|b>")),
    };
    if let Err(e) = r {
        log(&format!("failed: {e}"));
        std::process::exit(1);
    }
}
