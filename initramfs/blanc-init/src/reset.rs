//! "Reset phone" in Settings. Ubuntu Touch leaves the order in a file and restarts; its recovery would carry it
//! out. This port has no recovery, so it is done here, before anything is mounted.

use crate::log;
use std::fs;
use std::io;
use std::path::Path;

/// Where Ubuntu Touch's update service writes its order. It lies in the directory that is moved away last.
const ORDER: &str = "android-data/cache/recovery/ubuntu_command";
/// Everything a user can have changed. The root image is not in here.
const DATA: [&str; 3] = ["user-data", "system-data", "android-data"];
/// Files that switch extras on.
const SWITCHES: [&str; 5] = [".blanc-serial-log", ".blanc-adb", ".blanc-share", ".blanc-no-pen", ".blanc-usb-moded"];
const TRASH: &str = ".blanc-erase";

/// Erases the user's data below `at` if a reset was ordered, or finishes one that was interrupted.
pub fn run(at: &Path) -> io::Result<()> {
    let trash = at.join(TRASH);
    let ordered = fs::read_to_string(at.join(ORDER)).is_ok_and(|t| t.lines().any(|l| l.trim() == "format data"));
    if ordered {
        log("reset: erasing the user's data");
        if !trash.is_dir() {
            fs::create_dir(&trash)?;
        }
        for name in DATA {
            let from = at.join(name);
            if fs::symlink_metadata(&from).is_ok() {
                let to = (0..).map(|n| trash.join(format!("{name}.{n}"))).find(|p| fs::symlink_metadata(p).is_err());
                fs::rename(&from, to.expect("endless"))?;
            }
        }
        for name in SWITCHES {
            match fs::remove_file(at.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => log(&format!("reset: {name}: {e}")),
                _ => {}
            }
        }
        unsafe { libc::sync() };
    }
    if fs::symlink_metadata(&trash).is_ok_and(|m| m.is_dir()) {
        // Does not follow symlinks.
        fs::remove_dir_all(&trash)?;
        unsafe { libc::sync() };
        log("reset: done");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn phone(name: &str) -> PathBuf {
        let at = std::env::temp_dir().join(format!("blanc-reset-{name}-{}", std::process::id()));
        for d in ["user-data/phablet", "system-data/etc", "android-data/cache/recovery", "outside"] {
            fs::create_dir_all(at.join(d)).unwrap();
        }
        for f in ["ubuntu.img", "ubuntu.img.old", ".blanc-adb", ".blanc-ui", "user-data/phablet/photo", "outside/keep"] {
            fs::write(at.join(f), f).unwrap();
        }
        std::os::unix::fs::symlink(at.join("outside"), at.join("user-data/phablet/link")).unwrap();
        at
    }

    fn left(at: &Path) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(at).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn nothing_happens_without_the_order() {
        let at = phone("none");
        let before = left(&at);
        run(&at).unwrap();
        fs::write(at.join(ORDER), "update something\n").unwrap();
        run(&at).unwrap();
        assert_eq!(left(&at), before);
        assert!(at.join("user-data/phablet/photo").exists());
        fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn erases_the_data_and_keeps_the_system() {
        let at = phone("all");
        fs::write(at.join(ORDER), "format data\n").unwrap();
        run(&at).unwrap();
        assert_eq!(left(&at), [".blanc-ui", "outside", "ubuntu.img", "ubuntu.img.old"]);
        assert!(at.join("outside/keep").exists(), "a link's target is not touched");
        run(&at).unwrap();
        fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn finishes_an_interrupted_reset() {
        let at = phone("cut");
        fs::write(at.join(ORDER), "format data\nenable factory_wipe\n").unwrap();
        fs::create_dir(at.join(TRASH)).unwrap();
        fs::rename(at.join("user-data"), at.join(TRASH).join("user-data.0")).unwrap();
        run(&at).unwrap();
        assert_eq!(left(&at), [".blanc-ui", "outside", "ubuntu.img", "ubuntu.img.old"]);
        // Cut off after everything was moved: the order is gone, the rest is still erased.
        fs::create_dir_all(at.join(TRASH).join("user-data.0/x")).unwrap();
        run(&at).unwrap();
        assert!(!at.join(TRASH).exists());
        fs::remove_dir_all(at).unwrap();
    }
}
