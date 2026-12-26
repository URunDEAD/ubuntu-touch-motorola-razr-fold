//! Switches the torch when the phone is chopped through the air twice, as Motorola's Android does.
//!
//! Runs in the user's session and only listens to the motion sensor while the switch on the gestures page
//! is on. With the display off, a chop can only switch the torch off: it might be a pocket.

mod dbus;
mod detector;

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use dbus::{number, Arg, Bus};
use detector::Detector;

const SCHEMA: &str = "io.github.urundead.blanc.gestures";
const KEY: &str = "chop-for-torch";
const SENSORS: &str = "com.nokia.SensorService";
const SENSOR: &str = "accelerometersensor";
/// Milliseconds between two samples.
const INTERVAL: i32 = 10;
/// A time in microseconds, three `float`s, and four unused bytes.
const SAMPLE: usize = 24;

struct Motion {
    /// The session ends when this closes.
    _bus: Bus,
    stream: UnixStream,
    data: Vec<u8>,
}

impl Motion {
    fn open() -> io::Result<Self> {
        let mut bus = Bus::system()?;
        let manager = ("/SensorManager", "local.SensorManager");
        bus.call(SENSORS, manager.0, manager.1, "loadPlugin", &[Arg::Str(SENSOR)])?;
        let pid = i64::from(std::process::id());
        let session = number(&bus.call(SENSORS, manager.0, manager.1, "requestSensor", &[Arg::Str(SENSOR), Arg::I64(pid)])?)?;
        if session < 0 {
            return Err(io::Error::other("the sensor service gave no session"));
        }
        let mut stream = UnixStream::connect("/run/sensord.sock")?;
        stream.write_all(&session.to_ne_bytes())?;
        stream.read_exact(&mut [0])?;
        let sensor = (format!("/SensorManager/{SENSOR}"), "local.AccelerometerSensor");
        bus.call(SENSORS, &sensor.0, sensor.1, "setInterval", &[Arg::I32(session), Arg::I32(INTERVAL)])?;
        bus.call(SENSORS, &sensor.0, sensor.1, "start", &[Arg::I32(session)])?;
        // The service sends nothing while the phone sleeps. The switch must be looked at all the same.
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        Ok(Motion { _bus: bus, stream, data: Vec::new() })
    }

    /// The next samples: time in seconds, acceleration along the long side.
    fn next(&mut self) -> io::Result<Vec<(f64, f32)>> {
        let mut buffer = [0u8; 4096];
        match self.stream.read(&mut buffer) {
            Ok(0) => return Err(io::Error::other("the sensor service ended")),
            Ok(n) => self.data.extend_from_slice(&buffer[..n]),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
        samples(&mut self.data)
    }
}

/// Takes all complete packets out of `data`: a count, then so many samples.
fn samples(data: &mut Vec<u8>) -> io::Result<Vec<(f64, f32)>> {
    let mut out = Vec::new();
    while let Some(count) = data.first_chunk().map(|c| u32::from_ne_bytes(*c) as usize) {
        if count > 1000 {
            return Err(io::Error::other("the sensor service sent something else"));
        }
        let end = 4 + count * SAMPLE;
        if data.len() < end {
            break;
        }
        out.extend(data[4..end].as_chunks::<SAMPLE>().0.iter().map(|s| {
            let time = u64::from_ne_bytes(s[..8].try_into().expect("8 bytes"));
            (time as f64 / 1e6, f32::from_ne_bytes(s[12..16].try_into().expect("4 bytes")))
        }));
        data.drain(..end);
    }
    Ok(out)
}

fn display_on() -> bool {
    let Ok(lights) = fs::read_dir("/sys/class/backlight") else { return false };
    lights.flatten().any(|l| fs::read_to_string(l.path().join("brightness")).is_ok_and(|b| b.trim() != "0"))
}

/// Uses the switch of the battery menu, so that it shows the right state.
fn torch(method: &str, args: &[&str]) -> io::Result<String> {
    let object = "/org/ayatana/indicator/power";
    let call = ["call", "--session", "--dest", "org.ayatana.indicator.power", "--object-path", object, "--method"];
    let out = Command::new("gdbus").args(call).arg(format!("org.gtk.Actions.{method}")).arg("flashlight").args(args).output()?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into()) } else { Err(io::Error::other("the battery menu does not answer")) }
}

fn chopped() -> io::Result<()> {
    let on = torch("Describe", &[])?.contains("<true>");
    if on || display_on() {
        torch("Activate", &[if on { "[<false>]" } else { "[<true>]" }, "{}"])?;
    }
    Ok(())
}

/// Follows the switch, starting with its present state.
fn switch() -> io::Result<Receiver<bool>> {
    let mut monitor = Command::new("gsettings").args(["monitor", SCHEMA, KEY]).stdout(Stdio::piped()).spawn()?;
    let lines = BufReader::new(monitor.stdout.take().expect("it is piped")).lines();
    let now = Command::new("gsettings").args(["get", SCHEMA, KEY]).output()?;
    let (tell, listen) = mpsc::channel();
    let _ = tell.send(now.stdout.starts_with(b"true"));
    thread::spawn(move || lines.map_while(Result::ok).try_for_each(|l| tell.send(l.ends_with(" true"))));
    Ok(listen)
}

fn run() -> io::Result<()> {
    let switch = switch()?;
    let ended = |_| io::Error::other("gsettings ended");
    loop {
        while !switch.recv().map_err(ended)? {}
        let (mut motion, mut detector) = (Motion::open()?, Detector::default());
        println!("listening");
        // Off, or the other side is gone, which the next `recv` finds out.
        while !matches!(switch.try_recv(), Ok(false) | Err(mpsc::TryRecvError::Disconnected)) {
            for (time, y) in motion.next()? {
                if detector.take(time, y) {
                    if let Err(e) = chopped() {
                        eprintln!("torch: {e}");
                    }
                }
            }
        }
        println!("stopped");
    }
}

fn main() -> ExitCode {
    let Err(e) = run() else { return ExitCode::SUCCESS };
    eprintln!("failed: {e}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_may_arrive_in_pieces() {
        let sample = |time: u64, y: f32| [&time.to_ne_bytes()[..], &1f32.to_ne_bytes(), &y.to_ne_bytes(), &[0; 8]].concat();
        let all = [&2u32.to_ne_bytes()[..], &sample(1_500_000, 7.0), &sample(1_510_000, 8.0), &1u32.to_ne_bytes(), &sample(1_520_000, 9.0)].concat();
        let (mut data, mut got) = (Vec::new(), Vec::new());
        for piece in all.chunks(9) {
            data.extend_from_slice(piece);
            got.extend(samples(&mut data).unwrap());
        }
        assert_eq!(got, [(1.5, 7.0), (1.51, 8.0), (1.52, 9.0)]);
        assert!(data.is_empty());
        assert!(samples(&mut vec![255; 8]).is_err());
    }
}
