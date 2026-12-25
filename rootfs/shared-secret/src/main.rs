//! Lets the programs inside the phone's security chip agree on a common key, once per start.
//!
//! To store a finger, the fingerprint program wants a proof that the owner is there. The password
//! program (gatekeeper) signs such a proof with a key that both must know. The key exists only after
//! someone has asked KeyMint for its random numbers and handed them back. On Android `keystore2` does
//! that at every start. Ubuntu Touch has no keystore, so without this program every proof is refused.
//!
//! Only the main chip area takes part. Android also includes the separate secure element (`strongbox`),
//! which neither the password nor the fingerprint program uses.
#![no_std]
#![no_main]

use core::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use core::ptr::null_mut;

const IFACE: &CStr = c"android.hardware.security.sharedsecret.ISharedSecret";
const NAME: &CStr = c"android.hardware.security.sharedsecret.ISharedSecret/default";
const GET_PARAMETERS: c_uint = 1;
const COMPUTE: c_uint = 2;

/// KeyMint waits for the chip's file and storage services first.
const TRIES: u32 = 120;
const PAUSE_US: c_uint = 500_000;

/// `GBinderReader` and `GBinderWriter`, opaque.
#[repr(C)]
struct Reader([*const c_void; 6]);
#[repr(C)]
struct Writer([*const c_void; 4]);

#[link(name = "gbinder")]
#[link(name = "c")]
extern "C" {
    fn gbinder_servicemanager_new(dev: *const c_char) -> *mut c_void;
    fn gbinder_servicemanager_wait(sm: *mut c_void, max_wait_ms: c_long) -> c_int;
    fn gbinder_servicemanager_get_service_sync(sm: *mut c_void, name: *const c_char, status: *mut c_int) -> *mut c_void;
    fn gbinder_client_new(remote: *mut c_void, iface: *const c_char) -> *mut c_void;
    fn gbinder_client_new_request(client: *mut c_void) -> *mut c_void;
    fn gbinder_client_transact_sync_reply(client: *mut c_void, code: c_uint, req: *mut c_void, status: *mut c_int) -> *mut c_void;
    fn gbinder_local_request_init_writer(req: *mut c_void, writer: *mut Writer);
    fn gbinder_local_request_unref(req: *mut c_void);
    fn gbinder_remote_reply_init_reader(reply: *mut c_void, reader: *mut Reader);
    fn gbinder_reader_read_int32(reader: *mut Reader, value: *mut i32) -> c_int;
    fn gbinder_reader_read_byte_array(reader: *mut Reader, len: *mut usize) -> *const c_void;
    fn gbinder_writer_append_int32(writer: *mut Writer, value: u32);
    fn gbinder_writer_append_byte_array(writer: *mut Writer, data: *const c_void, len: i32);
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

/// Sends a request and returns a reader behind the AIDL status. The reply is never released: the
/// program ends right after its two calls, and what it reads lies inside the replies.
unsafe fn send(client: *mut c_void, code: c_uint, req: *mut c_void) -> Option<Reader> {
    let mut status = 0;
    let reply = gbinder_client_transact_sync_reply(client, code, req, &mut status);
    gbinder_local_request_unref(req);
    if reply.is_null() || status != 0 {
        printf(c"call %u failed, status %d\n".as_ptr(), code, status);
        return None;
    }
    let mut reader = Reader([null_mut(); 6]);
    gbinder_remote_reply_init_reader(reply, &mut reader);
    let exception = int(&mut reader)?;
    if exception != 0 {
        printf(c"call %u refused, exception %d\n".as_ptr(), code, exception);
        return None;
    }
    Some(reader)
}

unsafe fn int(reader: &mut Reader) -> Option<i32> {
    let mut v = 0;
    (gbinder_reader_read_int32(reader, &mut v) != 0).then_some(v)
}

/// An empty array may come as a null pointer.
unsafe fn array(reader: &mut Reader) -> (*const c_void, usize) {
    let mut len = 0;
    let data = gbinder_reader_read_byte_array(reader, &mut len);
    if data.is_null() { (data, 0) } else { (data, len) }
}

/// Bytes that an array takes: its length, then the content filled up to four.
const fn space(len: usize) -> usize {
    4 + len.next_multiple_of(4)
}

unsafe fn put(writer: &mut Writer, (data, len): (*const c_void, usize)) {
    if len == 0 {
        gbinder_writer_append_int32(writer, 0);
    } else {
        gbinder_writer_append_byte_array(writer, data, len as i32);
    }
}

unsafe fn agree(client: *mut c_void) -> Option<()> {
    // SharedSecretParameters { byte[] seed; byte[] nonce; }, after "present" and its size
    let mut reader = send(client, GET_PARAMETERS, gbinder_client_new_request(client))?;
    let (present, _size) = (int(&mut reader)?, int(&mut reader)?);
    let (seed, nonce) = (array(&mut reader), array(&mut reader));
    if present == 0 || nonce.1 != 32 || !matches!(seed.1, 0 | 32) {
        printf(c"unexpected parameters: seed %zu, nonce %zu bytes\n".as_ptr(), seed.1, nonce.1);
        return None;
    }

    // A list with this one participant. The size counts itself.
    let req = gbinder_client_new_request(client);
    let mut writer = Writer([null_mut(); 4]);
    gbinder_local_request_init_writer(req, &mut writer);
    gbinder_writer_append_int32(&mut writer, 1);
    gbinder_writer_append_int32(&mut writer, 1);
    gbinder_writer_append_int32(&mut writer, (4 + space(seed.1) + space(nonce.1)) as u32);
    put(&mut writer, seed);
    put(&mut writer, nonce);
    let mut reader = send(client, COMPUTE, req)?;
    let (_, check) = array(&mut reader);
    printf(c"agreed, check value of %zu bytes\n".as_ptr(), check);
    (check == 32).then_some(())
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
    for _ in 0..TRIES {
        let mut status = 0;
        let remote = gbinder_servicemanager_get_service_sync(sm, NAME.as_ptr(), &mut status);
        if !remote.is_null() {
            let client = gbinder_client_new(remote, IFACE.as_ptr());
            return c_int::from(agree(client).is_none());
        }
        usleep(PAUSE_US);
    }
    printf(c"KeyMint did not appear\n".as_ptr());
    1
}
