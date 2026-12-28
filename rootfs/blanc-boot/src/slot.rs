//! The bootloader's count of starts, see docs/slots.md. Nothing here writes to the partition table: this only leaves a note that
//! the system started well, and `blanc-init` marks the slot at the next start.

use crate::{log, restart, storage};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

const TOOL: &str = "/usr/libexec/blanc/blanc-slot";
/// Read by the initramfs, slot.rs there.
const NOTE: &str = "/userdata/.blanc-healthy";
/// The saved partition tables. They must survive a restart before anything is written, and the initramfs has only memory then.
const SAVED: &str = "/userdata/.blanc-slot";
const COMPOSITOR: &str = "/usr/sbin/lomiri-system-compositor";
const SHELL: &str = "/usr/bin/lomiri";
const STEP: Duration = Duration::from_secs(10);
/// So many looks in a row must find the interface running: five minutes.
const LOOKS: u32 = 30;

#[derive(Debug, PartialEq)]
struct State {
    left: u32,
    good: bool,
}

/// From the tool's line "...: boot_b is entry 35: priority 3 active yes retry 6 successful no unbootable no".
fn parse(said: &str) -> Option<State> {
    let line = said.lines().find(|l| l.contains(": boot_b is entry "))?;
    let value = |key: &str| line.split_whitespace().skip_while(|w| *w != key).nth(1);
    Some(State { left: value("retry")?.parse().ok()?, good: value("successful")? == "yes" })
}

/// `check` only reads. It ends with an error when there is nothing to mark, so its status says nothing here.
fn state() -> io::Result<State> {
    let o = Command::new(TOOL).arg("check").output()?;
    parse(&String::from_utf8_lossy(&o.stdout)).ok_or_else(|| io::Error::other(String::from_utf8_lossy(&o.stderr).trim().to_string()))
}

/// After a good start, the next one must still have an attempt left for the tool to mark the slot.
const NEEDED: u32 = 2;

#[derive(Debug, PartialEq, Clone, Copy)]
enum Start {
    /// From the partition `boot`. A copy of the same file, started from the computer, looks the same.
    Boot,
    Computer,
    /// The file in the partition is from before the slot was ever marked. This start came from it or from the computer.
    OldFile,
}

/// `there` is the command line in the partition `boot`, if that starts Ubuntu Touch. Only the file for the partition has the word.
fn how(running: &str, there: Option<&str>) -> Start {
    let word = |c: &str| c.split_whitespace().any(|w| w == "blanc.from=boot");
    match there {
        Some(t) if !word(t) => Start::OldFile,
        Some(_) if word(running) => Start::Boot,
        _ => Start::Computer,
    }
}

fn this_start() -> io::Result<Start> {
    Ok(how(&fs::read_to_string("/proc/cmdline")?, restart::our_cmdline()?.as_deref()))
}

fn describe(now: &State, noted: bool, start: Start) -> String {
    if now.good {
        return "Slot b is marked as good. The bootloader does not count its starts.".into();
    }
    let text = format!("Slot b is not marked as good. Starts without the computer that are left: {}.\n", now.left);
    text + match (start, now.left) {
        (Start::OldFile, _) => "The start file in the partition is from an older version, which cannot lead to the mark. Its starts count.\nRun start-by-itself of the new installer.",
        (Start::Computer, _) => "This start came from the computer. It does not count, and it does not lead to the mark.",
        (Start::Boot, 0..NEEDED) => "That is too few for the mark. When none is left, the phone stops in the bootloader.\nRun start-by-itself again there. It should give seven new ones: read in the bootloader's code, not tried.",
        (Start::Boot, _) if noted => "This system has started well. The next start marks the slot.",
        (Start::Boot, _) => "The mark comes at the start after one in which the interface ran for five minutes.",
    }
}

/// For a person. Reads only.
pub fn show() -> io::Result<()> {
    if storage::running_slot()? != "_b" {
        println!("The phone runs slot a. Ubuntu Touch never marks that one.");
        return Ok(());
    }
    let now = state()?;
    println!("{}", describe(&now, fs::exists(NOTE)?, this_start()?));
    if let (false, Ok(said)) = (now.good, fs::read_to_string(format!("{SAVED}/result.txt"))) {
        println!("The last attempt to mark it said:\n{}", said.trim_end());
    }
    Ok(())
}

/// The process that runs this program, if there is one.
fn process(program: &str) -> Option<u32> {
    fs::read_dir("/proc").ok()?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok())
        .find(|pid: &u32| fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|p| p.as_os_str() == program))
}

/// Counts looks at the interface that were good in a row. The compositor must stay the same one: it is started again after a crash.
#[derive(Default)]
struct Watch {
    compositor: Option<u32>,
    good: u32,
}

impl Watch {
    fn look(&mut self, compositor: Option<u32>, shell: bool) -> bool {
        self.good = if compositor.is_some() && compositor == self.compositor && shell { self.good + 1 } else { 0 };
        self.compositor = compositor;
        self.good >= LOOKS
    }
}

/// What is good is this file. If another one is written before the next start, that one has to prove itself.
fn boot_sum() -> io::Result<String> {
    let mut sum = Sha256::new();
    io::copy(&mut restart::boot()?, &mut sum)?;
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Reads the tables of all disks and keeps them on userdata.
fn save_tables() -> io::Result<()> {
    let new = format!("{SAVED}.new");
    for old in [new.as_str(), SAVED] {
        match fs::remove_dir_all(old) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let o = Command::new(TOOL).args(["dump", &new]).output()?;
    if !o.status.success() {
        return Err(io::Error::other(format!("the partition tables were not saved: {}", String::from_utf8_lossy(&o.stderr).trim())));
    }
    fs::set_permissions(&new, fs::Permissions::from_mode(0o700))?;
    fs::rename(new, SAVED)
}

/// Writes the note and reads it back. That is also the proof that the storage can be written.
fn leave_note(left: u32, boot: &str) -> io::Result<()> {
    let (new, text) = (format!("{NOTE}.new"), format!("left={left}\nboot={boot}\n"));
    let mut f = File::create(&new)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(new, NOTE)?;
    // The next start looks without repeating the journal, so the note has to be in its place and not only there.
    unsafe { libc::sync() };
    if fs::read_to_string(NOTE)? == text { Ok(()) } else { Err(io::Error::other("the note does not read back")) }
}

/// Waits until this start has proven good. Does nothing in a start from memory, on slot a, or when the slot is marked.
pub fn healthy() -> io::Result<()> {
    if storage::running_slot()? != "_b" || this_start()? != Start::Boot || !storage::on_flash("/userdata")? {
        return Ok(());
    }
    let now = state()?;
    if now.good {
        return Ok(());
    }
    if now.left < NEEDED {
        log(&format!("slot b: {} starts are left, too few for the mark. When none is left, run start-by-itself again from the computer (read in the bootloader's code, not tried)", now.left));
        return Ok(());
    }
    let mut watch = Watch::default();
    while !watch.look(process(COMPOSITOR), process(SHELL).is_some()) {
        sleep(STEP);
    }
    save_tables()?;
    leave_note(now.left, &boot_sum()?)?;
    log(&format!("slot b: this start was good, {} are left; the next one marks the slot", now.left));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_from_the_tool() {
        let said = "/dev/sdf: boot_b is entry 35: priority 3 active yes retry 5 successful no unbootable no\nboot_a: priority 2 active no retry 6 successful yes unbootable yes\n";
        assert_eq!(parse(said), Some(State { left: 5, good: false }));
        assert_eq!(parse("no disk has boot_b"), None);
    }

    #[test]
    fn five_quiet_minutes() {
        let mut w = Watch::default();
        assert!((0..LOOKS).all(|_| !w.look(Some(7), true)), "the first look has nothing to compare with");
        assert!(w.look(Some(7), true));
        let mut w = Watch::default();
        assert!((0..500).all(|n| !w.look(Some(n / 20), true)), "a compositor that keeps crashing");
        assert!((0..500).all(|n| !w.look(Some(7), n % 20 != 0)), "a shell that comes and goes");
        assert!((0..500).all(|_| !w.look(None, true)));
    }

    #[test]
    fn words_for_the_owner() {
        let say = |left, good, noted, start| describe(&State { left, good }, noted, start);
        assert!(say(3, true, false, Start::Computer).starts_with("Slot b is marked"));
        assert!(say(2, false, true, Start::Boot).contains("next start marks") && say(2, false, false, Start::Boot).contains("five minutes"));
        for left in [0, 1] {
            let text = say(left, false, true, Start::Boot);
            assert!(text.contains(&format!("left: {left}.")) && text.contains("too few") && text.contains("not tried") && !text.contains("next start marks"), "{text}");
        }
        assert!(say(5, false, true, Start::Computer).contains("does not count"));
        assert!(say(5, false, false, Start::OldFile).contains("Its starts count"));
    }

    #[test]
    fn where_a_start_came_from() {
        let (new, old, start) = ("blanc.disk=ui blanc.from=boot panic=10", "blanc.disk=ui panic=10", "console=x blanc.disk=ui panic=10 printk.devkmsg=on");
        assert_eq!(how(new, Some(new)), Start::Boot);
        assert_eq!(how(start, Some(new)), Start::Computer);
        assert_eq!(how(old, Some(old)), Start::OldFile);
        assert_eq!(how(new, Some(old)), Start::OldFile);
        assert_eq!((how(start, None), how(new, None)), (Start::Computer, Start::Computer), "Android's file is in the partition");
    }

    #[test]
    fn the_note_is_what_the_initramfs_reads() {
        let there = include_str!("../../../initramfs/blanc-init/src/slot.rs");
        assert!(there.contains("const NOTE: &str = \".blanc-healthy\";") && there.contains("value(note, \"left=\")") && there.contains("value(note, \"boot=\")"));
        assert_eq!(NOTE, "/userdata/.blanc-healthy");
    }
}
