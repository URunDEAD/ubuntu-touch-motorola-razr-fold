//! Preloaded into lomiri-system-compositor on the Motorola Razr Fold.
//!
//! The vendor composer announces the cover display from inside `registerCallback`, on the calling
//! thread and with that display's lock held. Mir and libhybris answer at once by asking for the
//! display's configurations, which needs the same lock, so both sides wait forever. Android's
//! SurfaceFlinger only queues the announcement. So Mir hears of the inner display only.
//!
//! The bootloader leaves the cover display running. With nobody in charge of it, it would stay on,
//! and the display driver would refuse every suspend. So it is switched off here, on a separate thread,
//! because the announcement may come during or after the registration.
//!
//! That thread then watches the hinge. When the phone is folded, it announces the cover display to
//! Mir as the primary display, and when it is unfolded, the inner one. The patched Android platform
//! of Mir (`rootfs/patches/mir-android2-panel-switch.patch`) moves the picture over. Mir's size, and
//! with it the shell's, changes; the apps keep running.
//!
//! Mir switches a display on when it is announced. So while the screen is off, the change waits until
//! the screen is switched on; otherwise a folded phone in a pocket would light its cover display.
//!
//! A monitor on the USB port is announced to Mir as its external display, from the same thread and for
//! the same reason. Mir knows one such display, so a second monitor stays dark. The composer announces a
//! monitor only when the next picture comes, and an idle shell draws none. So when the kernel reports a
//! change of displays, Mir shows its last picture again a few times.
//!
//! It also tells Mir how hard the pen is pressed, see `pen.rs`.
#![no_std]

mod pen;

use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU64, Ordering};

/// Width and height of the cover display. The composer's numbers do not say which display is which.
const COVER_SIZE: (i32, i32) = (1080, 2520);

/// The composer's id for the inner display.
const INNER: u64 = 0;
const NONE: u64 = u64::MAX;
const POWER_OFF: c_int = 0;
const POWER_ON: c_int = 2;

type OnHotplug = unsafe extern "C" fn(*mut Listener, i32, u64, bool, bool);
type Register = unsafe extern "C" fn(*mut c_void, *mut Listener, c_int);
type DeviceOnHotplug = unsafe extern "C" fn(*mut c_void, u64, bool);
type GetDisplay = unsafe extern "C" fn(*mut c_void, u64) -> *mut c_void;
type SetPowerMode = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Validate = unsafe extern "C" fn(*mut c_void, *mut u32, *mut u32) -> c_int;
type AcceptChanges = unsafe extern "C" fn(*mut c_void) -> c_int;
type Present = unsafe extern "C" fn(*mut c_void, *mut i32) -> c_int;
type ActiveConfig = unsafe extern "C" fn(*mut c_void) -> *const DisplayConfig;
type CreateLayer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type DestroyLayer = unsafe extern "C" fn(*mut c_void, *mut c_void);
type SetInt = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
/// `hwc_color_t` by value: four bytes in the order r, g, b, a.
type SetColor = unsafe extern "C" fn(*mut c_void, u32) -> c_int;
type SetAlpha = unsafe extern "C" fn(*mut c_void, f32) -> c_int;
type SetRect = unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32) -> c_int;

/// The start of `HWC2DisplayConfig`.
#[repr(C)]
struct DisplayConfig {
    id: u32,
    display: u64,
    width: i32,
    height: i32,
}
const SOLID_COLOR: c_int = 3;
const BLEND_NONE: c_int = 1;
const OPAQUE_BLACK: u32 = 0xff00_0000;

/// `HWC2EventListener` from libhybris' hwc2_compatibility_layer.h.
#[repr(C)]
pub struct Listener {
    on_vsync: *mut c_void,
    on_hotplug: OnHotplug,
    on_refresh: *mut c_void,
}

extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
    fn abort() -> !;
    fn usleep(us: u32) -> c_int;
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn read(fd: c_int, buffer: *mut u8, size: usize) -> isize;
    fn write(fd: c_int, buffer: *const u8, size: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn eventfd(initial: u32, flags: c_int) -> c_int;
    fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
    fn bind(fd: c_int, address: *const c_void, length: u32) -> c_int;
    fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    fn free(p: *mut c_void);
    fn poll(fds: *mut PollFd, count: c_ulong, timeout_ms: c_int) -> c_int;
    fn pthread_create(t: *mut usize, attr: *const c_void, f: extern "C" fn(*mut c_void) -> *mut c_void, arg: *mut c_void) -> c_int;
    fn pthread_detach(t: usize) -> c_int;
}
/// `struct pollfd`
#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}
const POLLIN: i16 = 1;
const EFD_NONBLOCK: c_int = 0o4000;
const RTLD_LAZY: c_int = 1;
const RTLD_NOLOAD: c_int = 4;

static MIR_ON_HOTPLUG: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static DEVICE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
/// The cover display, once it has been announced.
static COVER: AtomicU64 = AtomicU64::new(NONE);
/// The monitor that Mir knows about.
static MONITOR: AtomicU64 = AtomicU64::new(NONE);
/// Where the composer's announcements wait for the display thread, and whether that thread runs.
static NEWS: AtomicI32 = AtomicI32::new(-1);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Taken while the displays change, see `one_at_a_time`.
static CHANGING: AtomicBool = AtomicBool::new(false);
/// Which of the phone's own displays Mir uses.
static SHOWN: AtomicU64 = AtomicU64::new(INNER);
/// Whether Mir has its display switched on, and an eventfd that tells the hinge thread about it.
static SCREEN_ON: AtomicBool = AtomicBool::new(false);
static TURNED_ON: AtomicI32 = AtomicI32::new(-1);
static LISTENER: AtomicPtr<Listener> = AtomicPtr::new(core::ptr::null_mut());

unsafe extern "C" fn on_hotplug(l: *mut Listener, seq: i32, display: u64, connected: bool, primary: bool) {
    let mir = MIR_ON_HOTPLUG.load(Ordering::Acquire);
    if mir.is_null() {
        return;
    }
    if display == INNER {
        // It is built in. The composer reports a trouble as a disconnection too, and Mir would end over it.
        if !connected {
            return;
        }
        core::mem::transmute::<*mut c_void, OnHotplug>(mir)(l, seq, display, connected, primary);
        return;
    }
    if !STARTED.swap(true, Ordering::AcqRel) {
        let mut ends = [-1; 2];
        if pipe2(ends.as_mut_ptr(), O_CLOEXEC) != 0 || !spawn(display_thread, ends[0] as usize as *mut c_void) {
            return;
        }
        NEWS.store(ends[1], Ordering::Release);
    }
    let news = Announcement { display, connected: connected.into() };
    // Whole announcements only: a pipe never splits writes this small.
    write(NEWS.load(Ordering::Acquire), (&raw const news).cast(), size_of::<Announcement>());
}

#[repr(C)]
struct Announcement {
    display: u64,
    connected: u64,
}

unsafe fn spawn(f: extern "C" fn(*mut c_void) -> *mut c_void, arg: *mut c_void) -> bool {
    let mut t = 0;
    pthread_create(&mut t, core::ptr::null(), f, arg) == 0 && pthread_detach(t) == 0
}

/// Handles the displays other than the inner one, in the order in which they come and go.
extern "C" fn display_thread(news: *mut c_void) -> *mut c_void {
    unsafe {
        // Let the first announcement return and Mir finish its own setup.
        usleep(2_000_000);
        let lib = dlopen(c"libhwc2.so.1".as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
        let device = DEVICE.load(Ordering::Acquire);
        if lib.is_null() || device.is_null() {
            return core::ptr::null_mut();
        }
        spawn(picture_thread, core::ptr::null_mut());
        loop {
            let mut a = Announcement { display: NONE, connected: 0 };
            if read(news as usize as c_int, (&raw mut a).cast(), size_of::<Announcement>()) != size_of::<Announcement>() as isize {
                continue;
            }
            // The composer's locks around this announcement.
            usleep(100_000);
            handle(lib, device, a.display, a.connected != 0);
        }
    }
}

#[repr(C)]
struct NetlinkAddress {
    family: u16,
    pad: u16,
    pid: u32,
    groups: u32,
}
const AF_NETLINK: c_int = 16;
const SOCK_RAW_CLOEXEC: c_int = 3 | O_CLOEXEC;
const KOBJECT_UEVENT: c_int = 15;

/// Gives the composer the pictures it waits for before it announces a monitor.
extern "C" fn picture_thread(_: *mut c_void) -> *mut c_void {
    unsafe {
        let messages = socket(AF_NETLINK, SOCK_RAW_CLOEXEC, KOBJECT_UEVENT);
        let address = NetlinkAddress { family: AF_NETLINK as u16, pad: 0, pid: 0, groups: 1 };
        if messages < 0 || bind(messages, (&raw const address).cast(), size_of::<NetlinkAddress>() as u32) != 0 {
            return core::ptr::null_mut();
        }
        let mut left = PICTURES; // for a monitor that was there first
        let mut buffer = [0u8; 4096];
        loop {
            let mut wait = PollFd { fd: messages, events: POLLIN, revents: 0 };
            let ready = poll(&mut wait, 1, if left > 0 { 0 } else { -1 });
            if ready > 0 {
                let n = read(messages, buffer.as_mut_ptr().cast(), buffer.len());
                // Lost messages count too.
                if n < 0 || display_changed(&buffer[..n as usize]) {
                    left = PICTURES;
                }
            } else if ready == 0 {
                left -= 1;
                usleep(1_000_000);
                if SCREEN_ON.load(Ordering::Acquire) {
                    one_at_a_time(|| announce(SHOWN.load(Ordering::Acquire), true, true));
                }
            }
        }
    }
}

/// How many pictures to repeat, one per second. The composer waits up to 5 seconds for one.
const PICTURES: u32 = 8;

/// Whether this kernel message is about a monitor that came or went.
fn display_changed(message: &[u8]) -> bool {
    let has = |text: &[u8]| message.split(|&b| b == 0).any(|line| line == text);
    has(b"SUBSYSTEM=drm") && has(b"ACTION=change")
}

unsafe fn handle(lib: *mut c_void, device: *mut c_void, display: u64, connected: bool) {
    let (cover, monitor) = (COVER.load(Ordering::Acquire), MONITOR.load(Ordering::Acquire));
    if display == cover {
        return;
    }
    if !connected {
        if display == monitor {
            tell_mir(display, false, false);
            MONITOR.store(NONE, Ordering::Release);
        }
        return;
    }
    if display == monitor {
        return;
    }
    let size = one_at_a_time(|| size_of_display(lib, device, display));
    if cover == NONE && size == Some(COVER_SIZE) {
        COVER.store(display, Ordering::Release);
        spawn(cover_thread, core::ptr::null_mut());
    } else if monitor == NONE && size.is_some() {
        MONITOR.store(display, Ordering::Release);
        tell_mir(display, true, false);
    }
}

/// Runs `f` while no other thread here changes displays. libhwc2's list of them has no lock.
unsafe fn one_at_a_time<T>(f: impl FnOnce() -> T) -> T {
    while CHANGING.swap(true, Ordering::AcqRel) {
        usleep(50_000);
    }
    let result = f();
    CHANGING.store(false, Ordering::Release);
    result
}

/// Announces a change to Mir. A change that arrives while the shell still applies the last one can fail,
/// and Mir then ignores all later ones, so this returns only when that should be over.
unsafe fn tell_mir(display: u64, connected: bool, primary: bool) {
    one_at_a_time(|| {
        announce(display, connected, primary);
        usleep(SETTLE_US);
    });
}

/// Announcing the display in use once more makes Mir show its last picture again.
unsafe fn announce(display: u64, connected: bool, primary: bool) {
    let mir = core::mem::transmute::<*mut c_void, OnHotplug>(MIR_ON_HOTPLUG.load(Ordering::Acquire));
    mir(LISTENER.load(Ordering::Acquire), 0, display, connected, primary);
}

/// The size of a display that nobody has used yet.
unsafe fn size_of_display(lib: *mut c_void, device: *mut c_void, display: u64) -> Option<(i32, i32)> {
    let f = |name: &core::ffi::CStr| Some(dlsym(lib, name.as_ptr())).filter(|f| !f.is_null());
    let on_hotplug = core::mem::transmute::<*mut c_void, DeviceOnHotplug>(f(c"hwc2_compat_device_on_hotplug")?);
    let get_display = core::mem::transmute::<*mut c_void, GetDisplay>(f(c"hwc2_compat_device_get_display_by_id")?);
    on_hotplug(device, display, true);
    let d = get_display(device, display);
    if d.is_null() {
        return None;
    }
    let size = active_config(lib, d).map(|c| (c.width, c.height));
    // Only the handle; the display itself stays with libhwc2.
    free(d);
    size
}

unsafe fn active_config(lib: *mut c_void, d: *mut c_void) -> Option<DisplayConfig> {
    let get = dlsym(lib, c"hwc2_compat_display_get_active_config".as_ptr());
    if get.is_null() {
        return None;
    }
    let c = core::mem::transmute::<*mut c_void, ActiveConfig>(get)(d);
    if c.is_null() {
        return None;
    }
    let config = c.read();
    free(c.cast_mut().cast());
    Some(config)
}

extern "C" fn cover_thread(_: *mut c_void) -> *mut c_void {
    unsafe {
        let lib = dlopen(c"libhwc2.so.1".as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
        let cover = COVER.load(Ordering::Acquire);
        one_at_a_time(|| switch_off(lib, DEVICE.load(Ordering::Acquire), cover));
        follow_hinge(cover);
    }
    core::ptr::null_mut()
}

/// The sensor driver creates this switch a while after the start. Closed is 1.
const HINGE: &[u8] = b"MotFlip_LID\0";
const SETTLE_US: u32 = 1_500_000;
const EVIOCGNAME: c_ulong = 2 << 30 | 64 << 16 | (b'E' as c_ulong) << 8 | 0x06;
const EVIOCGSW: c_ulong = 2 << 30 | 8 << 16 | (b'E' as c_ulong) << 8 | 0x1b;
const O_RDONLY: c_int = 0;
const O_CLOEXEC: c_int = 0o2000000;

/// Opens the hinge switch, or returns -1.
unsafe fn open_hinge() -> c_int {
    let mut path = *b"/dev/input/event00\0";
    for n in 0..100u8 {
        if n < 10 {
            path[16..18].copy_from_slice(&[b'0' + n, 0]);
        } else {
            path[16..18].copy_from_slice(&[b'0' + n / 10, b'0' + n % 10]);
        }
        let fd = open(path.as_ptr().cast(), O_RDONLY | O_CLOEXEC);
        if fd < 0 {
            continue;
        }
        let mut name = [0u8; 64];
        if ioctl(fd, EVIOCGNAME, name.as_mut_ptr()) >= 0 && name.starts_with(HINGE) {
            return fd;
        }
        close(fd);
    }
    -1
}

/// Tells Mir which display to use, now and each time the phone is folded or unfolded. Does not return.
unsafe fn follow_hinge(cover: u64) {
    let turned_on = eventfd(0, EFD_NONBLOCK | O_CLOEXEC);
    TURNED_ON.store(turned_on, Ordering::Release);
    loop {
        let fd = open_hinge();
        loop {
            if fd < 0 {
                break;
            }
            let mut switches = [0u8; 8];
            if ioctl(fd, EVIOCGSW, switches.as_mut_ptr()) < 0 {
                break;
            }
            let wanted = if switches[0] & 1 == 1 { cover } else { INNER };
            if wanted != SHOWN.load(Ordering::Acquire) && SCREEN_ON.load(Ordering::Acquire) {
                SHOWN.store(wanted, Ordering::Release);
                tell_mir(wanted, true, true);
                continue;
            }
            let mut wait = [fd, turned_on].map(|fd| PollFd { fd, events: POLLIN, revents: 0 });
            if poll(wait.as_mut_ptr(), wait.len() as c_ulong, -1) < 0 {
                continue;
            }
            let mut events = [0u8; 24 * 16];
            if wait[1].revents != 0 {
                read(turned_on, events.as_mut_ptr(), 8);
            }
            if wait[0].revents != 0 && read(fd, events.as_mut_ptr(), events.len()) <= 0 {
                break;
            }
            // The switch may bounce, and the state is read again above.
            usleep(100_000);
        }
        if fd >= 0 {
            close(fd);
        }
        usleep(1_000_000);
    }
}

/// Looks up a function in `lib`, or returns from the caller.
macro_rules! get {
    ($lib:expr, $name:literal, $ty:ty) => {{
        let f = dlsym($lib, $name.as_ptr());
        if f.is_null() {
            return;
        }
        core::mem::transmute::<*mut c_void, $ty>(f)
    }};
}

unsafe fn switch_off(lib: *mut c_void, device: *mut c_void, display: u64) {
    let on_hotplug = get!(lib, c"hwc2_compat_device_on_hotplug", DeviceOnHotplug);
    let get_display = get!(lib, c"hwc2_compat_device_get_display_by_id", GetDisplay);
    let power = get!(lib, c"hwc2_compat_display_set_power_mode", SetPowerMode);
    let create_layer = get!(lib, c"hwc2_compat_display_create_layer", CreateLayer);
    let destroy_layer = get!(lib, c"hwc2_compat_display_destroy_layer", DestroyLayer);
    on_hotplug(device, display, true);
    let d = get_display(device, display);
    if d.is_null() {
        return;
    }
    // The composer thinks the display is off already and would ignore a plain "off". "On" only takes
    // effect when something is drawn, so draw one black frame.
    power(d, POWER_ON);
    let layer = create_layer(d);
    if !layer.is_null() {
        draw_black(lib, d, layer);
    }
    usleep(200_000);
    power(d, POWER_OFF);
    // Mir draws on this display once the phone is folded, and must find it empty.
    if !layer.is_null() {
        destroy_layer(d, layer);
    }
}

unsafe fn draw_black(lib: *mut c_void, d: *mut c_void, layer: *mut c_void) {
    let set_type = get!(lib, c"hwc2_compat_layer_set_composition_type", SetInt);
    let set_blend = get!(lib, c"hwc2_compat_layer_set_blend_mode", SetInt);
    let set_color = get!(lib, c"hwc2_compat_layer_set_color", SetColor);
    let set_alpha = get!(lib, c"hwc2_compat_layer_set_plane_alpha", SetAlpha);
    let set_frame = get!(lib, c"hwc2_compat_layer_set_display_frame", SetRect);
    let set_visible = get!(lib, c"hwc2_compat_layer_set_visible_region", SetRect);
    let validate = get!(lib, c"hwc2_compat_display_validate", Validate);
    let accept = get!(lib, c"hwc2_compat_display_accept_changes", AcceptChanges);
    let present = get!(lib, c"hwc2_compat_display_present", Present);

    let Some(DisplayConfig { width: w, height: h, .. }) = active_config(lib, d) else { return };
    set_type(layer, SOLID_COLOR);
    set_blend(layer, BLEND_NONE);
    set_color(layer, OPAQUE_BLACK);
    set_alpha(layer, 1.0);
    set_frame(layer, 0, 0, w, h);
    set_visible(layer, 0, 0, w, h);

    let (mut types, mut requests, mut fence) = (0, 0, -1);
    validate(d, &mut types, &mut requests);
    accept(d);
    present(d, &mut fence);
    if fence >= 0 {
        close(fence);
    }
}

/// Replaces libhybris' function of this name, swaps the hotplug handler, and calls the original.
///
/// # Safety
/// Same contract as the original. The listener must be writable; Mir's is a plain static.
#[no_mangle]
pub unsafe extern "C" fn hwc2_compat_device_register_callback(device: *mut c_void, l: *mut Listener, seq: c_int) {
    // Mir loads libhwc2 privately, so RTLD_NEXT would not find it.
    let lib = dlopen(c"libhwc2.so.1".as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
    let real = dlsym(lib, c"hwc2_compat_device_register_callback".as_ptr());
    if lib.is_null() || real.is_null() {
        abort();
    }
    // Mir passes the same static each time; do not save our own handler as Mir's.
    if (*l).on_hotplug as usize != on_hotplug as OnHotplug as usize {
        MIR_ON_HOTPLUG.store((*l).on_hotplug as *mut c_void, Ordering::Release);
        (*l).on_hotplug = on_hotplug;
    }
    LISTENER.store(l, Ordering::Release);
    DEVICE.store(device, Ordering::Release);
    core::mem::transmute::<*mut c_void, Register>(real)(device, l, seq);
}

/// Replaces libhybris' function of this name to learn when Mir switches its display on or off.
///
/// # Safety
/// Same contract as the original.
#[no_mangle]
pub unsafe extern "C" fn hwc2_compat_display_set_power_mode(display: *mut c_void, mode: c_int) -> c_int {
    let lib = dlopen(c"libhwc2.so.1".as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
    let real = dlsym(lib, c"hwc2_compat_display_set_power_mode".as_ptr());
    if lib.is_null() || real.is_null() {
        abort();
    }
    let result = core::mem::transmute::<*mut c_void, SetPowerMode>(real)(display, mode);
    let monitor = MONITOR.load(Ordering::Acquire);
    // A monitor that was just pulled has no size any more. The phone's own displays always have one.
    if monitor != NONE && active_config(lib, display).is_none_or(|c| c.display == monitor) {
        return result;
    }
    let on = mode != POWER_OFF;
    if SCREEN_ON.swap(on, Ordering::AcqRel) != on && on {
        // Fails harmlessly before the hinge thread runs; it looks at SCREEN_ON first.
        write(TURNED_ON.load(Ordering::Acquire), 1u64.to_ne_bytes().as_ptr(), 8);
    }
    result
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}
