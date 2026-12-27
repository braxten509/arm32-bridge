//! Apple thread creation, attributes, cancellable `pthread_join`, and Mach thread numbers.
//!
//! Used by `super::{mod, threads_tests}`, `crate::loader::run`, and `crate::apple::core_data::run_loop`. Uses
//! `super::cancellation` for cancellable joins and thread-end cleanup, `crate::apple_system::host`
//! for scheduling parameter helpers, and `crate::loader::symbols` for registration.
//!
//! Per-thread data keys, thread names and priorities are in `super::{specific_data, names, scheduling}`.
//!
//! Main parts, in order: host C imports, Apple thread constants, join and thread-start state
//! types, `register`, public `note_this_thread`, super-visible wrappers, and private helpers.

use super::cancellation::{blocking, forget_cancel, register_thread_end};
use super::scheduling::{pthread_attr_setschedpolicy, HOST_SCHED_OTHER};
use crate::apple_system::near::Quiet;
use crate::apple_system::{host, signals, suspend};
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

extern "C" {
    fn pthread_attr_getdetachstate(attr: *const libc::pthread_attr_t, state: *mut i32) -> i32;
    fn pthread_atfork(prepare: usize, parent: usize, child: usize) -> i32;
    fn pthread_getattr_np(thread: libc::pthread_t, attr: *mut libc::pthread_attr_t) -> i32;
}

const APPLE_PTHREAD_CREATE_DETACHED: i32 = 2;
pub(super) const APPLE_PAGE_SIZE: usize = 16384;
pub(super) const HOST_MIN_STACK_SIZE: usize = 128 * 1024;
const FUTEX_WAIT_PRIVATE: i32 = 128;
const FUTEX_WAKE_PRIVATE: i32 = 129;
const FALLBACK_THREAD_ID_TAG: u32 = 0x4000_0000;

/// Shared state for a helper-driven `pthread_join` so callers can cancel while waiting.
#[derive(Default)]
struct JoinState {
    /// Set to `1` once the helper thread's host `pthread_join` returns.
    done: AtomicU32,
    result: AtomicI32,
    value: AtomicUsize,
}

/// Startup envelope passed to `thread_entry` so the child registers its thread ID before running.
struct ThreadStart {
    entry: usize,
    argument: usize,
    noted: Arc<(Mutex<bool>, Condvar)>,
    /// A new thread holds back the same signals as the one that starts it.
    blocked_signals: u32,
}

/// Forgets a detached thread's number when the thread ends (a joinable one keeps it until joined).
struct NotedThread;

impl Drop for NotedThread {
    fn drop(&mut self) {
        let current = unsafe { libc::pthread_self() };
        if is_detached(current) {
            forget_thread_id(current, unsafe { libc::gettid() as u32 });
        }
    }
}

static JOINS: Mutex<Option<HashMap<usize, Arc<JoinState>>>> = Mutex::new(None);

/// Maps each thread's `pthread_t` to its Mach thread port number (its Linux thread ID).
///
/// Games compare these numbers to tell threads apart, so another thread's number must never
/// collide with the calling thread's own ID.
static THREAD_IDS: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);

/// Works on the table of thread numbers, which a garbage collector asks while it has other threads
/// stopped: none of those may have the lock then.
fn with_thread_ids<R>(work: impl FnOnce(&mut HashMap<usize, u32>) -> R) -> R {
    let _quiet = Quiet::new();
    let mut table = THREAD_IDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(table.get_or_insert_with(Default::default))
}

/// Records the calling thread's Linux thread ID under its `pthread_t` and returns that ID.
pub fn note_this_thread() -> u32 {
    super::atomics_and_jumps::record_current_stack_bounds();
    thread_local! {
        static AT_END: NotedThread = const { NotedThread };
    }
    // Sets up the drop below; a thread already ending has had it.
    let _ = AT_END.try_with(|_| ());
    let thread_id = unsafe { libc::gettid() as u32 };
    let current = unsafe { libc::pthread_self() } as usize;
    with_thread_ids(|table| table.insert(current, thread_id));
    thread_id
}

/// Registers pthread creation, join, attribute, scheduling, and number symbols.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! passthrough {
        ($($name:ident),* $(,)?) => { $( registry.function(stringify!($name), libc::$name as usize); )* };
    }
    passthrough!(
        pthread_attr_init,
        pthread_attr_destroy,
        pthread_attr_getstacksize,
        pthread_equal,
        pthread_exit,
    );
    registry.function("pthread_self", ios_pthread_self as usize);
    registry.function("pthread_threadid_np", pthread_thread_number as usize);
    registry.function("pthread_join", ios_pthread_join as usize);
    registry.function("pthread_detach", ios_pthread_detach as usize);
    registry.function("pthread_attr_setstacksize", attributes_set_stack_size as usize);
    registry.function("pthread_atfork", pthread_atfork as usize);
    registry.function("pthread_get_stackaddr_np", get_stack_address as usize);
    registry.function("pthread_attr_setschedparam", host::pthread_attr_setschedparam as usize);
    registry.function("pthread_attr_getschedparam", host::pthread_attr_getschedparam as usize);
    registry.function("pthread_create", ios_pthread_create as usize);
    registry.function("pthread_attr_setdetachstate", attributes_set_detach_state as usize);
    registry.function("pthread_mach_thread_np", pthread_mach_thread_number as usize);
    registry.function("pthread_from_mach_thread_np", pthread_from_mach_thread_number as usize);
}

/// Joins `thread` through a helper thread and futex so the wait stays cancellable.
///
/// If the caller is cancelled before `thread` exits, the helper finishes joining and preserves
/// the exit value for any later join on the same handle.
pub(super) extern "C" fn ios_pthread_join(thread: libc::pthread_t, value: *mut *mut libc::c_void) -> i32 {
    if unsafe { libc::pthread_equal(thread, libc::pthread_self()) } != 0 {
        return libc::EDEADLK;
    }
    let thread_id = noted_thread_id(thread);
    let (join, start_helper) = {
        let mut joins = JOINS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let joins = joins.get_or_insert_with(Default::default);
        match joins.get(&(thread as usize)) {
            Some(join) => (join.clone(), false),
            None => {
                let join = Arc::new(JoinState::default());
                joins.insert(thread as usize, join.clone());
                (join, true)
            }
        }
    };
    if start_helper {
        let helper = join.clone();
        std::thread::spawn(move || {
            let mut output: *mut libc::c_void = std::ptr::null_mut();
            let result = unsafe { libc::pthread_join(thread, &mut output) };
            helper.value.store(output as usize, Ordering::SeqCst);
            helper.result.store(result, Ordering::SeqCst);
            helper.done.store(1, Ordering::SeqCst);
            unsafe { libc::syscall(libc::SYS_futex, helper.done.as_ptr(), FUTEX_WAKE_PRIVATE, i32::MAX) };
        });
    }
    while join.done.load(Ordering::SeqCst) == 0 {
        blocking(|| unsafe {
            libc::syscall(
                libc::SYS_futex,
                join.done.as_ptr(),
                FUTEX_WAIT_PRIVATE,
                0,
                std::ptr::null::<libc::timespec>(),
            )
        });
    }
    JOINS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .map(|table| table.remove(&(thread as usize)));
    if !value.is_null() {
        unsafe { *value = join.value.load(Ordering::SeqCst) as *mut libc::c_void };
    }
    let result = join.result.load(Ordering::SeqCst);
    if let (0, Some(thread_id)) = (result, thread_id) {
        forget_thread_id(thread, thread_id);
    }
    result
}

/// `pthread_detach`; a thread that has already ended takes its number with it.
extern "C" fn ios_pthread_detach(thread: libc::pthread_t) -> i32 {
    let thread_id = noted_thread_id(thread);
    let result = unsafe { libc::pthread_detach(thread) };
    if let (0, Some(thread_id)) = (result, thread_id) {
        let running = unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), thread_id, 0) } == 0;
        if !running {
            forget_thread_id(thread, thread_id);
        }
    }
    result
}

pub(super) extern "C" fn pthread_mach_thread_number(thread: libc::pthread_t) -> u32 {
    if unsafe { libc::pthread_equal(thread, libc::pthread_self()) } != 0 {
        return note_this_thread();
    }
    if let Some(thread_id) = noted_thread_id(thread) {
        return thread_id;
    }
    crate::log!(
        "pthread_mach_thread_np: thread {:#x} was not started through this layer; giving a made-up number",
        thread as usize
    );
    FALLBACK_THREAD_ID_TAG | (thread as usize as u32 >> 4)
}

/// The `pthread_t` behind a Mach thread number, or null when no live thread noted here has it.
extern "C" fn pthread_from_mach_thread_number(number: u32) -> libc::pthread_t {
    if number == unsafe { libc::gettid() as u32 } {
        return ios_pthread_self();
    }
    if !suspend::alive(number as i32) {
        return 0;
    }
    thread_numbered(number)
}

/// The noted thread with this number, or 0.
pub(super) fn thread_numbered(number: u32) -> libc::pthread_t {
    with_thread_ids(|table| {
        let noted = table.iter().find(|(_, &noted)| noted == number);
        noted.map_or(0, |(&thread, _)| thread as libc::pthread_t)
    })
}

/// `pthread_threadid_np`: the thread's system-wide number (the calling thread's
/// for a null `thread`); returns an error number.
pub(super) extern "C" fn pthread_thread_number(thread: libc::pthread_t, number: *mut u64) -> i32 {
    if number.is_null() {
        return libc::EINVAL;
    }
    let own = thread as usize == 0 || unsafe { libc::pthread_equal(thread, libc::pthread_self()) } != 0;
    let thread_id = if own {
        Some(note_this_thread())
    } else {
        noted_thread_id(thread)
    };
    match thread_id {
        Some(thread_id) => {
            unsafe { *number = u64::from(thread_id) };
            0
        }
        None => libc::ESRCH,
    }
}

pub(super) extern "C" fn ios_pthread_create(
    thread: *mut libc::pthread_t,
    attributes: *const libc::pthread_attr_t,
    entry: usize,
    argument: usize,
) -> i32 {
    let noted = Arc::new((Mutex::new(false), Condvar::new()));
    let boxed = Box::into_raw(Box::new(ThreadStart {
        entry,
        argument,
        noted: noted.clone(),
        blocked_signals: signals::remembered_mask(),
    }));
    let mut result = unsafe { libc::pthread_create(thread, attributes, thread_entry, boxed as *mut _) };
    if result == libc::EPERM && !attributes.is_null() {
        // Android refuses real-time scheduling to apps; retry with normal priority on a copy.
        let mut normal = unsafe { *attributes };
        let priority = libc::sched_param { sched_priority: 0 };
        unsafe {
            pthread_attr_setschedpolicy(&mut normal, HOST_SCHED_OTHER);
            host::pthread_attr_setschedparam(&mut normal, &priority);
        }
        result = unsafe { libc::pthread_create(thread, &normal, thread_entry, boxed as *mut _) };
        static LOGGED: AtomicBool = AtomicBool::new(false);
        if result == 0 && !LOGGED.swap(true, Ordering::Relaxed) {
            crate::log!(
                "threads: a game thread asked for real-time priority, which Android keeps from apps; it runs at normal priority"
            );
        }
    }
    if result != 0 {
        drop(unsafe { Box::from_raw(boxed) });
    } else {
        let mut done = noted.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while !*done {
            done = noted.1.wait(done).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
    crate::log!("game started a thread (result {result})");
    result
}

extern "C" fn attributes_set_detach_state(attributes: *mut libc::pthread_attr_t, apple_state: i32) -> i32 {
    let state = if apple_state == APPLE_PTHREAD_CREATE_DETACHED {
        libc::PTHREAD_CREATE_DETACHED
    } else {
        libc::PTHREAD_CREATE_JOINABLE
    };
    unsafe { libc::pthread_attr_setdetachstate(attributes, state) }
}

/// Accepts whole 16 KiB Apple pages from 16 KiB up, raising to the host minimum when needed.
extern "C" fn attributes_set_stack_size(attributes: *mut libc::pthread_attr_t, size: usize) -> i32 {
    if size < APPLE_PAGE_SIZE || !size.is_multiple_of(APPLE_PAGE_SIZE) {
        return libc::EINVAL;
    }
    match unsafe { libc::pthread_attr_setstacksize(attributes, size) } {
        0 => 0,
        _ => unsafe { libc::pthread_attr_setstacksize(attributes, size.max(HOST_MIN_STACK_SIZE)) },
    }
}

/// `pthread_get_stackaddr_np`: returns the top (highest address) of `thread`'s stack.
extern "C" fn get_stack_address(thread: libc::pthread_t) -> usize {
    stack_bounds(thread).map_or(0, |(_, top)| top)
}

/// The lowest address of a thread's stack and the address just past its highest.
///
/// The lowest is the first one on a line of 16 KiB, as every stack's is on an iPhone. .NET rounds
/// it down to such a line and counts the size up from there: with any other start it overlooks
/// what lies near the top, and throws away objects only that part still names.
pub(super) fn stack_bounds(thread: libc::pthread_t) -> Option<(usize, usize)> {
    unsafe {
        let mut attributes: libc::pthread_attr_t = std::mem::zeroed();
        if pthread_getattr_np(thread, &mut attributes) != 0 {
            return None;
        }
        let (mut low, mut size) = (std::ptr::null_mut(), 0usize);
        libc::pthread_attr_getstack(&attributes, &mut low, &mut size);
        libc::pthread_attr_destroy(&mut attributes);
        let low = low as usize;
        Some((low.next_multiple_of(APPLE_PAGE_SIZE), low + size))
    }
}

/// The main thread's stack, as [`stack_bounds`] answers it.
pub(crate) fn main_stack() -> Option<(usize, usize)> {
    match crate::apple::core_data::run_loop::main_thread_id() {
        0 => None,
        thread => stack_bounds(thread as libc::pthread_t),
    }
}

fn is_detached(thread: libc::pthread_t) -> bool {
    unsafe {
        let mut attributes: libc::pthread_attr_t = std::mem::zeroed();
        if pthread_getattr_np(thread, &mut attributes) != 0 {
            return false;
        }
        let mut state = libc::PTHREAD_CREATE_JOINABLE;
        pthread_attr_getdetachstate(&attributes, &mut state);
        libc::pthread_attr_destroy(&mut attributes);
        state == libc::PTHREAD_CREATE_DETACHED
    }
}

/// Drops `thread`'s number, unless a newer thread has the same handle by now.
fn forget_thread_id(thread: libc::pthread_t, thread_id: u32) {
    with_thread_ids(|table| {
        if table.get(&(thread as usize)) == Some(&thread_id) {
            table.remove(&(thread as usize));
        }
    });
}

fn noted_thread_id(thread: libc::pthread_t) -> Option<u32> {
    with_thread_ids(|table| table.get(&(thread as usize)).copied())
}

/// `pthread_self` that also notes the thread, so that a handle the game passes to
/// another thread can be looked up, whoever started the thread (a dispatch queue's).
extern "C" fn ios_pthread_self() -> libc::pthread_t {
    thread_local! {
        static NOTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !NOTED.replace(true) {
        note_this_thread();
    }
    unsafe { libc::pthread_self() }
}

extern "C" fn thread_entry(start: *mut libc::c_void) -> *mut libc::c_void {
    let start = unsafe { Box::from_raw(start as *mut ThreadStart) };
    signals::remember_mask(start.blocked_signals);
    note_this_thread();
    let current = unsafe { libc::pthread_self() } as usize;
    forget_cancel(current);
    register_thread_end(current);
    *start.noted.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    start.noted.1.notify_all();
    let game_entry: extern "C" fn(*mut libc::c_void) -> *mut libc::c_void = unsafe { std::mem::transmute(start.entry) };
    game_entry(start.argument as *mut _)
}
