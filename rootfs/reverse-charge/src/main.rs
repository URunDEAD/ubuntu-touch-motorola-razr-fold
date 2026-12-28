//! Lets the phone charge other devices on its back, when the switch on the battery page is on.
//!
//! The switch is a GSettings key of the user, so this runs as the user too. `blanc-reverse-charge.service`
//! hands it the one file it writes, `tx_mode`. The charging itself is done by the firmware.
//!
//! It ends by itself: when the battery runs low, when the phone gets warm or lies on a charger itself, and
//! when nothing has been charged for a while. It is always off after a restart.

use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const SCHEMA: &str = "io.github.urundead.blanc.power";
const KEY: &str = "reverse-charging";
const SUPPLIES: &str = "/sys/class/power_supply";

const MIN_CAPACITY: i32 = 30;
/// Tenths of a degree, of the battery.
const MAX_TEMPERATURE: i32 = 430;
const LONELY: Duration = Duration::from_secs(120);
/// The firmware needs a moment until it reports the mode it was given.
const SETTLE: Duration = Duration::from_secs(10);
const CHECK: Duration = Duration::from_secs(3);

/// What the driver reports. An unreadable value is `None`.
#[derive(Clone, Copy, Debug)]
struct State {
    capacity: Option<i32>,
    temperature: Option<i32>,
    /// The phone itself lies on a charger.
    charged: Option<i32>,
    sending: Option<i32>,
    receiver: Option<i32>,
}

fn number(path: &str) -> Option<i32> {
    fs::read_to_string(Path::new(SUPPLIES).join(path)).ok()?.trim().parse().ok()
}

fn state() -> State {
    State {
        capacity: number("battery/capacity"),
        temperature: number("battery/temp"),
        charged: number("wireless/online"),
        sending: number("wireless/device/tx_mode"),
        receiver: number("wireless/device/rx_connected"),
    }
}

/// Why charging another device must not start or go on. What cannot be read counts as a reason.
fn forbidden(s: &State) -> Option<&'static str> {
    if s.capacity.is_none_or(|c| c < MIN_CAPACITY) {
        Some("the battery is low")
    } else if s.temperature.is_none_or(|t| t > MAX_TEMPERATURE) {
        Some("the battery is warm")
    } else if s.charged != Some(0) {
        Some("the phone lies on a charger")
    } else {
        None
    }
}

/// Why to end it now. `on` and `idle`: how long it has been on, and without another device.
fn finished(s: &State, on: Duration, idle: Duration) -> Option<&'static str> {
    forbidden(s).or(if s.sending != Some(1) && on >= SETTLE {
        Some("the charger chip ended it")
    } else if idle >= LONELY {
        Some("there is no other device")
    } else {
        None
    })
}

fn send(on: bool) -> io::Result<()> {
    fs::write(Path::new(SUPPLIES).join("wireless/device/tx_mode"), if on { "1" } else { "0" })
}

fn reset_switch() -> io::Result<()> {
    let status = Command::new("gsettings").args(["set", SCHEMA, KEY, "false"]).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other("cannot reset the switch")) }
}

/// One line of `gsettings monitor`: "reverse-charging: true".
fn switched(line: &str) -> Option<bool> {
    line.strip_prefix(KEY)?.strip_prefix(':')?.trim().parse().ok()
}

fn run() -> io::Result<()> {
    send(false)?;
    let mut monitor = Command::new("gsettings").args(["monitor", SCHEMA, KEY]).stdout(Stdio::piped()).spawn()?;
    let lines = BufReader::new(monitor.stdout.take().expect("it is piped")).lines();
    let (tell, switch) = mpsc::channel();
    thread::spawn(move || lines.map_while(Result::ok).filter_map(|l| switched(&l)).try_for_each(|on| tell.send(on)));
    reset_switch()?;

    // Since when it is on, and since when no other device is there.
    let mut on: Option<(Instant, Instant)> = None;
    loop {
        let wish = if on.is_some() {
            switch.recv_timeout(CHECK)
        } else {
            switch.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let now = Instant::now();
        match wish {
            Ok(true) if on.is_none() => {
                if let Some(why) = forbidden(&state()) {
                    println!("not started: {why}");
                    reset_switch()?;
                } else {
                    send(true)?;
                    println!("started");
                    on = Some((now, now));
                }
            }
            Ok(false) if on.is_some() => {
                send(false)?;
                println!("switched off");
                on = None;
            }
            Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other("gsettings ended")),
            _ => {}
        }
        if let Some((since, seen)) = &mut on {
            let s = state();
            if s.receiver == Some(1) {
                *seen = now;
            }
            if let Some(why) = finished(&s, now - *since, now - *seen) {
                send(false)?;
                println!("ended: {why}");
                on = None;
                reset_switch()?;
            }
        }
    }
}

fn main() -> ExitCode {
    // `off` is for the service, after this program ended in whatever way.
    let result = if std::env::args().nth(1).as_deref() == Some("off") { send(false) } else { run() };
    if let Err(e) = result {
        eprintln!("failed: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    const FINE: State = State { capacity: Some(80), temperature: Some(300), charged: Some(0), sending: Some(1), receiver: Some(1) };
    const NOW: Duration = Duration::ZERO;

    #[test]
    fn goes_on_while_all_is_well() {
        assert_eq!(finished(&FINE, Duration::from_secs(5000), NOW), None);
        assert_eq!(finished(&State { capacity: Some(30), temperature: Some(430), ..FINE }, LONELY, NOW), None);
    }

    #[test]
    fn limits_end_it_and_prevent_the_start() {
        for s in [
            State { capacity: Some(29), ..FINE },
            State { temperature: Some(431), ..FINE },
            State { charged: Some(1), ..FINE },
            State { capacity: None, ..FINE },
            State { temperature: None, ..FINE },
            State { charged: None, ..FINE },
        ] {
            assert!(forbidden(&s).is_some() && finished(&s, NOW, NOW).is_some(), "{s:?}");
        }
    }

    #[test]
    fn ends_without_another_device_and_when_the_chip_stops() {
        assert!(finished(&FINE, LONELY, LONELY).is_some());
        let stopped = State { sending: Some(0), ..FINE };
        assert_eq!(finished(&stopped, NOW, NOW), None, "it may not have started yet");
        assert!(finished(&stopped, SETTLE, NOW).is_some());
    }

    #[test]
    fn reads_the_monitor() {
        assert_eq!(switched("reverse-charging: true"), Some(true));
        assert_eq!(switched("reverse-charging: false"), Some(false));
        assert_eq!(switched("other: true"), None);
    }
}
