//! Apple `pthread_rwlock_*`: the system's reader-writer lock kept inside Apple's 200-byte object.
//!
//! Used by `super::register`. Uses `crate::apple_system::io` for Apple error numbers and
//! `crate::loader::symbols` for registration.
//!
//! Apple's object starts with an 8-byte signature. `PTHREAD_RWLOCK_INITIALIZER` writes one value
//! there, and a set-up lock carries another. The system's own lock sits right after it, set to let
//! a waiting writer go before new readers, as Apple's does.
//!
//! Main parts, in order: signature numbers, `register`, the entry points, and the set-up helpers.

use crate::apple_system::io::apple_errno;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// What `PTHREAD_RWLOCK_INITIALIZER` puts in the signature.
const APPLE_STATIC_SIGNATURE: u64 = 0x2DA8_B3B4;
/// What Apple puts there once the lock is set up.
const APPLE_READY_SIGNATURE: u64 = 0x5257_4C4B;
const APPLE_LOCK_BYTES: usize = 200;
const HOST_LOCK_OFFSET: usize = 8;
/// `PTHREAD_RWLOCK_PREFER_WRITER_NONRECURSIVE_NP`.
#[cfg(target_os = "android")]
const HOST_WRITERS_FIRST: i32 = 1;
#[cfg(not(target_os = "android"))]
const HOST_WRITERS_FIRST: i32 = 2;
const APPLE_EINVAL: i32 = 22;
const APPLE_EBUSY: i32 = 16;

const _: () = assert!(HOST_LOCK_OFFSET + std::mem::size_of::<libc::pthread_rwlock_t>() <= APPLE_LOCK_BYTES);

extern "C" {
    fn pthread_rwlockattr_setkind_np(attributes: *mut libc::pthread_rwlockattr_t, kind: i32) -> i32;
}

/// Only one thread at a time turns a static lock into a set-up one.
static SETTING_UP: Mutex<()> = Mutex::new(());

macro_rules! lock_calls {
    ($(($name:ident, $host:ident)),* $(,)?) => {
        $(
            extern "C" fn $name(lock: *mut u8) -> i32 {
                match host_lock(lock) {
                    Some(host) => apple_errno(unsafe { libc::$host(host) }),
                    None => APPLE_EINVAL,
                }
            }
        )*
    };
}

lock_calls!(
    (read_lock, pthread_rwlock_rdlock),
    (write_lock, pthread_rwlock_wrlock),
    (try_read_lock, pthread_rwlock_tryrdlock),
    (try_write_lock, pthread_rwlock_trywrlock),
    (unlock, pthread_rwlock_unlock),
);

pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_rwlock_init", initialize as usize);
    registry.function("pthread_rwlock_destroy", destroy as usize);
    registry.function("pthread_rwlock_rdlock", read_lock as usize);
    registry.function("pthread_rwlock_wrlock", write_lock as usize);
    registry.function("pthread_rwlock_tryrdlock", try_read_lock as usize);
    registry.function("pthread_rwlock_trywrlock", try_write_lock as usize);
    registry.function("pthread_rwlock_unlock", unlock as usize);
}

/// The attributes only choose sharing between processes, which an app cannot do.
extern "C" fn initialize(lock: *mut u8, _attributes: usize) -> i32 {
    if lock.is_null() {
        return APPLE_EINVAL;
    }
    unsafe { set_up(lock) }
}

extern "C" fn destroy(lock: *mut u8) -> i32 {
    if lock.is_null() {
        return APPLE_EINVAL;
    }
    let signature = unsafe { signature_of(lock) };
    match signature.load(Ordering::Acquire) {
        APPLE_STATIC_SIGNATURE => {}
        APPLE_READY_SIGNATURE => unsafe {
            let host = lock.add(HOST_LOCK_OFFSET) as *mut libc::pthread_rwlock_t;
            // glibc destroys a held lock without complaint; Apple answers "busy".
            if libc::pthread_rwlock_trywrlock(host) != 0 {
                return APPLE_EBUSY;
            }
            libc::pthread_rwlock_unlock(host);
            libc::pthread_rwlock_destroy(host);
        },
        _ => return APPLE_EINVAL,
    }
    signature.store(0, Ordering::Release);
    0
}

unsafe fn signature_of<'a>(lock: *mut u8) -> &'a AtomicU64 {
    &*(lock as *const AtomicU64)
}

/// Builds the system's lock inside Apple's object, then marks it ready.
unsafe fn set_up(lock: *mut u8) -> i32 {
    let host = lock.add(HOST_LOCK_OFFSET) as *mut libc::pthread_rwlock_t;
    std::ptr::write_bytes(host, 0, 1);
    let mut attributes: libc::pthread_rwlockattr_t = std::mem::zeroed();
    libc::pthread_rwlockattr_init(&mut attributes);
    pthread_rwlockattr_setkind_np(&mut attributes, HOST_WRITERS_FIRST);
    let result = libc::pthread_rwlock_init(host, &attributes);
    libc::pthread_rwlockattr_destroy(&mut attributes);
    if result == 0 {
        signature_of(lock).store(APPLE_READY_SIGNATURE, Ordering::Release);
    }
    apple_errno(result)
}

/// The system's lock for a set-up or statically initialized Apple lock.
fn host_lock(lock: *mut u8) -> Option<*mut libc::pthread_rwlock_t> {
    if lock.is_null() {
        return None;
    }
    let signature = unsafe { signature_of(lock) };
    if signature.load(Ordering::Acquire) == APPLE_STATIC_SIGNATURE {
        let _guard = SETTING_UP.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if signature.load(Ordering::Acquire) == APPLE_STATIC_SIGNATURE && unsafe { set_up(lock) } != 0 {
            return None;
        }
    }
    (signature.load(Ordering::Acquire) == APPLE_READY_SIGNATURE)
        .then(|| unsafe { lock.add(HOST_LOCK_OFFSET) } as *mut libc::pthread_rwlock_t)
}
