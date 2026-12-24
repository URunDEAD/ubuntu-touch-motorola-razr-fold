//! Preloaded into lomiri-system-compositor on the Motorola Razr Fold.
//!
//! The vendor composer announces the cover display from inside `registerCallback`, on the calling
//! thread and with that display's lock held. Mir and libhybris answer at once by asking for the
//! display's configurations, which needs the same lock, so both sides wait forever. Android's
//! SurfaceFlinger only queues the announcement. Until Mir handles two built-in displays, events of
//! every display but the inner one are dropped before Mir sees them.
//!
//! The bootloader leaves the cover display running. With nobody in charge of it, it would stay on,
//! and the display driver would refuse every suspend. So it is switched off here, on a separate thread,
//! because the announcement may come during or after the registration.
#![no_std]

use core::ffi::{c_char, c_int, c_void};
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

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
    fn close(fd: c_int) -> c_int;
    fn pthread_create(t: *mut usize, attr: *const c_void, f: extern "C" fn(*mut c_void) -> *mut c_void, arg: *mut c_void) -> c_int;
    fn pthread_detach(t: usize) -> c_int;
}
const RTLD_LAZY: c_int = 1;
const RTLD_NOLOAD: c_int = 4;

static MIR_ON_HOTPLUG: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static DEVICE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
/// The cover display, from its announcement until it is being switched off.
static COVER: AtomicU64 = AtomicU64::new(NONE);

unsafe extern "C" fn on_hotplug(l: *mut Listener, seq: i32, display: u64, connected: bool, primary: bool) {
    let mir = MIR_ON_HOTPLUG.load(Ordering::Acquire);
    if display == INNER && !mir.is_null() {
        core::mem::transmute::<*mut c_void, OnHotplug>(mir)(l, seq, display, connected, primary);
    } else if display != INNER && connected && COVER.swap(display, Ordering::AcqRel) == NONE {
        let mut t = 0;
        if pthread_create(&mut t, core::ptr::null(), cover_thread, core::ptr::null_mut()) == 0 {
            pthread_detach(t);
        }
    }
}

extern "C" fn cover_thread(_: *mut c_void) -> *mut c_void {
    unsafe {
        // Let the announcement return and Mir finish its own setup first.
        usleep(2_000_000);
        let lib = dlopen(c"libhwc2.so.1".as_ptr(), RTLD_LAZY | RTLD_NOLOAD);
        let (device, cover) = (DEVICE.load(Ordering::Acquire), COVER.swap(NONE, Ordering::AcqRel));
        if !lib.is_null() && !device.is_null() && cover != NONE {
            switch_off(lib, device, cover);
        }
    }
    core::ptr::null_mut()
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
    on_hotplug(device, display, true);
    let d = get_display(device, display);
    if d.is_null() {
        return;
    }
    // The composer thinks the display is off already and would ignore a plain "off". "On" only takes
    // effect when something is drawn, so draw one black frame.
    power(d, POWER_ON);
    draw_black(lib, d);
    usleep(200_000);
    power(d, POWER_OFF);
}

unsafe fn draw_black(lib: *mut c_void, d: *mut c_void) {
    let config = get!(lib, c"hwc2_compat_display_get_active_config", ActiveConfig);
    let create_layer = get!(lib, c"hwc2_compat_display_create_layer", CreateLayer);
    let set_type = get!(lib, c"hwc2_compat_layer_set_composition_type", SetInt);
    let set_blend = get!(lib, c"hwc2_compat_layer_set_blend_mode", SetInt);
    let set_color = get!(lib, c"hwc2_compat_layer_set_color", SetColor);
    let set_alpha = get!(lib, c"hwc2_compat_layer_set_plane_alpha", SetAlpha);
    let set_frame = get!(lib, c"hwc2_compat_layer_set_display_frame", SetRect);
    let set_visible = get!(lib, c"hwc2_compat_layer_set_visible_region", SetRect);
    let validate = get!(lib, c"hwc2_compat_display_validate", Validate);
    let accept = get!(lib, c"hwc2_compat_display_accept_changes", AcceptChanges);
    let present = get!(lib, c"hwc2_compat_display_present", Present);

    let (c, layer) = (config(d), create_layer(d));
    if c.is_null() || layer.is_null() {
        return;
    }
    let (w, h) = ((*c).width, (*c).height);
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
    DEVICE.store(device, Ordering::Release);
    core::mem::transmute::<*mut c_void, Register>(real)(device, l, seq);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}
