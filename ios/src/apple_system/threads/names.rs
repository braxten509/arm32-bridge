//! Apple thread names: `pthread_setname_np` and `pthread_getname_np`.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` and the system's thread names.
//!
//! Apple keeps up to 63 bytes and gives an unnamed thread an empty name. Linux keeps 15 and
//! gives every thread the program's name, so the full names are kept here.
//!
//! Main parts, in order: name limits, the name table, `register`, and the two entry points.

use crate::loader::symbols::Registry;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::sync::{Mutex, MutexGuard};

/// Apple's `MAXTHREADNAMESIZE`, counting the ending zero.
const APPLE_NAME_BYTES: usize = 64;
const HOST_NAME_MAX_BYTES: usize = 15;
const APPLE_ENAMETOOLONG: i32 = 63;

type Names = HashMap<usize, Vec<u8>>;

static NAMES: Mutex<Option<Names>> = Mutex::new(None);

/// Drops a thread's name when it ends, so a reused `pthread_t` starts unnamed.
struct ForgetName(usize);

impl Drop for ForgetName {
    fn drop(&mut self) {
        names().get_or_insert_with(Default::default).remove(&self.0);
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_setname_np", set_thread_name as usize);
    registry.function("pthread_getname_np", get_thread_name as usize);
}

/// Names the calling thread (a null name clears it).
extern "C" fn set_thread_name(name: *const libc::c_char) -> i32 {
    thread_local! {
        static FORGET: RefCell<Option<ForgetName>> = const { RefCell::new(None) };
    }
    let full = if name.is_null() {
        &[][..]
    } else {
        unsafe { CStr::from_ptr(name) }.to_bytes()
    };
    if full.len() >= APPLE_NAME_BYTES {
        return APPLE_ENAMETOOLONG;
    }
    let current = unsafe { libc::pthread_self() } as usize;
    names()
        .get_or_insert_with(Default::default)
        .insert(current, full.to_vec());
    let _ = FORGET.try_with(|cell| {
        cell.borrow_mut().get_or_insert_with(|| ForgetName(current));
    });
    let mut short = full[..full.len().min(HOST_NAME_MAX_BYTES)].to_vec();
    while std::str::from_utf8(&short).is_err() {
        short.pop();
    }
    let short = CString::new(short).unwrap_or_default();
    unsafe { libc::pthread_setname_np(libc::pthread_self(), short.as_ptr()) };
    0
}

/// Copies the thread's name into `buffer`, cut to fit.
extern "C" fn get_thread_name(thread: libc::pthread_t, buffer: *mut u8, length: usize) -> i32 {
    if buffer.is_null() || length == 0 {
        return 0;
    }
    let name = names()
        .as_ref()
        .and_then(|table| table.get(&(thread as usize)).cloned())
        .unwrap_or_default();
    let count = name.len().min(length - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(name.as_ptr(), buffer, count);
        *buffer.add(count) = 0;
    }
    0
}

fn names() -> MutexGuard<'static, Option<Names>> {
    NAMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
