//! Darwin 32-bit POSIX named semaphores (`sem_open`, `sem_close`, `sem_unlink`, `sem_wait`, `sem_post`).
//!
//! Used by `super::register` and tested by `crate::iphone_32bit::system_tests`. Reuses bionic's
//! atomic guest-word semaphore handlers (`sem_wait`, `sem_trywait`, `sem_post`) for blocking and
//! wakeups, while tracking named handles, reference counts, and Darwin `SEM_FAILED` (`-1`).
//!
//! Main parts, in order: Darwin flag/errno constants, process-local semaphore table types,
//! `register`, and private errno and handle-table helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{mem, ArgSource, Ret, Uc};
use arm32_bridge::handler;

use super::super::{alloc, free, function};
use super::{bionic, forward};

/// Darwin `SEM_FAILED` is `(sem_t *)-1`, unlike Android bionic's `NULL`.
const SEM_FAILED: u32 = u32::MAX;
/// Darwin `SEM_VALUE_MAX` from `<sys/semaphore.h>`.
const SEM_VALUE_MAX: u32 = 32_767;
const DARWIN_OPEN_CREATE: u32 = 0x0200;
const DARWIN_OPEN_EXCLUSIVE: u32 = 0x0800;
const DARWIN_ENOENT: u32 = 2;
const DARWIN_ENOMEM: u32 = 12;
const DARWIN_EEXIST: u32 = 17;
const DARWIN_EINVAL: u32 = 22;

struct SemaphoreEntry {
    open_count: usize,
    unlinked: bool,
}

#[derive(Default)]
struct SemaphoreTable {
    by_name: HashMap<String, u32>,
    entries: HashMap<u32, SemaphoreEntry>,
}

static SEMAPHORES: Mutex<Option<SemaphoreTable>> = Mutex::new(None);

/// Registers Darwin 32-bit POSIX named semaphore functions.
pub(super) fn register() {
    function(
        "sem_open",
        handler!(|uc, args| {
            let (name_pointer, open_flags) = (args.u32(), args.u32());
            if name_pointer == 0 {
                return fail(uc, DARWIN_EINVAL, SEM_FAILED);
            }
            let name = mem().string(name_pointer);
            if name.is_empty() {
                return fail(uc, DARWIN_EINVAL, SEM_FAILED);
            }
            let create = open_flags & DARWIN_OPEN_CREATE != 0;
            let exclusive = open_flags & DARWIN_OPEN_EXCLUSIVE != 0;
            let initial_value = if create {
                let _mode = args.u32();
                args.u32()
            } else {
                0
            };
            with_table(|table| {
                if let Some(&address) = table.by_name.get(&name) {
                    if create && exclusive {
                        return fail(uc, DARWIN_EEXIST, SEM_FAILED);
                    }
                    if let Some(entry) = table.entries.get_mut(&address) {
                        entry.open_count += 1;
                    }
                    return Ret::U32(address);
                }
                if !create {
                    return fail(uc, DARWIN_ENOENT, SEM_FAILED);
                }
                if initial_value > SEM_VALUE_MAX {
                    return fail(uc, DARWIN_EINVAL, SEM_FAILED);
                }
                let address = alloc(4);
                if address == 0 {
                    return fail(uc, DARWIN_ENOMEM, SEM_FAILED);
                }
                mem().write_u32(address, initial_value);
                table.by_name.insert(name, address);
                table.entries.insert(
                    address,
                    SemaphoreEntry {
                        open_count: 1,
                        unlinked: false,
                    },
                );
                Ret::U32(address)
            })
        })
        .unwrap(),
    );
    function(
        "sem_close",
        handler!(|uc, args| {
            let semaphore = args.u32();
            if semaphore == 0 || semaphore == SEM_FAILED {
                return fail(uc, DARWIN_EINVAL, u32::MAX);
            }
            let should_free = with_table(|table| {
                let Some(entry) = table.entries.get_mut(&semaphore) else {
                    return Err(DARWIN_EINVAL);
                };
                if entry.open_count > 0 {
                    entry.open_count -= 1;
                }
                if entry.open_count == 0 && entry.unlinked {
                    table.entries.remove(&semaphore);
                    Ok(true)
                } else {
                    Ok(false)
                }
            });
            match should_free {
                Ok(true) => {
                    free(semaphore);
                    Ret::U32(0)
                }
                Ok(false) => Ret::U32(0),
                Err(code) => fail(uc, code, u32::MAX),
            }
        })
        .unwrap(),
    );
    function(
        "sem_unlink",
        handler!(|uc, args| {
            let name_pointer = args.u32();
            if name_pointer == 0 {
                return fail(uc, DARWIN_EINVAL, u32::MAX);
            }
            let name = mem().string(name_pointer);
            if name.is_empty() {
                return fail(uc, DARWIN_EINVAL, u32::MAX);
            }
            let to_free = with_table(|table| {
                let Some(address) = table.by_name.remove(&name) else {
                    return Err(DARWIN_ENOENT);
                };
                if let Some(entry) = table.entries.get_mut(&address) {
                    entry.unlinked = true;
                    if entry.open_count == 0 {
                        table.entries.remove(&address);
                        return Ok(Some(address));
                    }
                }
                Ok(None)
            });
            match to_free {
                Ok(Some(address)) => {
                    free(address);
                    Ret::U32(0)
                }
                Ok(None) => Ret::U32(0),
                Err(code) => fail(uc, code, u32::MAX),
            }
        })
        .unwrap(),
    );
    function(
        "sem_wait",
        handler!(|uc, args| {
            let semaphore = args.u32();
            if semaphore == 0 || semaphore == SEM_FAILED {
                return fail(uc, DARWIN_EINVAL, u32::MAX);
            }
            let result = forward(uc, bionic!("sem_wait"), [semaphore, 0, 0, 0]);
            translate_errno_on_error(uc, result)
        })
        .unwrap(),
    );
    function(
        "sem_trywait",
        handler!(|uc, args| {
            let semaphore = args.u32();
            if semaphore == 0 || semaphore == SEM_FAILED {
                return fail(uc, DARWIN_EINVAL, u32::MAX);
            }
            let result = forward(uc, bionic!("sem_trywait"), [semaphore, 0, 0, 0]);
            translate_errno_on_error(uc, result)
        })
        .unwrap(),
    );
    function(
        "sem_post",
        handler!(|uc, args| {
            let semaphore = args.u32();
            if semaphore == 0 || semaphore == SEM_FAILED {
                return fail(uc, DARWIN_EINVAL, u32::MAX);
            }
            forward(uc, bionic!("sem_post"), [semaphore, 0, 0, 0])
        })
        .unwrap(),
    );
}

fn with_table<ResultValue>(work: impl FnOnce(&mut SemaphoreTable) -> ResultValue) -> ResultValue {
    let mut guard = SEMAPHORES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(guard.get_or_insert_with(SemaphoreTable::default))
}

fn fail(uc: &Uc, darwin_code: u32, return_value: u32) -> Ret {
    let slot = uc.get_data().errno_slot;
    if slot != 0 {
        mem().write_u32(slot, darwin_code);
    }
    Ret::U32(return_value)
}

fn translate_errno_on_error(uc: &Uc, result: Ret) -> Ret {
    if matches!(result, Ret::U32(u32::MAX)) {
        let slot = uc.get_data().errno_slot;
        if slot != 0 {
            let linux_code = mem().read_u32(slot) as i32;
            mem().write_u32(slot, darwin_errno(linux_code) as u32);
        }
    }
    result
}
