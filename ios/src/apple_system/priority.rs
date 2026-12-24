//! `getpriority` and `setpriority` as an iPhone app sees them.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` and the system's thread priorities.
//!
//! An app starts at priority 0, can only lower itself, and can see no other process. Darwin's
//! extra "background" states are remembered so they read back.
//!
//! Main parts, in order: Darwin numbers, the remembered state, `register`, the two entry points,
//! and helpers.

use crate::apple_system::host_errno;
use crate::loader::symbols::Registry;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const PRIO_PROCESS: i32 = 0;
const PRIO_PGRP: i32 = 1;
const PRIO_USER: i32 = 2;
const PRIO_DARWIN_THREAD: i32 = 3;
const PRIO_DARWIN_PROCESS: i32 = 4;
const PRIO_DARWIN_BG: i32 = 0x1000;
const LOWEST_NICE: i32 = -20;
const HIGHEST_NICE: i32 = 20;
/// The user every iPhone app runs as.
const APPLE_MOBILE_USER: u32 = 501;

static NICE: AtomicI32 = AtomicI32::new(0);
static PROCESS_IN_BACKGROUND: AtomicBool = AtomicBool::new(false);

thread_local! {
    static THREAD_IN_BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("getpriority", get_priority as usize);
    registry.function("setpriority", set_priority as usize);
}

/// Adjusts the process nice value by `increment` and returns the new value, or `-1` on error.
pub(crate) fn adjust_nice(increment: i32) -> i32 {
    let current = NICE.load(Ordering::SeqCst);
    let target = current.saturating_add(increment).clamp(LOWEST_NICE, HIGHEST_NICE);
    if set_priority(PRIO_PROCESS, 0, target) != 0 {
        unsafe {
            if *host_errno() == libc::EACCES {
                *host_errno() = libc::EPERM;
            }
        }
        return -1;
    }
    NICE.load(Ordering::SeqCst)
}

/// Leaves errno alone on success, as callers tell a priority of -1 from a failure by it.
extern "C" fn get_priority(which: i32, who: u32) -> i32 {
    match which {
        PRIO_PROCESS | PRIO_PGRP | PRIO_USER | PRIO_DARWIN_PROCESS if !is_this_app(which, who) => refused(libc::ESRCH),
        PRIO_PROCESS | PRIO_PGRP | PRIO_USER => NICE.load(Ordering::SeqCst),
        PRIO_DARWIN_PROCESS => i32::from(PROCESS_IN_BACKGROUND.load(Ordering::SeqCst)),
        PRIO_DARWIN_THREAD if who == 0 => i32::from(THREAD_IN_BACKGROUND.get()),
        _ => refused(libc::EINVAL),
    }
}

extern "C" fn set_priority(which: i32, who: u32, value: i32) -> i32 {
    match which {
        PRIO_PROCESS | PRIO_PGRP | PRIO_USER => {
            if !is_this_app(which, who) {
                return refused(libc::ESRCH);
            }
            let value = value.clamp(LOWEST_NICE, HIGHEST_NICE);
            let before = NICE.load(Ordering::SeqCst);
            if value < before {
                return refused(libc::EACCES);
            }
            if value > before {
                NICE.store(value, Ordering::SeqCst);
                lower_every_thread(value);
            }
            0
        }
        PRIO_DARWIN_THREAD | PRIO_DARWIN_PROCESS => {
            if value != 0 && value != PRIO_DARWIN_BG {
                return refused(libc::EINVAL);
            }
            if which == PRIO_DARWIN_THREAD {
                if who != 0 {
                    return refused(libc::EINVAL);
                }
                THREAD_IN_BACKGROUND.set(value != 0);
            } else {
                if !is_this_app(which, who) {
                    return refused(libc::ESRCH);
                }
                PROCESS_IN_BACKGROUND.store(value != 0, Ordering::SeqCst);
            }
            0
        }
        _ => refused(libc::EINVAL),
    }
}

fn is_this_app(which: i32, who: u32) -> bool {
    who == 0
        || match which {
            PRIO_PGRP => who == unsafe { libc::getpgrp() } as u32,
            PRIO_USER => who == APPLE_MOBILE_USER,
            _ => who == unsafe { libc::getpid() } as u32,
        }
}

/// Linux keeps a priority per thread; Apple's process priority covers them all.
fn lower_every_thread(value: i32) {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return;
    };
    for task in tasks.flatten() {
        if let Some(thread) = task.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) {
            unsafe {
                let mut current: libc::sched_param = std::mem::zeroed();
                // Real-time threads (sound) keep their own scheduling.
                if libc::sched_getparam(thread as i32, &mut current) == 0 && current.sched_priority == 0 {
                    libc::setpriority(libc::PRIO_PROCESS, thread, value);
                }
            }
        }
    }
}

fn refused(host_error: i32) -> i32 {
    unsafe { *host_errno() = host_error };
    -1
}
