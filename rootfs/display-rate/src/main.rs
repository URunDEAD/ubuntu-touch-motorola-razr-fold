//! Sets a display to its fastest mode, up to 120 Hz: the inner one, or with the argument `cover` the
//! cover display. That one also has 165 Hz, in a mode group of its own, which is left alone.
//!
//! The display driver starts with mode 0, which is 60 Hz, and neither Mir nor libhybris can change
//! the mode. Mir reads it once at start. So this runs before the compositor and uses Qualcomm's own
//! service for it, `IDisplayConfig`. If anything fails, the display simply stays at 60 Hz.
//!
//! The driver knows the cover display only after the compositor has registered with it, so that call
//! comes later. Its new mode takes effect the next time the display is switched on.
#![no_std]
#![no_main]

use core::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use core::ptr::null_mut;

const IFACE: &CStr = c"vendor.qti.hardware.display.config.IDisplayConfig";
const NAME: &CStr = c"vendor.qti.hardware.display.config.IDisplayConfig/default";
/// `DisplayType::PRIMARY`, the inner display
const PRIMARY: i32 = 1;
/// `DisplayType::BUILTIN2`, the cover display
const BUILTIN2: i32 = 4;

// Transaction numbers, from the vendor's vendor.qti.hardware.display.config-V14-ndk.so.
const GET_CONFIG_COUNT: c_uint = 4;
const GET_ACTIVE_CONFIG: c_uint = 5;
const SET_ACTIVE_CONFIG: c_uint = 6;
const GET_DISPLAY_ATTRIBUTES: c_uint = 7;

const SHORTEST_NS: i32 = 8_300_000;

/// The driver may still be starting.
const TRIES: u32 = 40;
const PAUSE_US: c_uint = 500_000;

/// `GBinderReader`, opaque.
#[repr(C)]
struct Reader([*const c_void; 6]);

#[link(name = "gbinder")]
#[link(name = "c")]
extern "C" {
    fn gbinder_servicemanager_new(dev: *const c_char) -> *mut c_void;
    fn gbinder_servicemanager_wait(sm: *mut c_void, max_wait_ms: c_long) -> c_int;
    fn gbinder_servicemanager_get_service_sync(
        sm: *mut c_void,
        name: *const c_char,
        status: *mut c_int,
    ) -> *mut c_void;
    fn gbinder_client_new(remote: *mut c_void, iface: *const c_char) -> *mut c_void;
    fn gbinder_client_new_request(client: *mut c_void) -> *mut c_void;
    fn gbinder_client_transact_sync_reply(
        client: *mut c_void,
        code: c_uint,
        req: *mut c_void,
        status: *mut c_int,
    ) -> *mut c_void;
    fn gbinder_local_request_append_int32(req: *mut c_void, value: i32) -> *mut c_void;
    fn gbinder_local_request_unref(req: *mut c_void);
    fn gbinder_remote_reply_init_reader(reply: *mut c_void, reader: *mut Reader);
    fn gbinder_remote_reply_unref(reply: *mut c_void);
    fn gbinder_reader_read_int32(reader: *mut Reader, value: *mut i32) -> c_int;
    fn usleep(us: c_uint) -> c_int;
    fn printf(format: *const c_char, ...) -> c_int;
    fn abort() -> !;
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}

// What crt1.o of a C toolchain does.
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "mov x29, #0",
    "mov x30, #0",
    "mov x5, x0",
    "ldr x1, [sp]",
    "add x2, sp, #8",
    "mov x6, sp",
    "adrp x0, main",
    "add x0, x0, :lo12:main",
    "mov x3, #0",
    "mov x4, #0",
    "bl __libc_start_main",
    "bl abort",
);

/// Calls the driver and returns the first `N` numbers after the AIDL status, or `None` on any error.
unsafe fn call<const N: usize>(client: *mut c_void, code: c_uint, args: &[i32]) -> Option<[i32; N]> {
    let req = gbinder_client_new_request(client);
    for &a in args {
        gbinder_local_request_append_int32(req, a);
    }
    let mut status = 0;
    let reply = gbinder_client_transact_sync_reply(client, code, req, &mut status);
    gbinder_local_request_unref(req);
    if reply.is_null() {
        return None;
    }
    let mut reader = Reader([null_mut(); 6]);
    gbinder_remote_reply_init_reader(reply, &mut reader);
    let (mut exception, mut out) = (0, [0; N]);
    let ok = status == 0
        && gbinder_reader_read_int32(&mut reader, &mut exception) != 0
        && exception == 0
        && out.iter_mut().all(|v| gbinder_reader_read_int32(&mut reader, v) != 0);
    gbinder_remote_reply_unref(reply);
    ok.then_some(out)
}

/// Frame time in nanoseconds, width and height of a mode.
unsafe fn mode(client: *mut c_void, display: i32, config: i32) -> Option<(i32, i32, i32)> {
    let [present, _size, period, width, height] =
        call(client, GET_DISPLAY_ATTRIBUTES, &[config, display])?;
    (present != 0 && period > 0).then_some((period, width, height))
}

unsafe fn set_fastest(client: *mut c_void, display: i32) -> Option<()> {
    let [active] = call(client, GET_ACTIVE_CONFIG, &[display])?;
    let [count] = call(client, GET_CONFIG_COUNT, &[display])?;
    let (mut period, width, height) = mode(client, display, active)?;
    let mut best = active;
    // Of several equally fast modes, the first one: it differs from mode 0 in nothing but the rate.
    for config in 0..count.min(64) {
        match mode(client, display, config) {
            Some((p, w, h)) if (w, h) == (width, height) && (SHORTEST_NS..period).contains(&p) => (best, period) = (config, p),
            _ => {}
        }
    }
    if best != active {
        call::<0>(client, SET_ACTIVE_CONFIG, &[display, best])?;
    }
    printf(c"display %d: mode %d of %d, %d ns per frame\n".as_ptr(), display, best, count, period);
    Some(())
}

/// # Safety
/// Called by libc.
#[no_mangle]
pub unsafe extern "C" fn main(argc: c_int, _argv: *const *const c_char) -> c_int {
    let display = if argc > 1 { BUILTIN2 } else { PRIMARY };
    let sm = gbinder_servicemanager_new(c"/dev/binder".as_ptr());
    if sm.is_null() || gbinder_servicemanager_wait(sm, 20_000) == 0 {
        printf(c"no servicemanager\n".as_ptr());
        return 1;
    }
    for _ in 0..TRIES {
        let mut status = 0;
        let remote = gbinder_servicemanager_get_service_sync(sm, NAME.as_ptr(), &mut status);
        if !remote.is_null() && set_fastest(gbinder_client_new(remote, IFACE.as_ptr()), display).is_some() {
            return 0;
        }
        usleep(PAUSE_US);
    }
    printf(c"the display driver did not answer; the frame rate stays as it is\n".as_ptr());
    1
}
