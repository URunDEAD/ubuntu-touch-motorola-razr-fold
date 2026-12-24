//! `nicmd` (sets up the mobile data interfaces) and `qms` are linked against
//! `libcom.android.tethering.connectivity_native.so`. That library belongs to Android's tethering
//! module, which Halium does not have, so neither program could start.
//!
//! In Android the functions stop local programs from binding a port that the modem uses itself. The
//! stand-in accepts the calls and does nothing: a local program could still take such a port.
//!
//! It is loaded by Android's linker, so it must not depend on any other library.
#![no_std]
#![allow(non_snake_case)]

use core::ffi::c_int;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[no_mangle]
pub extern "C" fn AConnectivityNative_blockPortForBind(_port: u16) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn AConnectivityNative_unblockPortForBind(_port: u16) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn AConnectivityNative_unblockAllPortsForBind() -> c_int {
    0
}

/// `count` is the size of `ports` before the call and the number of blocked ports after it.
///
/// # Safety
/// `count` must be null or valid.
#[no_mangle]
pub unsafe extern "C" fn AConnectivityNative_getPortsBlockedForBind(_ports: *mut u16, count: *mut usize) -> c_int {
    if !count.is_null() {
        *count = 0;
    }
    0
}
