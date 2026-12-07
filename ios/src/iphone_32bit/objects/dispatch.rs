//! Grand Central Dispatch bridge for 32-bit games using the 64-bit host queues.
//!
//! Used by `functions` (for `dispatch_*` calls) and `wire` (for `_dispatch_main_q` and
//! `_dispatch_source_type_timer` data imports). Uses `bridge::in_wrapper_scope`,
//! `functions::{block_to_host, Ctx}`, `crate::iphone_32bit::apple` handle tables, and
//! `crate::loader::symbols`.
//!
//! Queues, groups, and timer sources cross as handles while guest blocks cross as host
//! block wrappers. `dispatch_once` runs on Apple's 32-bit predicate, releasing the guest
//! lock while waiting on another thread.
//!
//! Main parts, in order: constants, synchronization state, queue and timing entry points,
//! dispatch source and group entry points, `dispatch_once`, and private lookup helpers.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Condvar, Mutex};

use crate::iphone_32bit::apple::{handle_to_guest, handle_to_host};
use crate::loader::symbols;

use super::bridge::in_wrapper_scope;
use super::functions::{block_to_host, block_to_host_with_signature, Ctx};

const BLOCK_INVOKE_OFFSET: u32 = 12;
const ONCE_NOT_STARTED: i32 = 0;
const ONCE_RUNNING: i32 = 1;
const ONCE_DONE: i32 = !0;

static ONCE_WAIT: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

type Words<'a> = &'a dyn Fn(u32) -> u32;

/// `_dispatch_main_q`: the guest handle of the host's main queue (the data
/// symbol's address is the queue, as `dispatch_get_main_queue()` takes it).
pub fn main_queue() -> u32 {
    let host = symbols::lookup("__dispatch_main_q").map(|symbol| symbol.0).unwrap_or(0);
    handle_to_guest(host)
}

pub fn global_queue(_: &Ctx, words: Words) -> Result<u64, String> {
    let get: extern "C" fn(i64, u64) -> usize =
        unsafe { std::mem::transmute(host_function("dispatch_get_global_queue")?) };
    Ok(u64::from(handle_to_guest(get(
        words(0) as i32 as i64,
        u64::from(words(1)),
    ))))
}

/// `dispatch_queue_create(label, attr)`: no attribute is serial, any is concurrent.
pub fn queue_create(_: &Ctx, words: Words) -> Result<u64, String> {
    let create: extern "C" fn(usize, usize) -> usize =
        unsafe { std::mem::transmute(host_function("dispatch_queue_create")?) };
    Ok(u64::from(handle_to_guest(create(0, words(1) as usize))))
}

/// `dispatch_async(queue, block)`: the host's queue copies the host block,
/// which keeps a reference to the guest block until it has run.
pub fn run_async(context: &Ctx, words: Words) -> Result<u64, String> {
    let queue = queue_to_host(words(0))?;
    let send: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_async")?) };
    in_wrapper_scope(context.g, || {
        send(queue, block_to_host(context, words(1))?);
        Ok(0)
    })
}

/// `dispatch_sync(queue, block)`: runs on the queue's turn; the wait lets go
/// of the guest lock.
pub fn run_sync(context: &Ctx, words: Words) -> Result<u64, String> {
    let queue = queue_to_host(words(0))?;
    let send: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_sync")?) };
    in_wrapper_scope(context.g, || {
        let block = block_to_host(context, words(1))?;
        context.g.without_guest_lock(&mut || send(queue, block));
        Ok(0)
    })
}

/// `dispatch_barrier_async(queue, block)`.
pub fn barrier_async(context: &Ctx, words: Words) -> Result<u64, String> {
    let queue = queue_to_host(words(0))?;
    let send: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_barrier_async")?) };
    in_wrapper_scope(context.g, || {
        send(queue, block_to_host(context, words(1))?);
        Ok(0)
    })
}

/// `dispatch_barrier_sync(queue, block)`.
pub fn barrier_sync(context: &Ctx, words: Words) -> Result<u64, String> {
    let queue = queue_to_host(words(0))?;
    let send: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_barrier_sync")?) };
    in_wrapper_scope(context.g, || {
        let block = block_to_host(context, words(1))?;
        context.g.without_guest_lock(&mut || send(queue, block));
        Ok(0)
    })
}

/// `dispatch_apply(iterations, queue, block)` where `block` takes one `size_t` index.
pub fn apply(context: &Ctx, words: Words) -> Result<u64, String> {
    let iterations = words(0) as usize;
    let queue = queue_or_default(words(1))?;
    let send: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_apply")?) };
    in_wrapper_scope(context.g, || {
        let block = block_to_host_with_signature(context, words(2), c"v@?I")?;
        context.g.without_guest_lock(&mut || send(iterations, queue, block));
        Ok(0)
    })
}

/// `_dispatch_source_type_timer`: the guest handle of the host's timer type
/// (`DISPATCH_SOURCE_TYPE_TIMER` is that data symbol's address).
pub fn timer_type() -> u32 {
    let host = symbols::lookup("__dispatch_source_type_timer")
        .map(|symbol| symbol.0)
        .unwrap_or(0);
    handle_to_guest(host)
}

/// `dispatch_get_current_queue()`: the queue running the current block.
pub fn current_queue(_: &Ctx, _: Words) -> Result<u64, String> {
    let get: extern "C" fn() -> usize = unsafe { std::mem::transmute(host_function("dispatch_get_current_queue")?) };
    Ok(u64::from(handle_to_guest(get())))
}

/// `dispatch_time(when, delta)`: both 64-bit, the result too.
pub fn time(_: &Ctx, words: Words) -> Result<u64, String> {
    let make: extern "C" fn(u64, i64) -> u64 = unsafe { std::mem::transmute(host_function("dispatch_time")?) };
    Ok(make(pair(words, 0), pair(words, 2) as i64))
}

/// `dispatch_after(when, queue, block)`.
pub fn after(context: &Ctx, words: Words) -> Result<u64, String> {
    let queue = queue_to_host(words(2))?;
    let send: extern "C" fn(u64, usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_after")?) };
    in_wrapper_scope(context.g, || {
        send(pair(words, 0), queue, block_to_host(context, words(3))?);
        Ok(0)
    })
}

/// `dispatch_suspend` on a queue or source.
pub fn suspend(_: &Ctx, words: Words) -> Result<u64, String> {
    let call: extern "C" fn(usize) = unsafe { std::mem::transmute(host_function("dispatch_suspend")?) };
    call(object_to_host(words(0), "object")?);
    Ok(0)
}

/// `dispatch_resume` on a queue or source.
pub fn resume(_: &Ctx, words: Words) -> Result<u64, String> {
    let call: extern "C" fn(usize) = unsafe { std::mem::transmute(host_function("dispatch_resume")?) };
    call(object_to_host(words(0), "object")?);
    Ok(0)
}

/// `dispatch_source_create(type, handle, mask, queue)`: the host's timer
/// sources (other types answer NULL, as the host layer does).
pub fn source_create(_: &Ctx, words: Words) -> Result<u64, String> {
    let create: extern "C" fn(usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(host_function("dispatch_source_create")?) };
    let source = create(
        handle_to_host(words(0)),
        words(1) as usize,
        words(2) as usize,
        queue_or_default(words(3))?,
    );
    Ok(u64::from(handle_to_guest(source)))
}

pub fn source_set_event_handler(context: &Ctx, words: Words) -> Result<u64, String> {
    let source = object_to_host(words(0), "source")?;
    let set: extern "C" fn(usize, usize) =
        unsafe { std::mem::transmute(host_function("dispatch_source_set_event_handler")?) };
    in_wrapper_scope(context.g, || {
        let block = if words(1) == 0 {
            0
        } else {
            block_to_host(context, words(1))?
        };
        set(source, block);
        Ok(0)
    })
}

/// `dispatch_source_set_timer(source, start, interval, leeway)`: three 64-bit values.
pub fn source_set_timer(_: &Ctx, words: Words) -> Result<u64, String> {
    let source = object_to_host(words(0), "source")?;
    let set: extern "C" fn(usize, u64, u64, u64) =
        unsafe { std::mem::transmute(host_function("dispatch_source_set_timer")?) };
    set(source, pair(words, 1), pair(words, 3), pair(words, 5));
    Ok(0)
}

pub fn group_create(_: &Ctx, _: Words) -> Result<u64, String> {
    let create: extern "C" fn() -> usize = unsafe { std::mem::transmute(host_function("dispatch_group_create")?) };
    Ok(u64::from(handle_to_guest(create())))
}

pub fn group_enter(_: &Ctx, words: Words) -> Result<u64, String> {
    let enter: extern "C" fn(usize) = unsafe { std::mem::transmute(host_function("dispatch_group_enter")?) };
    enter(object_to_host(words(0), "group")?);
    Ok(0)
}

pub fn group_leave(_: &Ctx, words: Words) -> Result<u64, String> {
    let leave: extern "C" fn(usize) = unsafe { std::mem::transmute(host_function("dispatch_group_leave")?) };
    leave(object_to_host(words(0), "group")?);
    Ok(0)
}

/// `dispatch_group_wait(group, timeout)`: the wait lets go of the guest lock,
/// which the group's blocks need. A long: 0, or non-zero when timed out.
pub fn group_wait(context: &Ctx, words: Words) -> Result<u64, String> {
    let group = object_to_host(words(0), "group")?;
    let wait: extern "C" fn(usize, u64) -> isize =
        unsafe { std::mem::transmute(host_function("dispatch_group_wait")?) };
    let mut result = 0;
    context
        .g
        .without_guest_lock(&mut || result = wait(group, pair(words, 1)));
    Ok(u64::from(result as i32 as u32))
}

/// `dispatch_group_notify(group, queue, block)` and `dispatch_group_async(group, queue, block)`.
pub fn group_notify(context: &Ctx, words: Words) -> Result<u64, String> {
    group_send(context, words, "dispatch_group_notify")
}

pub fn group_async(context: &Ctx, words: Words) -> Result<u64, String> {
    group_send(context, words, "dispatch_group_async")
}

/// `dispatch_set_target_queue(object, queue)`.
pub fn set_target_queue(_: &Ctx, words: Words) -> Result<u64, String> {
    let target = object_to_host(words(0), "object")?;
    let queue = queue_or_default(words(1))?;
    let set: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(host_function("dispatch_set_target_queue")?) };
    set(target, queue);
    Ok(0)
}

/// `dispatch_walltime(when, delta)`: reads a 32-bit `struct timespec` (or null) and returns a 64-bit time.
pub fn walltime(context: &Ctx, words: Words) -> Result<u64, String> {
    let make: extern "C" fn(*const libc::timespec, i64) -> u64 =
        unsafe { std::mem::transmute(host_function("dispatch_walltime")?) };
    let when_address = words(0);
    let delta = pair(words, 1) as i64;
    if when_address == 0 {
        return Ok(make(std::ptr::null(), delta));
    }
    let timestamp = libc::timespec {
        tv_sec: context.word(when_address) as i32 as libc::time_t,
        tv_nsec: context.word(when_address + 4) as i32 as libc::c_long,
    };
    Ok(make(&timestamp, delta))
}

/// `dispatch_semaphore_create(value)`.
pub fn semaphore_create(_: &Ctx, words: Words) -> Result<u64, String> {
    let create: extern "C" fn(i64) -> usize =
        unsafe { std::mem::transmute(host_function("dispatch_semaphore_create")?) };
    Ok(u64::from(handle_to_guest(create(i64::from(words(0) as i32)))))
}

/// `dispatch_semaphore_signal(semaphore)`.
pub fn semaphore_signal(_: &Ctx, words: Words) -> Result<u64, String> {
    let semaphore = object_to_host(words(0), "semaphore")?;
    let signal: extern "C" fn(usize) -> i64 =
        unsafe { std::mem::transmute(host_function("dispatch_semaphore_signal")?) };
    Ok(u64::from(signal(semaphore) as i32 as u32))
}

/// `dispatch_semaphore_wait(semaphore, timeout)`: releases the guest lock while blocked.
pub fn semaphore_wait(context: &Ctx, words: Words) -> Result<u64, String> {
    let semaphore = object_to_host(words(0), "semaphore")?;
    let wait: extern "C" fn(usize, u64) -> i64 =
        unsafe { std::mem::transmute(host_function("dispatch_semaphore_wait")?) };
    let mut result = 0;
    context
        .g
        .without_guest_lock(&mut || result = wait(semaphore, pair(words, 1)));
    Ok(u64::from(result as i32 as u32))
}

pub fn source_set_cancel_handler(context: &Ctx, words: Words) -> Result<u64, String> {
    let source = object_to_host(words(0), "source")?;
    let set: extern "C" fn(usize, usize) =
        unsafe { std::mem::transmute(host_function("dispatch_source_set_cancel_handler")?) };
    in_wrapper_scope(context.g, || {
        let block = if words(1) == 0 {
            0
        } else {
            block_to_host(context, words(1))?
        };
        set(source, block);
        Ok(0)
    })
}

pub fn source_cancel(_: &Ctx, words: Words) -> Result<u64, String> {
    let source = object_to_host(words(0), "source")?;
    let cancel: extern "C" fn(usize) = unsafe { std::mem::transmute(host_function("dispatch_source_cancel")?) };
    cancel(source);
    Ok(0)
}

pub fn source_testcancel(_: &Ctx, words: Words) -> Result<u64, String> {
    let source = object_to_host(words(0), "source")?;
    let test: extern "C" fn(usize) -> isize =
        unsafe { std::mem::transmute(host_function("dispatch_source_testcancel")?) };
    Ok(u64::from(test(source) as i32 as u32))
}

pub fn source_get_data(_: &Ctx, words: Words) -> Result<u64, String> {
    let source = object_to_host(words(0), "source")?;
    let get: extern "C" fn(usize) -> u64 = unsafe { std::mem::transmute(host_function("dispatch_source_get_data")?) };
    Ok(u64::from(get(source) as u32))
}

/// `dispatch_once(predicate, block)`, matching `apple_system::mach`: 0 = not yet,
/// 1 = running, ~0 = done.
pub fn once(context: &Ctx, words: Words) -> Result<u64, String> {
    let (predicate, block) = (words(0), words(1));
    run_once(context, predicate, || {
        context.g.call(context.word(block + BLOCK_INVOKE_OFFSET), &[block])
    })
}

/// `dispatch_once_f(predicate, context, function)`.
pub fn once_function(context: &Ctx, words: Words) -> Result<u64, String> {
    let (predicate, argument, callback) = (words(0), words(1), words(2));
    run_once(context, predicate, || context.g.call(callback, &[argument]))
}

fn run_once(context: &Ctx, predicate: u32, action: impl FnOnce() -> Result<u64, String>) -> Result<u64, String> {
    let state = unsafe { &*(context.g.host_address(predicate) as *const AtomicI32) };
    if state.load(Ordering::Acquire) == ONCE_DONE {
        return Ok(0);
    }
    if state
        .compare_exchange(ONCE_NOT_STARTED, ONCE_RUNNING, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let ran = action();
        let _guard = ONCE_WAIT.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.store(ONCE_DONE, Ordering::Release);
        ONCE_WAIT.1.notify_all();
        return ran.map(|_| 0);
    }
    context.g.without_guest_lock(&mut || {
        let mut guard = ONCE_WAIT.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while state.load(Ordering::Acquire) != ONCE_DONE {
            guard = ONCE_WAIT.1.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    });
    Ok(0)
}

fn host_function(name: &str) -> Result<usize, String> {
    symbols::lookup(&format!("_{name}"))
        .map(|symbol| symbol.0)
        .ok_or_else(|| format!("the host layer has no {name}"))
}

fn queue_to_host(guest: u32) -> Result<usize, String> {
    match handle_to_host(guest) {
        0 => Err(format!("{guest:#x} is not a dispatch queue")),
        queue => Ok(queue),
    }
}

/// A 64-bit argument from two words, low first (Apple's packed rule).
fn pair(words: Words, first: u32) -> u64 {
    u64::from(words(first)) | u64::from(words(first + 1)) << 32
}

/// A queue argument where 0 means the default (a global queue).
fn queue_or_default(guest: u32) -> Result<usize, String> {
    if guest == 0 {
        Ok(0)
    } else {
        queue_to_host(guest)
    }
}

/// The host object (queue, source, group) behind a guest handle.
fn object_to_host(guest: u32, what: &str) -> Result<usize, String> {
    match handle_to_host(guest) {
        0 => Err(format!("{guest:#x} is not a dispatch {what}")),
        object => Ok(object),
    }
}

fn group_send(context: &Ctx, words: Words, name: &str) -> Result<u64, String> {
    let (group, queue) = (object_to_host(words(0), "group")?, queue_to_host(words(1))?);
    let send: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute(host_function(name)?) };
    in_wrapper_scope(context.g, || {
        send(group, queue, block_to_host(context, words(2))?);
        Ok(0)
    })
}
