//! Pen pressure for Mir.
//!
//! Mir asks libinput for a touch's size, angle and pressure through four functions that only Ubuntu's
//! old libinput had. Today's lacks them, so Mir takes fixed values. Mir looks the functions up by name
//! among all libraries, so the ones here are found. It uses them only if all four exist.
//!
//! Fingers keep Mir's fixed values. For the pen, `blanc-input` puts the pressure on its touchscreens
//! `blanc-pen` and `blanc-pen1`. libinput drops that axis, so it is read from the device itself.

use core::ffi::{c_char, c_int, c_ulong, c_void, CStr};
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, Ordering};

use crate::{close, dlopen, dlsym, ioctl, open, O_CLOEXEC, O_RDONLY, RTLD_LAZY, RTLD_NOLOAD};

/// What Mir assumes when nobody knows better.
const MAJOR: f64 = 8.0;
const MINOR: f64 = 6.0;
const ORIENTATION: f64 = 0.0;
const PRESSURE: f64 = 0.8;
/// The shell and then the app's Qt plugin each divide by this. Apps should see 1 at full pressure.
const QT_MAX: f64 = 1.28;

/// Inner display, cover display.
const PENS: [&CStr; 2] = [c"blanc-pen", c"blanc-pen1"];
const EVIOCGABS_PRESSURE: c_ulong = 2 << 30 | 24 << 16 | (b'E' as c_ulong) << 8 | (0x40 + 0x18);

type Pointer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type Text = unsafe extern "C" fn(*mut c_void) -> *const c_char;

/// libinput's functions, looked up once. Mir reads input on a single thread.
static BASE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static DEVICE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static NAME: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static SYSNAME: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
/// The open pen device and its number in `/dev/input/eventN`.
static FD: AtomicI32 = AtomicI32::new(-1);
static NUMBER: AtomicU32 = AtomicU32::new(u32::MAX);

unsafe fn find() -> bool {
    if !SYSNAME.load(Ordering::Acquire).is_null() {
        return true;
    }
    // Mir may have loaded it privately.
    let lib = dlopen(c"libinput.so.10".as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
    if lib.is_null() {
        return false;
    }
    // SYSNAME comes last, because it stands for all of them above.
    for (to, name) in [
        (&BASE, c"libinput_event_touch_get_base_event"),
        (&DEVICE, c"libinput_event_get_device"),
        (&NAME, c"libinput_device_get_name"),
        (&SYSNAME, c"libinput_device_get_sysname"),
    ] {
        let f = dlsym(lib, name.as_ptr());
        if f.is_null() {
            return false;
        }
        to.store(f, Ordering::Release);
    }
    true
}

/// The N of `eventN`.
fn number(sysname: &[u8]) -> Option<u32> {
    let digits = sysname.strip_prefix(b"event")?;
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    digits.iter().try_fold(0, |n, d| d.is_ascii_digit().then(|| n * 10 + u32::from(d - b'0')))
}

unsafe fn device(sysname: &[u8]) -> Option<c_int> {
    let n = number(sysname)?;
    let old = FD.load(Ordering::Acquire);
    if old >= 0 && NUMBER.load(Ordering::Acquire) == n {
        return Some(old);
    }
    let mut path = *b"/dev/input/\0\0\0\0\0\0\0\0\0\0";
    path[11..11 + sysname.len()].copy_from_slice(sysname);
    let fd = open(path.as_ptr().cast(), O_RDONLY | O_CLOEXEC);
    if fd < 0 {
        return None;
    }
    FD.store(fd, Ordering::Release);
    NUMBER.store(n, Ordering::Release);
    if old >= 0 {
        close(old);
    }
    Some(fd)
}

unsafe fn pen_pressure(touch: *mut c_void) -> Option<f64> {
    if touch.is_null() || !find() {
        return None;
    }
    let pointer = |f: &AtomicPtr<c_void>| core::mem::transmute::<*mut c_void, Pointer>(f.load(Ordering::Acquire));
    let text = |f: &AtomicPtr<c_void>| core::mem::transmute::<*mut c_void, Text>(f.load(Ordering::Acquire));
    let dev = pointer(&DEVICE)(pointer(&BASE)(touch));
    let name = text(&NAME)(dev);
    if name.is_null() || !PENS.contains(&CStr::from_ptr(name)) {
        return None;
    }
    let sysname = text(&SYSNAME)(dev);
    if sysname.is_null() {
        return None;
    }
    let fd = device(CStr::from_ptr(sysname).to_bytes())?;
    // struct input_absinfo: value, minimum, maximum, fuzz, flat, resolution
    let mut info = [0i32; 6];
    if ioctl(fd, EVIOCGABS_PRESSURE, info.as_mut_ptr()) < 0 {
        // The pen helper was restarted: its device is a new one next time.
        FD.store(-1, Ordering::Release);
        close(fd);
        return None;
    }
    let [value, _, maximum, ..] = info;
    (maximum > 0).then(|| f64::from(value.clamp(0, maximum)) / f64::from(maximum) * QT_MAX * QT_MAX)
}

/// # Safety
/// Called by Mir with a valid touch event, like the three below.
#[no_mangle]
pub unsafe extern "C" fn libinput_event_touch_get_pressure(touch: *mut c_void) -> f64 {
    pen_pressure(touch).unwrap_or(PRESSURE)
}

/// # Safety
/// See above.
#[no_mangle]
pub unsafe extern "C" fn libinput_event_touch_get_major_transformed(_: *mut c_void, _: u32, _: u32) -> f64 {
    MAJOR
}

/// # Safety
/// See above.
#[no_mangle]
pub unsafe extern "C" fn libinput_event_touch_get_minor_transformed(_: *mut c_void, _: u32, _: u32) -> f64 {
    MINOR
}

/// # Safety
/// See above.
#[no_mangle]
pub unsafe extern "C" fn libinput_event_touch_get_orientation(_: *mut c_void) -> f64 {
    ORIENTATION
}
