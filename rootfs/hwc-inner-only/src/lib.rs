//! Preloaded into lomiri-system-compositor on the Motorola Razr Fold.
//!
//! The vendor composer announces the cover display from inside `registerCallback`, on the calling
//! thread and with that display's lock held. Mir and libhybris answer at once by asking for the
//! display's configurations, which needs the same lock, so both sides wait forever. Android's
//! SurfaceFlinger only queues the announcement. Until Mir handles two built-in displays, events of
//! every display but the inner one are dropped before Mir sees them.
#![no_std]

use core::ffi::{c_char, c_int, c_void};
use core::sync::atomic::{AtomicPtr, Ordering};

/// The composer's id for the inner display.
const INNER: u64 = 0;

type OnHotplug = unsafe extern "C" fn(*mut Listener, i32, u64, bool, bool);
type Register = unsafe extern "C" fn(*mut c_void, *mut Listener, c_int);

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
}
const RTLD_LAZY: c_int = 1;
const RTLD_NOLOAD: c_int = 4;

static MIR_ON_HOTPLUG: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

unsafe extern "C" fn on_hotplug(l: *mut Listener, seq: i32, display: u64, connected: bool, primary: bool) {
    let mir = MIR_ON_HOTPLUG.load(Ordering::Acquire);
    if display == INNER && !mir.is_null() {
        core::mem::transmute::<*mut c_void, OnHotplug>(mir)(l, seq, display, connected, primary);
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
    core::mem::transmute::<*mut c_void, Register>(real)(device, l, seq);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}
