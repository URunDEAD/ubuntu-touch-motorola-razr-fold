//! Marks slot b as successfully started, once, at the start after a good one. See docs/slots.md.
//!
//! The running system only leaves a note that it is well. The mark is written here because `blanc-slot` wants every disk
//! write-protected and nothing on slot b's disk in use, and this is the only moment when an installed system is like that.
//! Whatever goes wrong here is logged, and the start goes on.

use crate::log;
use std::fs::{self, File, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Written by `blanc-boot healthy` on /userdata: `left=<attempts left in that start>` and `boot=<sha256 of the partition boot_b>`.
const NOTE: &str = ".blanc-healthy";
/// The saved partition tables and what the tool said, for a look or an `undo` later.
const KEPT: &str = ".blanc-slot";
const TOOL: &str = "/blanc-slot";
const SAVED: &str = "/tmp/slot";

#[derive(Debug, PartialEq)]
struct State {
    left: u32,
    good: bool,
}

/// From the tool's line "...: boot_b is entry 35: priority 3 active yes retry 6 successful no unbootable no".
fn state(said: &str) -> Option<State> {
    let line = said.lines().find(|l| l.contains(": boot_b is entry "))?;
    let value = |key: &str| line.split_whitespace().skip_while(|w| *w != key).nth(1);
    Some(State { left: value("retry")?.parse().ok()?, good: value("successful")? == "yes" })
}

fn value<'a>(note: &'a str, key: &str) -> Option<&'a str> {
    note.lines().find_map(|l| l.strip_prefix(key)).map(str::trim)
}

fn noted(note: &str) -> Option<(u32, &str)> {
    Some((value(note, "left=")?.parse().ok()?, value(note, "boot=").filter(|b| b.len() == 64)?))
}

/// Only the file for the partition `boot` has this word, and only slot b is ever marked.
fn may_mark(cmdline: &str, bootconfig: &str) -> bool {
    let slot = bootconfig.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "androidboot.slot_suffix");
    cmdline.split_whitespace().any(|w| w == "blanc.from=boot") && slot.is_some_and(|(_, v)| v.trim().trim_matches('"') == "_b")
}

#[derive(Debug, PartialEq)]
enum Next {
    Mark,
    /// The note has served.
    Done,
    /// The same file can be started from memory too. The bootloader takes no attempt then.
    NotFromBoot,
}

fn next(now: &State, noted: u32) -> Next {
    match now {
        State { good: true, .. } => Next::Done,
        State { left, .. } if *left >= noted => Next::NotFromBoot,
        _ => Next::Mark,
    }
}

fn tool(args: &[&str]) -> (bool, String) {
    match Command::new(TOOL).args(args).output() {
        Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))),
        Err(e) => (false, format!("{TOOL}: {e}\n")),
    }
}

fn find(partition: &str) -> Option<String> {
    let name = format!("PARTNAME={partition}");
    fs::read_dir("/sys/class/block").into_iter().flatten().flatten()
        .find(|e| fs::read_to_string(e.path().join("uevent")).is_ok_and(|t| t.lines().any(|l| l == name)))
        .map(|e| format!("/dev/{}", e.file_name().to_string_lossy()))
}

fn boot_sum() -> Option<String> {
    let o = Command::new("/bin/busybox").args(["sha256sum", &find("boot_b")?]).output().ok()?;
    String::from_utf8_lossy(&o.stdout).split_whitespace().next().map(Into::into)
}

pub fn note(at: &str) -> Option<String> {
    fs::read_to_string(Path::new(at).join(NOTE)).ok()
}

/// To be called while every disk is write-protected and none is mounted. Returns whether the note is used up.
pub fn mark(note: &str) -> bool {
    let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
    if !may_mark(&read("/proc/cmdline"), &read("/proc/bootconfig")) {
        return false;
    }
    let Some((noted, boot)) = noted(note) else {
        log("slot: the note cannot be read");
        return true;
    };
    // The disks appear one after the other.
    let limit = Instant::now() + Duration::from_secs(10);
    while (find("boot_a").is_none() || find("boot_b").is_none()) && Instant::now() < limit {
        sleep(Duration::from_millis(200));
    }
    crate::lock_disks();
    let (_, said) = tool(&["check"]);
    let Some(now) = state(&said) else {
        log(&format!("slot: the state cannot be read: {}", said.trim_end().replace('\n', "; ")));
        return false;
    };
    match next(&now, noted) {
        Next::Done => return true,
        Next::NotFromBoot => return false,
        Next::Mark => {}
    }
    if boot_sum().as_deref() != Some(boot) {
        log("slot: the start file is another one than in the good start, and has to prove itself first");
        return true;
    }
    log(&format!("slot: the last start was good, {} attempts left; marking slot b", now.left));
    let _ = fs::remove_dir_all(SAVED);
    let (mut ok, mut said) = tool(&["dump", SAVED]);
    if ok {
        (ok, said) = tool(&["mark", SAVED, "--write"]);
    }
    log(if ok { "slot: slot b is marked" } else { "slot: slot b could not be marked" });
    said.lines().for_each(|l| log(&format!("slot: {l}")));
    crate::check("slot", fs::create_dir_all(SAVED).and_then(|()| fs::write(format!("{SAVED}/result.txt"), said)));
    true
}

/// Keeps what `mark` left in memory, and removes the note. `at` is the mounted userdata.
pub fn keep(at: &str) -> io::Result<()> {
    let (new, kept) = (Path::new(at).join(".blanc-slot.new"), Path::new(at).join(KEPT));
    if Path::new(SAVED).is_dir() {
        let _ = fs::remove_dir_all(&new);
        fs::create_dir(&new)?;
        fs::set_permissions(&new, Permissions::from_mode(0o700))?;
        for e in fs::read_dir(SAVED)? {
            let e = e?;
            fs::copy(e.path(), new.join(e.file_name()))?;
            File::open(new.join(e.file_name()))?.sync_all()?;
        }
        let _ = fs::remove_dir_all(&kept);
        fs::rename(new, kept)?;
    }
    fs::remove_file(Path::new(at).join(NOTE))?;
    File::open(at)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "/dev/sdf: boot_b is entry 35: priority 3 active yes retry 5 successful no unbootable no\n";

    #[test]
    fn state_from_the_tool() {
        assert_eq!(state(&format!("note: x\n{LINE}boot_a: priority 2 active no retry 6 successful yes unbootable yes\n")), Some(State { left: 5, good: false }));
        assert_eq!(state(&LINE.replace("successful no", "successful yes")), Some(State { left: 5, good: true }));
        assert_eq!(state("no disk has boot_b\n"), None);
    }

    #[test]
    fn only_after_a_normal_start() {
        let s = |left, good| State { left, good };
        assert_eq!(next(&s(5, false), 6), Next::Mark);
        assert_eq!(next(&s(6, false), 6), Next::NotFromBoot, "a start from memory takes no attempt");
        assert_eq!(next(&s(7, false), 6), Next::NotFromBoot, "written again since");
        assert_eq!(next(&s(5, true), 6), Next::Done);
        let sum = "0".repeat(64);
        assert_eq!(noted(&format!("left=6\nboot={sum}\n")), Some((6, sum.as_str())));
        assert_eq!((noted("left=6\n"), noted(&format!("left=x\nboot={sum}\n")), noted("")), (None, None, None));
    }

    #[test]
    fn never_from_memory_and_never_slot_a() {
        let (b, a) = ("androidboot.x = \"1\"\nandroidboot.slot_suffix = \"_b\"\n", "androidboot.slot_suffix = \"_a\"\n");
        assert!(may_mark("rdinit=/blanc-init blanc.disk=ui blanc.from=boot panic=10", b));
        assert!(!may_mark("rdinit=/blanc-init blanc.disk=ui panic=10", b));
        assert!(!may_mark("rdinit=/blanc-init blanc.disk=ui blanc.from=boot panic=10", a));
        assert!(!may_mark("rdinit=/blanc-init blanc.disk=ui blanc.from=boot panic=10", ""));
    }
}
