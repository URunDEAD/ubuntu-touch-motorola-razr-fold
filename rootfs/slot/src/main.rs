//! Saves the partition tables of the Motorola Razr Fold, and marks slot b as successfully started.
//!
//! The bootloader takes one of seven attempts away at each start of a slot that is not marked successful. Android marks it
//! after a good start; a system without Android has to do it itself. See docs/slots.md.

/// Like `println!`. A reader that has gone away must not end the program halfway.
#[macro_export]
macro_rules! say {
    ($($a:tt)*) => {{ use std::io::Write; let _ = writeln!(std::io::stdout(), $($a)*); }};
}

mod disk;
mod gpt;
mod repair;
mod save;
mod sha256;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;

use disk::{Device, Unlocked};
use gpt::{describe, UNBOOTABLE};
use repair::{Failure, Tables};

const USAGE: &str = "usage: blanc-slot dump <new directory>        saves the partition tables of all disks, reads only
       blanc-slot check                       shows the state and what `mark` would write, reads only
       blanc-slot mark <directory> --write    marks slot b as successful; needs the saved tables
       blanc-slot undo <directory> --write    puts the saved table of that disk back
options: --disks <a,b,...>   other disks or image files than /dev/sda to /dev/sdh";

/// `all_needed`: whether a disk that cannot be opened is an error or only worth a line.
fn disks(list: Option<&str>, all_needed: bool) -> Result<Vec<Device>, String> {
    let paths: Vec<PathBuf> = match list {
        Some(l) => l.split(',').map(PathBuf::from).collect(),
        None => ('a'..='h').map(|c| PathBuf::from(format!("/dev/sd{c}"))).filter(|p| p.exists()).collect(),
    };
    let mut open = vec![];
    for p in paths {
        match Device::open(&p) {
            Ok(d) => open.push(d),
            Err(e) if all_needed => return Err(format!("{}: {e}", p.display())),
            Err(e) => say!("note: {} is left out: {e}", p.display()),
        }
    }
    Ok(open)
}

/// The disk that holds `boot_b`, and its tables.
fn target(all: &mut [Device]) -> Result<(usize, Tables), String> {
    let mut found = None;
    let mut slot_a = None;
    for (n, d) in all.iter_mut().enumerate() {
        // Only the disk with boot_b has to be perfect. The state of the others is worth a line.
        let t = match Tables::read(d) {
            Ok(t) => t,
            Err(e) => {
                say!("note: {}: {e}", d.path.display());
                match repair::read_copy(d, gpt::Copy::Primary).or_else(|_| repair::read_copy(d, gpt::Copy::Backup)) {
                    Ok(one) if one.find("boot_b")?.is_none() => Tables { primary: one.clone(), backup: one },
                    Ok(_) => return Err(format!("{}: this disk has boot_b: {e}", d.path.display())),
                    Err(_) => return Err(format!("{}: no table can be read", d.path.display())),
                }
            }
        };
        if let Some(i) = t.primary.find("boot_a")? {
            if slot_a.replace(t.primary.attributes(i)).is_some() {
                return Err("boot_a is on two disks".into());
            }
        }
        if t.primary.find("boot_b")?.is_some() && found.replace((n, t)).is_some() {
            return Err("boot_b is on two disks".into());
        }
    }
    let (n, t) = found.ok_or("no disk has boot_b")?;
    let i = t.primary.find("boot_b")?.unwrap();
    say!("{}: boot_b is entry {}: {}", all[n].path.display(), i + 1, describe(t.primary.attributes(i)));
    match slot_a {
        Some(a) => {
            say!("boot_a: {}", describe(a));
            if a & UNBOOTABLE == 0 {
                return Err("slot a is not marked unbootable; this was not expected".into());
            }
        }
        None => return Err("no disk has boot_a".into()),
    }
    // Android's boot control marks many partitions of the slot. The bootloader looks at boot_b only, and so do we.
    let without: Vec<_> = t.primary.names().filter(|(n, name)| name.ends_with("_b") && t.primary.attributes(*n) & gpt::SUCCESSFUL == 0).map(|n| n.1).collect();
    say!("entries of slot b on this disk without the mark: {}", without.join(" "));
    Ok((n, t))
}

fn show_plan(old: &Tables, new: &Tables) {
    for (name, o, n) in [("primary", &old.primary, &new.primary), ("backup", &old.backup, &new.backup)] {
        let (header, entries) = o.differences(n);
        for at in header {
            say!("  {name} header, block {}, byte {at}: {:02x} -> {:02x}", o.header.my_block, o.header_block()[at], n.header_block()[at]);
        }
        for at in entries {
            say!("  {name} entries, block {}, byte {}: {:02x} -> {:02x}", o.header.entries_block + (at / gpt::BLOCK) as u64, at % gpt::BLOCK, o.entries()[at], n.entries()[at]);
        }
    }
}

fn write(device: &mut Device, old: &Tables, new: &Tables) -> Result<(), String> {
    // Nothing is printed while the disk is open: a stuck terminal would keep it open.
    say!("opening {} for writing", device.path.display());
    let mut open = Unlocked::new(device, false).map_err(|e| format!("nothing written: {e}"))?;
    let result = repair::write(open.device, old, new);
    let locked = open.lock();
    let advice = "DO NOT RESTART THE PHONE. The running system can still write the table again";
    match result {
        Ok(()) => say!("written, read back from the disk, both copies are right"),
        Err(Failure::Untouched(e)) => return Err(format!("nothing written: {e}")),
        Err(Failure::Backup(e)) => return Err(format!("the backup copy failed, the primary was not touched and is right: {e}. {advice}: `undo`")),
        Err(Failure::Primary(e)) => return Err(format!("the primary copy failed, the backup is right: {e}. {advice}: `undo`")),
    }
    locked.map_err(|e| format!("the table is right, but the write protection is not: {e}"))?;
    say!("write protection is back");
    Ok(())
}

fn run(words: &[String], list: Option<&str>, may_write: bool) -> Result<(), String> {
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    if !matches!(words[..], ["dump" | "mark" | "undo", _] | ["check"]) {
        return Err(USAGE.into());
    }
    let mut all = disks(list, matches!(words[0], "dump" | "mark"))?;
    match words[..] {
        ["dump", dir] => save::dump(&mut all, Path::new(dir)),
        ["check"] => {
            let (_, old) = target(&mut all)?;
            let new = repair::plan(&old)?;
            say!("would write:");
            show_plan(&old, &new);
            Ok(())
        }
        ["mark", dir] => {
            let (n, old) = target(&mut all)?;
            save::same_as_saved(&mut all[n], Path::new(dir), &old)?;
            let new = repair::plan(&old)?;
            show_plan(&old, &new);
            if !may_write {
                return Err("nothing written: --write is missing".into());
            }
            write(&mut all[n], &old, &new)
        }
        ["undo", dir] => save::undo(&mut all, Path::new(dir), may_write),
        _ => Err(USAGE.into()),
    }
}

fn main() {
    let (mut words, mut list, mut may_write) = (vec![], None, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--write" => may_write = true,
            "--disks" => match args.next() {
                Some(l) if !l.starts_with('-') => list = Some(l),
                _ => usage(),
            },
            _ if a.starts_with('-') => usage(),
            _ => words.push(a),
        }
    }
    if let Err(e) = run(&words, list.as_deref(), may_write) {
        // Not `eprintln!`, which panics when nobody reads.
        let _ = writeln!(std::io::stderr(), "{e}");
        exit(1);
    }
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    exit(2)
}
