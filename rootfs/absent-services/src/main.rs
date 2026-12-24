//! Some vendor drivers wait without a time limit for services that Android's system server or a
//! system daemon offers. Ubuntu Touch has none of them, and the wait blocks more than one would think:
//!
//! - `IAltitudeService`: the GPS driver asks for it with the first position, on the thread that reads
//!   the modem's answers. It then never reads another one, so there was no position at all.
//! - `INetd`: `nicmd`, which sets up the mobile data interfaces, waits for it at start.
//! - `IQHDC` (Qualcomm's usage statistics): asked for by several drivers, once a second each.
//!
//! This program registers these names. Every call gets "unknown transaction", the answer of a
//! service that is too old to know the call. The drivers handle that and carry on without the service.
#![no_std]
#![no_main]

use core::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use core::ptr::{null, null_mut};

/// Interface and service name.
const ABSENT: [(&CStr, &CStr); 3] = [
    (
        c"android.frameworks.location.altitude.IAltitudeService",
        c"android.frameworks.location.altitude.IAltitudeService/default",
    ),
    (c"android.system.net.netd.INetd", c"android.system.net.netd.INetd/default"),
    (c"vendor.qti.qhcp.IQHDC", c"vendor.qti.qhcp.IQHDC/default"),
];
/// Android's `UNKNOWN_TRANSACTION` (`-EBADMSG`).
const UNKNOWN_TRANSACTION: c_int = -74;
/// `GBINDER_STABILITY_VENDOR`: vendor programs may call it, and servicemanager accepts it although no
/// manifest of the Android image lists it.
const STABILITY_VENDOR: c_int = 0x03;

type Transact =
    unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint, c_uint, *mut c_int, *mut c_void) -> *mut c_void;

#[link(name = "gbinder")]
#[link(name = "glib-2.0")]
#[link(name = "c")]
extern "C" {
    fn gbinder_servicemanager_new(dev: *const c_char) -> *mut c_void;
    fn gbinder_servicemanager_wait(sm: *mut c_void, max_wait_ms: c_long) -> c_int;
    fn gbinder_servicemanager_new_local_object(
        sm: *mut c_void,
        iface: *const c_char,
        handler: Transact,
        user_data: *mut c_void,
    ) -> *mut c_void;
    fn gbinder_local_object_set_stability(obj: *mut c_void, stability: c_int);
    fn gbinder_servicemanager_add_service_sync(sm: *mut c_void, name: *const c_char, obj: *mut c_void) -> c_int;
    fn g_main_loop_new(context: *mut c_void, is_running: c_int) -> *mut c_void;
    fn g_main_loop_run(main_loop: *mut c_void);
    fn printf(format: *const c_char, ...) -> c_int;
    fn fflush(stream: *mut c_void) -> c_int;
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

unsafe extern "C" fn refuse(
    _obj: *mut c_void,
    _request: *mut c_void,
    _code: c_uint,
    _flags: c_uint,
    status: *mut c_int,
    _data: *mut c_void,
) -> *mut c_void {
    *status = UNKNOWN_TRANSACTION;
    null_mut()
}

/// # Safety
/// Called by libc.
#[no_mangle]
pub unsafe extern "C" fn main(_argc: c_int, _argv: *const *const c_char) -> c_int {
    let sm = gbinder_servicemanager_new(c"/dev/binder".as_ptr());
    if sm.is_null() || gbinder_servicemanager_wait(sm, 60_000) == 0 {
        printf(c"no servicemanager\n".as_ptr());
        return 1;
    }
    let mut failed = 0;
    for (iface, name) in ABSENT {
        let obj = gbinder_servicemanager_new_local_object(sm, iface.as_ptr(), refuse, null_mut());
        gbinder_local_object_set_stability(obj, STABILITY_VENDOR);
        let status = gbinder_servicemanager_add_service_sync(sm, name.as_ptr(), obj);
        if status != 0 {
            printf(c"%s: error %d\n".as_ptr(), name.as_ptr(), status);
            failed = 1;
        }
    }
    if failed != 0 {
        return 1;
    }
    printf(c"ready\n".as_ptr());
    fflush(null::<c_void>() as *mut c_void);
    g_main_loop_run(g_main_loop_new(null_mut(), 0));
    0
}
