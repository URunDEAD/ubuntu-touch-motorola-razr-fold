//! Repairs a rare start in which the sensor part of the audio DSP does not come up.
//!
//! Then the vendor's sensor driver waits forever, and with it the camera driver, folding, rotation and
//! brightness. The fold switch is an input device that the sensor driver creates when it is ready, so it
//! shows the fault. The repair restarts the DSP through the switch that the vendor made for it, and
//! then everything that was waiting. The logs of the bad start are kept, because its cause is unknown.

use crate::log;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{fs, io};

const FOLD_SWITCH: &str = "N: Name=\"MotFlip_LID\"";
const RESTART_DSP: &str = "/sys/kernel/boot_adsp/ssr";
const KEPT_LOG: &str = "/var/log/blanc-sensor-fault.log";
/// Good starts need about 10 seconds from the start of the kernel, and less from the container's.
const PATIENCE: Duration = Duration::from_secs(40);
/// In the order in which they need each other.
const DRIVERS: [&str; 3] = ["vendor.sensors", "vendor.sensors-hal-multihal", "vendor.camera-provider"];

fn ready(devices: &str) -> bool {
    devices.lines().any(|l| l == FOLD_SWITCH)
}

fn wait() -> bool {
    let end = Instant::now() + PATIENCE;
    loop {
        if fs::read_to_string("/proc/bus/input/devices").is_ok_and(|d| ready(&d)) {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        sleep(Duration::from_secs(1));
    }
}

fn android(args: &[&str]) -> io::Result<Vec<u8>> {
    Ok(Command::new("/usr/bin/lxc-attach").args(["-n", "android", "--"]).args(args).output()?.stdout)
}

fn keep_logs() -> io::Result<()> {
    let mut all = Command::new("/usr/bin/dmesg").output()?.stdout;
    all.extend(android(&["/system/bin/logcat", "-d", "-b", "all", "-v", "monotonic"])?);
    fs::write(KEPT_LOG, all)
}

pub fn run() -> io::Result<()> {
    if wait() {
        return Ok(());
    }
    log("the sensor DSP did not come up; restarting it");
    if let Err(e) = keep_logs() {
        log(&format!("{KEPT_LOG}: {e}"));
    }
    fs::write(RESTART_DSP, "1")?;
    sleep(Duration::from_secs(3));
    for driver in DRIVERS {
        android(&["/system/bin/setprop", "ctl.restart", driver])?;
        sleep(Duration::from_secs(1));
    }
    if !wait() {
        return Err(io::Error::other("the sensors are still missing after a restart of the DSP"));
    }
    let restarted = Command::new("/usr/bin/systemctl").args(["restart", "sensorfwd.service"]).status()?;
    log(&format!("the sensors are back; sensorfwd: {restarted}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_fold_switch() {
        assert!(ready("I: Bus=0000\nN: Name=\"MotFlip_LID\"\nP: Phys=\n"));
        assert!(!ready("N: Name=\"gpio-keys\"\n"));
        assert!(!ready(""));
    }
}
