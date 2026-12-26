//! Each thread's table of data keys, laid out as on an iPhone.
//!
//! Used by `super::specific_data` (the key functions) and `crate::loader::thread_storage_reads` (game code
//! that reads the table without asking). Uses `libc` keys to notice a thread's end, and `near::Quiet`.
//!
//! On an iPhone a processor register holds the table's address, and newer Unity games read their keys
//! straight from it. Here that register is empty, so the address lies in one word next to the thread's
//! own register, at the same distance in every thread.
//!
//! On Android that word is `TLS_SLOT_APP`, which bionic leaves to apps from Android 10 on. On a PC it is
//! a variable of our own program. A thread's table is made on its first use.
//!
//! Main parts, in order: the table's shape, `slot_distance`, `table`, `clear_key`, and a thread's end.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::specific_data::run_destructors;
use crate::apple_system::near::Quiet;

/// 256 fixed keys, then the 512 a program can make.
pub(super) const KEY_COUNT: usize = 768;
/// How often destructors may set new values before a thread's end stops asking (as on an iPhone).
const DESTRUCTOR_ROUNDS: usize = 4;
/// Android's word for apps: number two after the thread register.
#[cfg(target_os = "android")]
const APP_SLOT_BYTES: usize = 16;

pub(super) type Table = [AtomicUsize; KEY_COUNT];

/// Every living thread's table, so that a deleted key can be emptied in all of them.
static TABLES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// How far this thread's word with the table's address lies from its thread register: the same in every thread.
pub fn slot_distance() -> usize {
    #[cfg(target_os = "android")]
    return APP_SLOT_BYTES;
    #[cfg(not(target_os = "android"))]
    (slot() as usize).wrapping_sub(thread_register())
}

/// The calling thread's table, made if it has none.
pub(super) fn table() -> &'static Table {
    existing_table().unwrap_or_else(make_table)
}

pub(super) fn existing_table() -> Option<&'static Table> {
    unsafe { (slot().read() as *const Table).as_ref() }
}

/// Empties one key in every thread.
pub(super) fn clear_key(key: usize) {
    let _quiet = Quiet::new();
    for &table in lock_tables().iter() {
        let table = unsafe { &*(table as *const Table) };
        table[key].store(0, Ordering::Release);
    }
}

/// The table's address, for game code that reads its keys without asking (`loader::thread_storage_reads`).
#[no_mangle]
extern "C" fn gamebridge_thread_storage_table() -> usize {
    std::ptr::from_ref(table()) as usize
}

fn thread_register() -> usize {
    let register: usize;
    unsafe { std::arch::asm!("mrs {}, tpidr_el0", out(reg) register, options(nomem, nostack, preserves_flags)) };
    register
}

#[cfg(target_os = "android")]
fn slot() -> *mut usize {
    (thread_register() + APP_SLOT_BYTES) as *mut usize
}

#[cfg(not(target_os = "android"))]
fn slot() -> *mut usize {
    thread_local! {
        static SLOT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    SLOT.with(std::cell::Cell::as_ptr)
}

/// A signal's code may read a key too, so signals wait until the table stands.
fn make_table() -> &'static Table {
    let _quiet = Quiet::new();
    if let Some(table) = existing_table() {
        return table;
    }
    static AT_END: OnceLock<libc::pthread_key_t> = OnceLock::new();
    let at_end = *AT_END.get_or_init(|| {
        let mut key = 0;
        let result = unsafe { libc::pthread_key_create(&mut key, Some(thread_ended)) };
        assert!(result == 0, "no key for threads' storage tables");
        key
    });
    let table: &'static Table = Box::leak(Box::new([const { AtomicUsize::new(0) }; KEY_COUNT]));
    let address = std::ptr::from_ref(table);
    lock_tables().push(address as usize);
    unsafe {
        slot().write(address as usize);
        libc::pthread_setspecific(at_end, address.cast());
    }
    table
}

/// Runs the keys' destructors and frees the table. What still uses a key after this gets a new table,
/// and the system calls this again for it.
unsafe extern "C" fn thread_ended(address: *mut libc::c_void) {
    let table = address as *mut Table;
    for _ in 0..DESTRUCTOR_ROUNDS {
        if !run_destructors(&*table) {
            break;
        }
    }
    let _quiet = Quiet::new();
    slot().write(0);
    lock_tables().retain(|&other| other != table as usize);
    drop(Box::from_raw(table));
}

fn lock_tables() -> std::sync::MutexGuard<'static, Vec<usize>> {
    TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
