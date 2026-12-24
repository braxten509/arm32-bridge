//! Apple per-thread data keys, including the fixed-number keys of `pthread_key_init_np`.
//!
//! Used by `super::register`. Uses `crate::apple_system::io` for Apple error numbers and
//! `crate::loader::symbols` for registration.
//!
//! Apple's `pthread_key_t` is 8 bytes. Numbers below 256 are fixed keys a program picks itself;
//! made keys start at 256. The system's keys can be small numbers too, so a made key is handed
//! out as the system's number plus 256 and the two kinds never meet. Android marks its keys with
//! the top bit; that is left out, so a game may keep a key in an `int` as on an iPhone.
//!
//! Main parts, in order: key ranges, `register`, the entry points, and the key lookup helpers.

use crate::apple_system::io::apple_errno;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Keys below this belong to the system itself on Apple.
const FIRST_FIXED_KEY: u64 = 10;
const FIRST_MADE_KEY: u64 = 256;
/// The bit Android sets in every key it makes.
const HOST_KEY_FLAG: u32 = if cfg!(target_os = "android") { 1 << 31 } else { 0 };
const APPLE_EINVAL: i32 = 22;

type Destructor = Option<unsafe extern "C" fn(*mut libc::c_void)>;

/// Fixed keys whose destructor is already set.
static SET_UP: Mutex<[bool; FIRST_MADE_KEY as usize]> = Mutex::new([false; FIRST_MADE_KEY as usize]);
/// The system key behind each fixed key, stored plus one (0: none yet).
static FIXED_KEYS: [AtomicU64; FIRST_MADE_KEY as usize] = [const { AtomicU64::new(0) }; FIRST_MADE_KEY as usize];

pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_key_create", create as usize);
    registry.function("pthread_key_delete", delete as usize);
    registry.function("pthread_getspecific", get as usize);
    registry.function("pthread_setspecific", set as usize);
    registry.function("pthread_key_init_np", initialize_fixed as usize);
}

extern "C" fn create(out: *mut u64, destructor: Destructor) -> i32 {
    if out.is_null() {
        return APPLE_EINVAL;
    }
    let mut host: libc::pthread_key_t = 0;
    let result = unsafe { libc::pthread_key_create(&mut host, destructor) };
    if result == 0 {
        unsafe { *out = u64::from(host as u32 & !HOST_KEY_FLAG) + FIRST_MADE_KEY };
    }
    apple_errno(result)
}

/// Only made keys can be deleted.
extern "C" fn delete(key: u64) -> i32 {
    match made_key(key) {
        Some(host) => apple_errno(unsafe { libc::pthread_key_delete(host) }),
        None => APPLE_EINVAL,
    }
}

extern "C" fn get(key: u64) -> *mut libc::c_void {
    let host = if key < FIRST_MADE_KEY {
        stored_fixed_key(key)
    } else {
        made_key(key)
    };
    host.map_or(std::ptr::null_mut(), |host| unsafe { libc::pthread_getspecific(host) })
}

/// A fixed key works without being set up first.
extern "C" fn set(key: u64, value: *const libc::c_void) -> i32 {
    let host = if key < FIRST_MADE_KEY {
        fixed_key(key)
    } else {
        made_key(key)
    };
    match host {
        Some(host) => apple_errno(unsafe { libc::pthread_setspecific(host, value) }),
        None => APPLE_EINVAL,
    }
}

/// `pthread_key_init_np`: gives a fixed key its destructor. Asked again, the key and every
/// thread's value stay as they are.
extern "C" fn initialize_fixed(key: i32, destructor: Destructor) -> i32 {
    let Some(key) = u64::try_from(key)
        .ok()
        .filter(|key| (FIRST_FIXED_KEY..FIRST_MADE_KEY).contains(key))
    else {
        return APPLE_EINVAL;
    };
    let mut set_up = SET_UP.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if set_up[key as usize] {
        return 0;
    }
    let mut host: libc::pthread_key_t = 0;
    let result = unsafe { libc::pthread_key_create(&mut host, destructor) };
    if result != 0 {
        return apple_errno(result);
    }
    set_up[key as usize] = true;
    let before = FIXED_KEYS[key as usize].swap(u64::from(host as u32) + 1, Ordering::AcqRel);
    if before != 0 {
        // The key was used before its set-up: this thread's value moves over.
        let old = (before - 1) as u32 as libc::pthread_key_t;
        unsafe {
            libc::pthread_setspecific(host, libc::pthread_getspecific(old));
            libc::pthread_key_delete(old);
        }
    }
    0
}

fn made_key(key: u64) -> Option<libc::pthread_key_t> {
    let host = u32::try_from(key.checked_sub(FIRST_MADE_KEY)?).ok()?;
    Some((host | HOST_KEY_FLAG) as libc::pthread_key_t)
}

fn stored_fixed_key(key: u64) -> Option<libc::pthread_key_t> {
    let stored = FIXED_KEYS.get(key as usize)?.load(Ordering::Acquire);
    (stored != 0).then(|| (stored - 1) as u32 as libc::pthread_key_t)
}

/// The system key for a fixed key, made (without a destructor) on first use.
fn fixed_key(key: u64) -> Option<libc::pthread_key_t> {
    if key < FIRST_FIXED_KEY {
        return None;
    }
    if let Some(host) = stored_fixed_key(key) {
        return Some(host);
    }
    let mut host: libc::pthread_key_t = 0;
    if unsafe { libc::pthread_key_create(&mut host, None) } != 0 {
        return None;
    }
    let slot = &FIXED_KEYS[key as usize];
    if slot
        .compare_exchange(0, u64::from(host as u32) + 1, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        return Some(host);
    }
    unsafe { libc::pthread_key_delete(host) };
    stored_fixed_key(key)
}
