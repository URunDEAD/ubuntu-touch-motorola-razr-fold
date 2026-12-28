//! Just enough D-Bus for method calls with strings and whole numbers. The sensor service ends a session when
//! the connection that asked for it closes, so a call through `gdbus` would not do.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;

pub enum Arg<'a> {
    Str(&'a str),
    I32(i32),
    I64(i64),
}

pub struct Bus {
    stream: BufReader<UnixStream>,
    serial: u32,
}

fn bad(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

fn align(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}

fn string(out: &mut Vec<u8>, s: &str) {
    align(out, 4);
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s.as_bytes());
    out.push(0);
}

fn signature(out: &mut Vec<u8>, s: &str) {
    out.push(s.len() as u8);
    out.extend(s.as_bytes());
    out.push(0);
}

fn message(serial: u32, to: &str, path: &str, interface: &str, member: &str, args: &[Arg]) -> Vec<u8> {
    let (mut body, mut types) = (Vec::new(), String::new());
    for a in args {
        match a {
            Arg::Str(s) => {
                types.push('s');
                string(&mut body, s);
            }
            Arg::I32(v) => {
                types.push('i');
                align(&mut body, 4);
                body.extend(v.to_le_bytes());
            }
            Arg::I64(v) => {
                types.push('x');
                align(&mut body, 8);
                body.extend(v.to_le_bytes());
            }
        }
    }
    // Little endian, method call, no flags, protocol 1.
    let mut out = vec![b'l', 1, 0, 1];
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(serial.to_le_bytes());
    out.extend([0; 4]);
    for (field, kind, value) in [(1, "o", path), (2, "s", interface), (3, "s", member), (6, "s", to), (8, "g", &types)] {
        if value.is_empty() {
            continue;
        }
        align(&mut out, 8);
        out.push(field);
        signature(&mut out, kind);
        if kind == "g" { signature(&mut out, value) } else { string(&mut out, value) }
    }
    let fields = out.len() as u32 - 16;
    out[12..16].copy_from_slice(&fields.to_le_bytes());
    align(&mut out, 8);
    out.extend(body);
    out
}

fn u32_at(data: &[u8], at: usize) -> io::Result<u32> {
    let raw = data.get(at..at + 4).ok_or_else(|| bad("short message"))?;
    Ok(u32::from_le_bytes(raw.try_into().expect("4 bytes")))
}

/// The number of the call that a message answers. `fields` starts at offset 16 of the message.
fn answers(fields: &[u8]) -> io::Result<Option<u32>> {
    let mut at = 0usize;
    while at < fields.len() {
        at = at.next_multiple_of(8);
        let Some(&[field, _, kind]) = fields.get(at..at + 3) else { break };
        at += 4;
        at = match kind {
            b'u' if field == 5 => return u32_at(fields, at).map(Some),
            b'u' => at + 4,
            b's' | b'o' => at + 4 + u32_at(fields, at)? as usize + 1,
            b'g' => at + 1 + *fields.get(at).ok_or_else(|| bad("short message"))? as usize + 1,
            _ => return Err(bad("unknown header field")),
        };
    }
    Ok(None)
}

impl Bus {
    pub fn system() -> io::Result<Self> {
        let mut stream = BufReader::new(UnixStream::connect("/run/dbus/system_bus_socket")?);
        // The bus takes the user from the socket.
        stream.get_mut().write_all(b"\0AUTH EXTERNAL\r\nDATA\r\n")?;
        let mut line = String::new();
        while !line.starts_with("OK") {
            line.clear();
            if stream.read_line(&mut line)? == 0 || line.starts_with("REJECTED") {
                return Err(bad("the bus refused the login"));
            }
        }
        stream.get_mut().write_all(b"BEGIN\r\n")?;
        let mut bus = Bus { stream, serial: 0 };
        bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", &[])?;
        Ok(bus)
    }

    /// Calls a method and gives the body of the answer.
    pub fn call(&mut self, to: &str, path: &str, interface: &str, member: &str, args: &[Arg]) -> io::Result<Vec<u8>> {
        self.serial += 1;
        self.stream.get_mut().write_all(&message(self.serial, to, path, interface, member, args))?;
        loop {
            let mut head = [0u8; 16];
            self.stream.read_exact(&mut head)?;
            if head[0] != b'l' {
                return Err(bad("a message in the other byte order"));
            }
            let (body, fields) = (u32_at(&head, 4)? as usize, u32_at(&head, 12)? as usize);
            if body.max(fields) > 1 << 20 {
                return Err(bad("a huge message"));
            }
            let mut rest = vec![0u8; fields.next_multiple_of(8) + body];
            self.stream.read_exact(&mut rest)?;
            if answers(&rest[..fields])? != Some(self.serial) {
                continue;
            }
            let body = rest.split_off(fields.next_multiple_of(8));
            return match head[1] {
                2 => Ok(body),
                _ => Err(bad(format!("{member}: {}", String::from_utf8_lossy(body.get(4..).unwrap_or_default()).trim_end_matches('\0')))),
            };
        }
    }
}

/// The whole number that an answer consists of.
pub fn number(body: &[u8]) -> io::Result<i32> {
    u32_at(body, 0).map(|v| v as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_has_the_layout_of_the_specification() {
        let m = message(7, "a.b", "/p", "i.f", "Do", &[Arg::Str("xy"), Arg::I64(-2)]);
        assert_eq!(m[..4], [b'l', 1, 0, 1]);
        assert_eq!((u32_at(&m, 4).unwrap(), u32_at(&m, 8).unwrap()), (16, 7));
        // "xy" takes 7 bytes, the number starts at 8.
        assert_eq!(m[m.len() - 16..], [2, 0, 0, 0, b'x', b'y', 0, 0, 254, 255, 255, 255, 255, 255, 255, 255]);
        assert_eq!(m.len() % 8, 0);
        assert_eq!(answers(&m[16..16 + u32_at(&m, 12).unwrap() as usize]).unwrap(), None);
    }

    #[test]
    fn finds_the_call_that_is_answered() {
        // As the bus sends it: destination ":1.5", then the serial.
        let mut fields = vec![6, 1, b's', 0];
        string(&mut fields, ":1.5");
        align(&mut fields, 8);
        fields.extend([5, 1, b'u', 0, 9, 0, 0, 0]);
        assert_eq!(answers(&fields).unwrap(), Some(9));
        assert!(answers(&[5, 1, b'u', 0, 9]).is_err());
    }
}
