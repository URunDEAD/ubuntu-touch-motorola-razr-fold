//! Two gestures that Motorola's Android has as well: chopping the phone through the air twice switches the
//! torch, and laying it on its face makes it silent until it is picked up again.
//!
//! Runs in the user's session and only listens to the motion sensor while a switch on the gestures page is
//! on. With the display off, a chop can only switch the torch off: it might be a pocket.

mod chop;
mod dbus;
mod flip;

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use dbus::{number, Arg, Bus};

const SCHEMA: &str = "io.github.urundead.blanc.gestures";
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

    /// The next samples.
    fn next(&mut self) -> io::Result<Vec<Sample>> {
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

/// Time in seconds, acceleration along the long side and out of the display.
type Sample = (f64, f32, f32);

/// Takes all complete packets out of `data`: a count, then so many samples.
fn samples(data: &mut Vec<u8>) -> io::Result<Vec<Sample>> {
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
            let axis = |at: usize| f32::from_ne_bytes(s[at..at + 4].try_into().expect("4 bytes"));
            (time as f64 / 1e6, axis(12), axis(16))
        }));
        data.drain(..end);
    }
    Ok(out)
}

fn display_on() -> bool {
    let Ok(lights) = fs::read_dir("/sys/class/backlight") else { return false };
    lights.flatten().any(|l| fs::read_to_string(l.path().join("brightness")).is_ok_and(|b| b.trim() != "0"))
}

/// A switch in one of the menus at the top of the screen, so that these show the right state.
struct Menu {
    name: &'static str,
    action: &'static str,
}

const TORCH: Menu = Menu { name: "power", action: "flashlight" };
const SILENCE: Menu = Menu { name: "sound", action: "silent-mode" };

impl Menu {
    fn call(&self, method: &str, args: &[&str]) -> io::Result<String> {
        let (service, object) = (format!("org.ayatana.indicator.{}", self.name), format!("/org/ayatana/indicator/{}", self.name));
        let method = format!("org.gtk.Actions.{method}");
        let call = ["call", "--session", "--dest", &service, "--object-path", &object, "--method", &method, self.action];
        let out = Command::new("gdbus").args(call).args(args).output()?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into())
        } else {
            Err(io::Error::other(format!("the {} menu does not answer", self.name)))
        }
    }

    fn is_on(&self) -> io::Result<bool> {
        Ok(self.call("Describe", &[])?.contains("<true>"))
    }

    fn set(&self, on: bool) -> io::Result<()> {
        self.call("Activate", &[if on { "[<true>]" } else { "[<false>]" }, "{}"]).map(drop)
    }
}

fn chopped() -> io::Result<()> {
    let on = TORCH.is_on()?;
    if on || display_on() { TORCH.set(!on) } else { Ok(()) }
}

/// `ours`: the phone is silent because of this gesture, and not because the user wanted it anyway.
fn flipped(down: bool, ours: &mut bool) -> io::Result<()> {
    if down {
        if !SILENCE.is_on()? {
            SILENCE.set(true)?;
            *ours = true;
        }
    } else if std::mem::take(ours) {
        SILENCE.set(false)?;
    }
    Ok(())
}

/// Which gestures are on.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Wanted {
    chop: bool,
    flip: bool,
}

impl Wanted {
    /// Takes one line of `gsettings monitor`: "chop-for-torch: true".
    fn take(&mut self, line: &str) {
        match line.split_once(": ") {
            Some(("chop-for-torch", v)) => self.chop = v == "true",
            Some(("flip-to-silence", v)) => self.flip = v == "true",
            _ => {}
        }
    }
}

/// Follows the switches, starting with their present state.
fn switches() -> io::Result<Receiver<Wanted>> {
    let mut monitor = Command::new("gsettings").args(["monitor", SCHEMA]).stdout(Stdio::piped()).spawn()?;
    let lines = BufReader::new(monitor.stdout.take().expect("it is piped")).lines();
    let mut wanted = Wanted::default();
    for key in ["chop-for-torch", "flip-to-silence"] {
        let value = Command::new("gsettings").args(["get", SCHEMA, key]).output()?.stdout;
        wanted.take(&format!("{key}: {}", String::from_utf8_lossy(&value).trim()));
    }
    let (tell, listen) = mpsc::channel();
    let _ = tell.send(wanted);
    thread::spawn(move || {
        lines.map_while(Result::ok).try_for_each(|l| {
            wanted.take(&l);
            tell.send(wanted)
        })
    });
    Ok(listen)
}

fn run() -> io::Result<()> {
    let switches = switches()?;
    let ended = |_| io::Error::other("gsettings ended");
    let mut silent = false;
    loop {
        let mut wanted = switches.recv().map_err(ended)?;
        if wanted == Wanted::default() {
            continue;
        }
        let (mut motion, mut chop, mut flip) = (Motion::open()?, chop::Detector::default(), flip::Detector::default());
        println!("listening");
        while wanted != Wanted::default() {
            for (time, y, z) in motion.next()? {
                let done = [
                    if chop.take(time, y) && wanted.chop { chopped() } else { Ok(()) },
                    flip.take(time, z).filter(|_| wanted.flip).map_or(Ok(()), |down| flipped(down, &mut silent)),
                ];
                for e in done.into_iter().filter_map(Result::err) {
                    eprintln!("{e}");
                }
            }
            // Should the other side be gone, the next `recv` finds out.
            match switches.try_recv() {
                Ok(new) => wanted = new,
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
            if !wanted.flip {
                flipped(false, &mut silent)?;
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
        let sample = |time: u64, y: f32| [&time.to_ne_bytes()[..], &1f32.to_ne_bytes(), &y.to_ne_bytes(), &(-y).to_ne_bytes(), &[0; 4]].concat();
        let all = [&2u32.to_ne_bytes()[..], &sample(1_500_000, 7.0), &sample(1_510_000, 8.0), &1u32.to_ne_bytes(), &sample(1_520_000, 9.0)].concat();
        let (mut data, mut got) = (Vec::new(), Vec::new());
        for piece in all.chunks(9) {
            data.extend_from_slice(piece);
            got.extend(samples(&mut data).unwrap());
        }
        assert_eq!(got, [(1.5, 7.0, -7.0), (1.51, 8.0, -8.0), (1.52, 9.0, -9.0)]);
        assert!(data.is_empty());
        assert!(samples(&mut vec![255; 8]).is_err());
    }

    #[test]
    fn follows_both_switches() {
        let mut w = Wanted::default();
        for line in ["chop-for-torch: true", "flip-to-silence: true", "chop-for-torch: false", "other: true"] {
            w.take(line);
        }
        assert_eq!(w, Wanted { chop: false, flip: true });
    }
}
