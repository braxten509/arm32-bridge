//! Apple POSIX named semaphores: `sem_open` and the calls that use what it returns.
//!
//! Used by `super::register`. Uses `super::cancellation` (waiting is a cancellation point),
//! `crate::apple_system::{host_errno, libc}` for errors and variadic calls, and
//! `crate::loader::symbols`.
//!
//! An iPhone app has no `sem_init`, so games make their in-process semaphores this way. The
//! names live only as long as the game, and each semaphore is one of the system's own. Its few
//! bytes are never freed: a thread may still be leaving `sem_wait` when the last user closes it.
//!
//! Main parts, in order: Apple's constants, the open-name table, `register`, the entry points,
//! and the clean-up helpers.

use super::cancellation::blocking;
use crate::apple_system::host_errno;
use crate::apple_system::libc::variadic;
use crate::loader::symbols::Registry;
use std::ffi::CStr;
use std::sync::{Mutex, MutexGuard};

const APPLE_OPEN_CREATE: i32 = 0x200;
const APPLE_OPEN_EXCLUSIVE: i32 = 0x800;
/// Apple's `PSEMNAMLEN`.
const NAME_MAX_BYTES: usize = 31;
/// Apple's `SEM_VALUE_MAX`.
const VALUE_MAX: u64 = 32_767;
/// Apple's `SEM_FAILED` is `(sem_t *)-1`.
const SEM_FAILED: usize = usize::MAX;

struct Named {
    name: Vec<u8>,
    /// Address of the system's `sem_t`.
    semaphore: usize,
    opens: usize,
    /// Still findable by its name.
    linked: bool,
}

static TABLE: Mutex<Vec<Named>> = Mutex::new(Vec::new());

variadic!(ios_named_semaphore_open, 2, ios_named_semaphore_open_impl);

pub(super) fn register(registry: &mut Registry) {
    registry.function("sem_open", ios_named_semaphore_open as usize);
    registry.function("sem_close", close as usize);
    registry.function("sem_unlink", unlink as usize);
    registry.function("sem_wait", wait as usize);
    registry.function("sem_trywait", try_wait as usize);
    registry.function("sem_post", post as usize);
}

/// `sem_open(name, flags, ...)`: the mode and starting value follow only when creating.
#[no_mangle]
unsafe extern "C" fn ios_named_semaphore_open_impl(
    name: *const libc::c_char,
    flags: i32,
    arguments: *const u64,
) -> usize {
    if name.is_null() {
        return refused(libc::EINVAL);
    }
    let name = CStr::from_ptr(name).to_bytes();
    if name.is_empty() {
        return refused(libc::EINVAL);
    }
    if name.len() > NAME_MAX_BYTES {
        return refused(libc::ENAMETOOLONG);
    }
    let create = flags & APPLE_OPEN_CREATE != 0;
    let mut table = table();
    if let Some(entry) = table.iter_mut().find(|entry| entry.linked && entry.name == name) {
        if create && flags & APPLE_OPEN_EXCLUSIVE != 0 {
            return refused(libc::EEXIST);
        }
        entry.opens += 1;
        return entry.semaphore;
    }
    if !create {
        return refused(libc::ENOENT);
    }
    // The mode is the first variadic argument, the value the second.
    let value = *arguments.add(1) & u64::from(u32::MAX);
    if value > VALUE_MAX {
        return refused(libc::EINVAL);
    }
    let semaphore = Box::into_raw(Box::new(std::mem::zeroed::<libc::sem_t>()));
    if libc::sem_init(semaphore, 0, value as u32) != 0 {
        drop(Box::from_raw(semaphore));
        return SEM_FAILED;
    }
    table.push(Named {
        name: name.to_vec(),
        semaphore: semaphore as usize,
        opens: 1,
        linked: true,
    });
    semaphore as usize
}

extern "C" fn close(semaphore: usize) -> i32 {
    let mut table = table();
    let Some(index) = table
        .iter()
        .position(|entry| entry.semaphore == semaphore && entry.opens > 0)
    else {
        unsafe { *host_errno() = libc::EINVAL };
        return -1;
    };
    table[index].opens -= 1;
    drop_if_unused(&mut table, index);
    0
}

extern "C" fn unlink(name: *const libc::c_char) -> i32 {
    let name = if name.is_null() {
        &[][..]
    } else {
        unsafe { CStr::from_ptr(name) }.to_bytes()
    };
    let mut table = table();
    let Some(index) = table.iter().position(|entry| entry.linked && entry.name == name) else {
        unsafe { *host_errno() = libc::ENOENT };
        return -1;
    };
    table[index].linked = false;
    drop_if_unused(&mut table, index);
    0
}

extern "C" fn wait(semaphore: usize) -> i32 {
    with_semaphore(semaphore, |semaphore| blocking(|| unsafe { libc::sem_wait(semaphore) }))
}

extern "C" fn try_wait(semaphore: usize) -> i32 {
    with_semaphore(semaphore, |semaphore| unsafe { libc::sem_trywait(semaphore) })
}

extern "C" fn post(semaphore: usize) -> i32 {
    with_semaphore(semaphore, |semaphore| unsafe { libc::sem_post(semaphore) })
}

/// Null and what a failed `sem_open` returned are refused, as Apple refuses them.
fn with_semaphore(semaphore: usize, work: impl FnOnce(*mut libc::sem_t) -> i32) -> i32 {
    if semaphore == 0 || semaphore == SEM_FAILED {
        unsafe { *host_errno() = libc::EINVAL };
        return -1;
    }
    work(semaphore as *mut libc::sem_t)
}

fn refused(host_error: i32) -> usize {
    unsafe { *host_errno() = host_error };
    SEM_FAILED
}

/// Forgets a semaphore that is closed everywhere and unnamed.
fn drop_if_unused(table: &mut Vec<Named>, index: usize) {
    if table[index].opens > 0 || table[index].linked {
        return;
    }
    table.swap_remove(index);
}

fn table() -> MutexGuard<'static, Vec<Named>> {
    TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
