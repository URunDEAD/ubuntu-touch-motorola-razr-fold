//! The clock chip cannot be set. Ubuntu Touch's `timekeeper` keeps the difference to real time in a
//! file, but on a new installation there is none yet. Take the first one from Android, which keeps it
//! in milliseconds in `ats_2` on `persist`. The vendor's
//! time_daemon would set the clock to its build date; init.time_daemon.rc in the overlay prevents that.
//!
//! The chip can also lose its count: after a restart forced with the keys it began at 0 again. The kept difference then gives a time
//! long ago. The real time cannot be known without a network, but it is not before the last time this system has seen.

use crate::{log, lp};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::{fs, io};

const ANDROID: &str = "/mnt/vendor/persist/time/ats_2";
const TIMEKEEPER: &str = "/data/time/timekeep";
const CHIP: &str = "/sys/class/rtc/rtc0/since_epoch";
/// Written when the phone is switched off, and once a minute by systemd-timesyncd. Their dates are times that have been.
const SEEN: [&str; 2] = [TIMEKEEPER, "/userdata/system-data/var/lib/systemd/timesync/clock"];
/// 2026-08-01, before the first build for this phone, and 2100-01-01.
const PLAUSIBLE: std::ops::Range<i64> = 1_785_542_400..4_102_444_800;

/// The difference in seconds, if it gives a plausible time.
fn offset(chip: &str, saved: &[u8]) -> io::Result<i64> {
    let chip: i64 = chip.trim().parse().map_err(|_| lp::bad("clock chip gives no number"))?;
    let saved = i64::from_le_bytes(saved.try_into().map_err(|_| lp::bad("time offset is not 8 bytes long"))?) / 1000;
    match chip.checked_add(saved) {
        Some(t) if PLAUSIBLE.contains(&t) => Ok(saved),
        _ => Err(lp::bad("Android's time offset gives an implausible time")),
    }
}

/// A new difference, if the kept one gives a time before `seen`. The file's date is rounded, so a minute does not count.
fn corrected(chip: &str, kept: &str, seen: i64) -> Option<i64> {
    let (chip, kept): (i64, i64) = (chip.trim().parse().ok()?, kept.trim().parse().ok()?);
    (PLAUSIBLE.contains(&seen) && chip.checked_add(kept)? < seen - 60).then_some(seen - chip)
}

pub fn run() -> io::Result<()> {
    let file = Path::new(TIMEKEEPER);
    if file.exists() {
        let seen = SEEN.iter().filter_map(|f| Some(fs::metadata(f).ok()?.mtime())).max().unwrap_or(0);
        if let Some(seconds) = corrected(&fs::read_to_string(CHIP)?, &fs::read_to_string(file)?, seen) {
            fs::write(file, seconds.to_string())?;
            log("the clock chip has lost its count; the time goes on from the last one seen, until the network gives the right one");
        }
        return Ok(());
    }
    let seconds = offset(&fs::read_to_string(CHIP)?, &fs::read(ANDROID)?)?;
    fs::create_dir_all("/data/time")?;
    fs::write(file, seconds.to_string())?;
    log("took the time from Android");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_seconds() {
        assert_eq!(offset("23385135\n", &1_774_752_637_880i64.to_le_bytes()).unwrap(), 1_774_752_637);
    }

    #[test]
    fn a_chip_that_begins_again() {
        let (kept, seen) = ("1774752637", 1_798_137_772);
        assert_eq!(corrected("23385200\n", kept, seen), None, "in order");
        assert_eq!(corrected("23385100", kept, seen), None, "a few seconds are no fault");
        assert_eq!(corrected("70", kept, seen), Some(seen - 70), "goes on from the last time seen");
        assert_eq!(corrected("70", kept, 0), None, "nothing better is known");
        assert_eq!(corrected("70", "x", seen), None);
    }

    #[test]
    fn refuses_nonsense() {
        assert!(offset("23385135", &0i64.to_le_bytes()).is_err());
        assert!(offset("23385135", &i64::MAX.to_le_bytes()).is_err());
        assert!(offset("23385135", &[1, 2, 3]).is_err());
        assert!(offset("", &1_774_752_637_880i64.to_le_bytes()).is_err());
    }
}
