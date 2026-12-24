//! The clock chip cannot be set. Ubuntu Touch's `timekeeper` keeps the difference to real time in a
//! file, but on a new installation there is none yet. Take the first one from Android, which keeps it
//! in milliseconds in `ats_2` on `persist`. The vendor's
//! time_daemon would set the clock to its build date; init.time_daemon.rc in the overlay prevents that.

use crate::{log, lp};
use std::path::Path;
use std::{fs, io};

const ANDROID: &str = "/mnt/vendor/persist/time/ats_2";
const TIMEKEEPER: &str = "/data/time/timekeep";
const CHIP: &str = "/sys/class/rtc/rtc0/since_epoch";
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

pub fn run() -> io::Result<()> {
    let file = Path::new(TIMEKEEPER);
    if file.exists() {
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
    fn refuses_nonsense() {
        assert!(offset("23385135", &0i64.to_le_bytes()).is_err());
        assert!(offset("23385135", &i64::MAX.to_le_bytes()).is_err());
        assert!(offset("23385135", &[1, 2, 3]).is_err());
        assert!(offset("", &1_774_752_637_880i64.to_le_bytes()).is_err());
    }
}
