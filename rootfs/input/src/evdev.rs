//! Input devices, kernel messages and the backlight: what all parts of this program need.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

const BACKLIGHT: &str = "/sys/class/backlight/panel0-backlight/brightness";

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;
pub const SYN_REPORT: u16 = 0;
pub const EVENT_SIZE: usize = size_of::<libc::input_event>();

/// Request number of an ioctl, as `_IOC` builds it on arm64 and x86. `dir`: 0 none, 1 write, 2 read.
pub const fn ioc(dir: u32, group: u8, nr: u32, size: usize) -> u32 {
    dir << 30 | (size as u32) << 16 | (group as u32) << 8 | nr
}

const UI_DEV_CREATE: u32 = ioc(0, b'U', 1, 0);
const UI_DEV_SETUP: u32 = ioc(1, b'U', 3, size_of::<libc::uinput_setup>());
const UI_ABS_SETUP: u32 = ioc(1, b'U', 4, size_of::<libc::uinput_abs_setup>());
const UI_SET_EVBIT: u32 = ioc(1, b'U', 100, 4);
const UI_SET_KEYBIT: u32 = ioc(1, b'U', 101, 4);
const UI_SET_PROPBIT: u32 = ioc(1, b'U', 110, 4);

/// Calls an ioctl with a pointer to `arg`.
pub fn ioctl<T>(f: &File, request: u32, arg: &mut T) -> io::Result<()> {
    // SAFETY: every caller passes the type whose size is encoded in the request.
    ok(unsafe { libc::ioctl(f.as_raw_fd(), request as _, arg as *mut T) })
}
/// Calls an ioctl that takes a number.
pub fn ioctl_value(f: &File, request: u32, value: libc::c_ulong) -> io::Result<()> {
    // SAFETY: these requests take no pointer.
    ok(unsafe { libc::ioctl(f.as_raw_fd(), request as _, value) })
}
pub fn ok(ret: libc::c_int) -> io::Result<()> {
    if ret < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub fn event(kind: u16, code: u16, value: i32) -> libc::input_event {
    // SAFETY: plain numbers. The kernel fills in the time.
    let mut e: libc::input_event = unsafe { zeroed() };
    (e.type_, e.code, e.value) = (kind, code, value);
    e
}

/// The bytes of an event, as devices read and write them.
pub fn bytes(e: &libc::input_event) -> &[u8] {
    // SAFETY: an initialised struct without padding.
    unsafe { std::slice::from_raw_parts((&raw const *e).cast(), EVENT_SIZE) }
}

/// The events in what was read from a device.
pub fn events(data: &[u8]) -> impl Iterator<Item = (u16, u16, i32)> + '_ {
    data.as_chunks::<EVENT_SIZE>().0.iter().map(|raw| {
        // SAFETY: EVENT_SIZE bytes, any value of which is a valid event.
        let e: libc::input_event = unsafe { raw.as_ptr().cast::<libc::input_event>().read_unaligned() };
        (e.type_, e.code, e.value)
    })
}

/// Waits until one of the files can be read.
pub fn wait(files: &[&File]) -> io::Result<Vec<bool>> {
    let mut list: Vec<_> = files.iter().map(|f| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
    loop {
        // SAFETY: `list` is a valid array of its length.
        if unsafe { libc::poll(list.as_mut_ptr(), list.len() as _, -1) } >= 0 {
            return Ok(list.iter().map(|p| p.revents != 0).collect());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// The device appears when Android's side has loaded its driver.
pub fn find(name: &str) -> String {
    find_with(name, |_| true)
}

/// For names that several devices have. `fits` gets the device's directory in sysfs.
pub fn find_with(name: &str, fits: impl Fn(&Path) -> bool) -> String {
    loop {
        for entry in fs::read_dir("/sys/class/input").into_iter().flatten().flatten() {
            let node = entry.file_name().to_string_lossy().into_owned();
            let found = fs::read_to_string(entry.path().join("device/name")).unwrap_or_default();
            if node.starts_with("event") && found.trim_end() == name && fits(&entry.path().join("device")) {
                return format!("/dev/input/{node}");
            }
        }
        sleep(Duration::from_secs(1));
    }
}

/// Socket with the kernel's device messages. Changing the backlight sends one.
pub fn uevents() -> io::Result<File> {
    // SAFETY: a new socket, owned by the returned file; the address outlives the call.
    unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_KOBJECT_UEVENT);
        ok(fd)?;
        let socket = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_nl = zeroed();
        addr.nl_family = libc::AF_NETLINK as _;
        addr.nl_groups = 1;
        ok(libc::bind(fd, (&raw const addr).cast(), size_of::<libc::sockaddr_nl>() as _))?;
        Ok(socket.into())
    }
}

pub fn screen_on() -> bool {
    fs::read_to_string(BACKLIGHT).is_ok_and(|v| v.trim() != "0")
}

/// Creates an input device with some keys and the given axes with their highest values.
pub fn virtual_device(name: &str, keys: &[u16], axes: &[(u16, i32)], property: Option<libc::c_ulong>) -> io::Result<File> {
    let out = OpenOptions::new().write(true).open("/dev/uinput")?;
    ioctl_value(&out, UI_SET_EVBIT, EV_KEY.into())?;
    for &key in keys {
        ioctl_value(&out, UI_SET_KEYBIT, key.into())?;
    }
    if let Some(property) = property {
        ioctl_value(&out, UI_SET_PROPBIT, property)?;
    }
    if !axes.is_empty() {
        ioctl_value(&out, UI_SET_EVBIT, EV_ABS.into())?;
    }
    for &(code, maximum) in axes {
        // SAFETY: plain numbers.
        let mut setup: libc::uinput_abs_setup = unsafe { zeroed() };
        setup.code = code;
        setup.absinfo.maximum = maximum;
        ioctl(&out, UI_ABS_SETUP, &mut setup)?;
    }
    // SAFETY: plain numbers.
    let mut setup: libc::uinput_setup = unsafe { zeroed() };
    setup.id.bustype = 0x06; // BUS_VIRTUAL
    for (to, from) in setup.name.iter_mut().zip(name.bytes()) {
        *to = from as _;
    }
    ioctl(&out, UI_DEV_SETUP, &mut setup)?;
    ioctl_value(&out, UI_DEV_CREATE, 0)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_numbers_match_the_kernel_headers() {
        assert_eq!(UI_DEV_CREATE, 0x5501);
        assert_eq!(UI_DEV_SETUP, 0x405c_5503);
        assert_eq!(UI_ABS_SETUP, 0x401c_5504);
        assert_eq!(UI_SET_PROPBIT, 0x4004_556e);
    }

    #[test]
    fn events_survive_the_way_through_bytes() {
        let data = [bytes(&event(EV_KEY, 5, 1)), bytes(&event(EV_SYN, SYN_REPORT, 0))].concat();
        assert_eq!(events(&data).collect::<Vec<_>>(), [(EV_KEY, 5, 1), (EV_SYN, SYN_REPORT, 0)]);
    }
}
