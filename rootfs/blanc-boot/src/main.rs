//! Early boot helper for Ubuntu Touch on the Motorola Razr Fold.
//!
//! `storage` write-protects flash and mounts the Android partitions of the running slot read-only.
//! `clock` gives Ubuntu Touch's timekeeper the time difference that Android saved.
//! `usb` brings up a USB network and log console.
//! `lp <super image> <a|b>` lists a slot's logical partitions; it changes nothing.

mod clock;
mod dm;
mod lp;
mod ramcopy;
mod storage;
mod usb;

use std::fs::File;
use std::io::{self, Write};

fn log(msg: &str) {
    eprintln!("{msg}");
    if let Ok(mut k) = File::options().write(true).open("/dev/kmsg") {
        let _ = writeln!(k, "<5>blanc-boot: {msg}");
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
        ["clock"] => clock::run(),
        ["usb"] => usb::run(),
        ["lp", image, slot @ ("a" | "b")] => list(image, slot),
        _ => Err(io::Error::other("usage: blanc-boot storage | clock | usb | lp <super image> <a|b>")),
    };
    if let Err(e) = r {
        log(&format!("failed: {e}"));
        std::process::exit(1);
    }
}
