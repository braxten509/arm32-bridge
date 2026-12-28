//! Mach thread control: `thread_suspend`, `thread_resume`, `thread_get_state`, `thread_set_state`.
//!
//! Used by `super::mach::{exception_delivery, thread_state}`, `super::threads` (which avoids the
//! suspend signal), and garbage collectors such as Mono's Boehm GC. Uses `super::host_errno`,
//! `super::mach::register_state`, Linux futexes, and a private real-time signal handler.
//!
//! Main parts, in order: Mach return constants, static suspension `TABLE`, futex and signal
//! helpers, `thread_suspend`/`thread_resume`/`thread_get_state`/`thread_set_state`, and tests.

use super::mach::register_state::{
    capture_self_general, capture_self_neon_bytes, decode_general_state, decode_neon_state, encode_exception_state,
    encode_general_state, encode_neon_state, read_context_registers, write_general_to_context, write_neon_to_context,
    ARM_EXCEPTION_STATE64, ARM_EXCEPTION_STATE64_COUNT, ARM_NEON_STATE64, ARM_NEON_STATE64_COUNT, ARM_THREAD_STATE,
    ARM_THREAD_STATE64, ARM_THREAD_STATE64_COUNT, GENERAL_REGISTER_COUNT, NEON_WORD_COUNT,
};
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

const KERN_SUCCESS: i32 = 0;
const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_FAILURE: i32 = 5;
const KERN_RESOURCE_SHORTAGE: i32 = 6;

/// One second of waiting: a thread that has not stopped by then blocks the signal, as helper
/// threads of the graphics driver do, and would never answer.
const STOP_POLLS: usize = 20;

const FUTEX_WAIT_PRIVATE: i32 = 128;
const FUTEX_WAKE_PRIVATE: i32 = 129;

struct Slot {
    /// The thread this slot is for while it is suspended (0: free).
    tid: AtomicI32,
    count: AtomicU32,
    /// `STOPPED` while the thread sits in the handler with its registers saved.
    stopped: AtomicU32,
    /// Set to 1 to let the thread go.
    go: AtomicU32,
    /// 1 when `thread_set_state` wrote general registers the thread must take on resuming.
    changed: AtomicU32,
    /// 1 when `thread_set_state` wrote NEON registers the thread must take on resuming.
    neon_changed: AtomicU32,
    registers: [AtomicU64; GENERAL_REGISTER_COUNT],
    neon: [AtomicU64; NEON_WORD_COUNT],
    neon_control: AtomicU64,
    fault_address: AtomicU64,
    syndrome: AtomicU32,
}

/// What `Slot::stopped` says: not stopped yet, stopped, or that nobody waits for the stop any more.
const RUNNING: u32 = 0;
const STOPPED: u32 = 1;
const GIVEN_UP: u32 = 2;

const SLOTS: usize = 512;
static TABLE: [Slot; SLOTS] = [const {
    Slot {
        tid: AtomicI32::new(0),
        count: AtomicU32::new(0),
        stopped: AtomicU32::new(0),
        go: AtomicU32::new(0),
        changed: AtomicU32::new(0),
        neon_changed: AtomicU32::new(0),
        registers: [const { AtomicU64::new(0) }; GENERAL_REGISTER_COUNT],
        neon: [const { AtomicU64::new(0) }; NEON_WORD_COUNT],
        neon_control: AtomicU64::new(0),
        fault_address: AtomicU64::new(0),
        syndrome: AtomicU32::new(0),
    }
}; SLOTS];
/// One suspend or resume at a time (the handler itself takes no locks).
static LOCK: Mutex<()> = Mutex::new(());

fn find(tid: i32) -> Option<&'static Slot> {
    TABLE.iter().find(|slot| slot.tid.load(Ordering::Acquire) == tid)
}

/// A slot no thread has, or one left behind by a thread that never stopped and has ended since.
fn free_slot() -> Option<&'static Slot> {
    find(0).or_else(|| {
        TABLE
            .iter()
            .find(|slot| slot.count.load(Ordering::Acquire) == 0 && !alive(slot.tid.load(Ordering::Acquire)))
    })
}

/// The signal Mach thread_suspend stops threads with; other pickers skip it.
pub(crate) fn suspend_signal() -> i32 {
    libc::SIGRTMIN() + 9
}

pub(crate) fn wake(word: &AtomicU32) {
    wake_some(word, i32::MAX);
}

/// Wakes at most `threads` of those that sleep on `word`, and says how many it woke.
pub(super) fn wake_some(word: &AtomicU32, threads: i32) -> i32 {
    unsafe { libc::syscall(libc::SYS_futex, word.as_ptr(), FUTEX_WAKE_PRIVATE, threads) as i32 }
}

/// Sleeps while `word` is `value`. False, with the reason in `errno`, when nobody woke it.
pub(crate) fn wait_while(word: &AtomicU32, value: u32, timeout: Option<&libc::timespec>) -> bool {
    let timeout = timeout.map_or(std::ptr::null(), |duration| duration as *const libc::timespec);
    unsafe { libc::syscall(libc::SYS_futex, word.as_ptr(), FUTEX_WAIT_PRIVATE, value, timeout) == 0 }
}

pub(super) fn alive(tid: i32) -> bool {
    unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, 0) == 0 }
}

/// Waits until `word` stops being `value`; false if the thread ends, or after `polls` waits.
fn wait_for_thread(word: &AtomicU32, value: u32, tid: i32, polls: usize) -> bool {
    let poll = libc::timespec {
        tv_sec: 0,
        tv_nsec: 50_000_000,
    };
    for _ in 0..polls {
        if word.load(Ordering::Acquire) != value {
            return true;
        }
        if !alive(tid) {
            return false;
        }
        wait_while(word, value, Some(&poll));
    }
    word.load(Ordering::Acquire) != value
}

/// Returns the current Mach suspend count for `thread_id` (0 if running).
pub(crate) fn suspend_count(thread_id: i32) -> u32 {
    find(thread_id).map_or(0, |slot| slot.count.load(Ordering::Acquire))
}

extern "C" fn on_suspend(_signal: i32, _info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let errno = unsafe { *super::host_errno() };
    let tid = unsafe { libc::gettid() };
    if let Some(slot) = find(tid) {
        let registers = unsafe { read_context_registers(context as *const libc::ucontext_t) };
        for (index, &value) in registers.general.iter().enumerate() {
            slot.registers[index].store(value, Ordering::Relaxed);
        }
        for (index, &value) in registers.neon_words.iter().enumerate() {
            slot.neon[index].store(value, Ordering::Relaxed);
        }
        slot.neon_control.store(
            u64::from(registers.fpsr) | (u64::from(registers.fpcr) << 32),
            Ordering::Relaxed,
        );
        slot.fault_address.store(registers.fault_address, Ordering::Relaxed);
        slot.syndrome.store(registers.syndrome, Ordering::Relaxed);
        let answered = slot
            .stopped
            .compare_exchange(RUNNING, STOPPED, Ordering::AcqRel, Ordering::Acquire);
        if answered.is_err() {
            // Too late: the thread that asked has gone on without this one.
            unsafe { *super::host_errno() = errno };
            return;
        }
        wake(&slot.stopped);
        while slot.go.load(Ordering::Acquire) == 0 {
            wait_while(&slot.go, 0, None);
        }
        if slot.changed.swap(0, Ordering::AcqRel) != 0 {
            unsafe { apply_registers(slot, context as *mut libc::ucontext_t) };
        }
        if slot.neon_changed.swap(0, Ordering::AcqRel) != 0 {
            unsafe { apply_neon_registers(slot, context as *mut libc::ucontext_t) };
        }
        slot.stopped.store(RUNNING, Ordering::Release);
        wake(&slot.stopped);
    }
    unsafe { *super::host_errno() = errno };
}

fn install_handler() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_suspend as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(suspend_signal(), &action, std::ptr::null_mut());
    });
}

pub(crate) extern "C" fn thread_suspend(port: u32) -> i32 {
    let tid = port as i32;
    if tid <= 0 || !alive(tid) {
        return KERN_INVALID_ARGUMENT;
    }
    install_handler();
    let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let slot = match find(tid) {
        Some(slot) => slot,
        None => match free_slot() {
            Some(slot) => {
                slot.tid.store(tid, Ordering::Release);
                slot
            }
            None => return KERN_RESOURCE_SHORTAGE,
        },
    };
    if slot.count.fetch_add(1, Ordering::AcqRel) > 0 {
        return KERN_SUCCESS;
    }
    slot.go.store(0, Ordering::Release);
    slot.changed.store(0, Ordering::Release);
    slot.neon_changed.store(0, Ordering::Release);
    slot.stopped.store(RUNNING, Ordering::Release);
    if tid == unsafe { libc::gettid() } {
        // Suspending itself: the handler runs right away and waits for a resume.
        drop(guard);
        unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, suspend_signal()) };
        return KERN_SUCCESS;
    }
    let sent = unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, suspend_signal()) } == 0;
    let stopped = sent && wait_for_thread(&slot.stopped, RUNNING, tid, STOP_POLLS);
    // A thread that stops only now either still counts or finds `GIVEN_UP` and goes on. Its slot stays
    // its own, so that it never meets another thread's stop.
    let gave_up = || {
        slot.stopped
            .compare_exchange(RUNNING, GIVEN_UP, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    };
    if !stopped && gave_up() {
        slot.count.store(0, Ordering::Release);
        return KERN_INVALID_ARGUMENT;
    }
    KERN_SUCCESS
}

pub(crate) extern "C" fn thread_resume(port: u32) -> i32 {
    let tid = port as i32;
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(slot) = find(tid).filter(|slot| slot.count.load(Ordering::Acquire) > 0) else {
        return KERN_FAILURE;
    };
    if slot.count.fetch_sub(1, Ordering::AcqRel) > 1 {
        return KERN_SUCCESS;
    }
    slot.go.store(1, Ordering::Release);
    wake(&slot.go);
    wait_for_thread(&slot.stopped, STOPPED, tid, usize::MAX);
    slot.tid.store(0, Ordering::Release);
    KERN_SUCCESS
}

fn copy_slot_state(slot: &Slot, flavor: i32, out: *mut u32) {
    match flavor {
        ARM_THREAD_STATE64 | ARM_THREAD_STATE => {
            let mut general = [0u64; GENERAL_REGISTER_COUNT];
            for (index, target) in general.iter_mut().enumerate() {
                *target = slot.registers[index].load(Ordering::Relaxed);
            }
            let mut words = [0u32; ARM_THREAD_STATE64_COUNT as usize];
            encode_general_state(&general, &mut words);
            unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), out, words.len()) };
        }
        ARM_NEON_STATE64 => {
            let mut neon = [0u64; NEON_WORD_COUNT];
            for (index, target) in neon.iter_mut().enumerate() {
                *target = slot.neon[index].load(Ordering::Relaxed);
            }
            let packed = slot.neon_control.load(Ordering::Relaxed);
            let mut words = [0u32; ARM_NEON_STATE64_COUNT as usize];
            encode_neon_state(&neon, packed as u32, (packed >> 32) as u32, &mut words);
            unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), out, words.len()) };
        }
        ARM_EXCEPTION_STATE64 => {
            let mut words = [0u32; ARM_EXCEPTION_STATE64_COUNT as usize];
            encode_exception_state(
                slot.fault_address.load(Ordering::Relaxed),
                slot.syndrome.load(Ordering::Relaxed),
                &mut words,
            );
            unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), out, words.len()) };
        }
        _ => {}
    }
}

fn capture_self_state(flavor: i32, state: *mut u32, needed: u32, count: *mut u32) -> i32 {
    match flavor {
        ARM_THREAD_STATE64 | ARM_THREAD_STATE => {
            let general = capture_self_general();
            let mut words = [0u32; ARM_THREAD_STATE64_COUNT as usize];
            encode_general_state(&general, &mut words);
            unsafe {
                let target = if flavor == ARM_THREAD_STATE {
                    *state = ARM_THREAD_STATE64 as u32;
                    *state.add(1) = ARM_THREAD_STATE64_COUNT;
                    state.add(2)
                } else {
                    state
                };
                std::ptr::copy_nonoverlapping(words.as_ptr(), target, words.len());
                *count = needed;
            }
            KERN_SUCCESS
        }
        ARM_NEON_STATE64 => {
            let bytes = capture_self_neon_bytes();
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), state as *mut u8, bytes.len());
                *count = needed;
            }
            KERN_SUCCESS
        }
        ARM_EXCEPTION_STATE64 => {
            let mut words = [0u32; ARM_EXCEPTION_STATE64_COUNT as usize];
            encode_exception_state(0, 0, &mut words);
            unsafe {
                std::ptr::copy_nonoverlapping(words.as_ptr(), state, words.len());
                *count = needed;
            }
            KERN_SUCCESS
        }
        _ => KERN_INVALID_ARGUMENT,
    }
}

/// Registers of a suspended, faulting, self, or running thread.
pub(crate) extern "C" fn thread_get_state(port: u32, flavor: i32, state: *mut u32, count: *mut u32) -> i32 {
    if state.is_null() || count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    if let Some(status) = super::mach::get_faulting_thread_state(port, flavor, state, count) {
        return status;
    }
    let (needed, out) = match flavor {
        ARM_THREAD_STATE64 => (ARM_THREAD_STATE64_COUNT, state),
        ARM_THREAD_STATE => (ARM_THREAD_STATE64_COUNT + 2, unsafe { state.add(2) }),
        ARM_NEON_STATE64 => (ARM_NEON_STATE64_COUNT, state),
        ARM_EXCEPTION_STATE64 => (ARM_EXCEPTION_STATE64_COUNT, state),
        _ => return KERN_INVALID_ARGUMENT,
    };
    if unsafe { *count } < needed {
        return KERN_INVALID_ARGUMENT;
    }
    let tid = port as i32;
    if tid == unsafe { libc::gettid() } {
        return capture_self_state(flavor, state, needed, count);
    }
    let suspended = find(tid).is_some_and(|slot| slot.stopped.load(Ordering::Acquire) == STOPPED);
    if !suspended && thread_suspend(port) != KERN_SUCCESS {
        return KERN_INVALID_ARGUMENT;
    }
    match find(tid) {
        Some(slot) => copy_slot_state(slot, flavor, out),
        None => return KERN_INVALID_ARGUMENT,
    }
    if !suspended {
        thread_resume(port);
    }
    if flavor == ARM_THREAD_STATE {
        unsafe {
            *state = ARM_THREAD_STATE64 as u32;
            *state.add(1) = ARM_THREAD_STATE64_COUNT;
        }
    }
    unsafe { *count = needed };
    KERN_SUCCESS
}

/// Gives a stopped or faulting thread new registers, which it takes when it resumes.
pub(crate) extern "C" fn thread_set_state(port: u32, flavor: i32, state: *const u32, count: u32) -> i32 {
    if state.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    if let Some(status) = super::mach::set_faulting_thread_state(port, flavor, state, count) {
        return status;
    }
    let tid = port as i32;
    if tid == unsafe { libc::gettid() } {
        return KERN_INVALID_ARGUMENT;
    }
    let (resolved_flavor, needed, given) = match flavor {
        ARM_THREAD_STATE64 => (ARM_THREAD_STATE64, ARM_THREAD_STATE64_COUNT, state),
        // The unified form starts with the flavor and word count of what follows.
        ARM_THREAD_STATE if count >= 2 && unsafe { *state } == ARM_THREAD_STATE64 as u32 => {
            (ARM_THREAD_STATE64, ARM_THREAD_STATE64_COUNT + 2, unsafe {
                state.add(2)
            })
        }
        ARM_NEON_STATE64 => (ARM_NEON_STATE64, ARM_NEON_STATE64_COUNT, state),
        _ => return KERN_INVALID_ARGUMENT,
    };
    if count < needed {
        return KERN_INVALID_ARGUMENT;
    }
    let suspended = find(tid).is_some_and(|slot| slot.stopped.load(Ordering::Acquire) == STOPPED);
    if !suspended && thread_suspend(port) != KERN_SUCCESS {
        return KERN_INVALID_ARGUMENT;
    }
    let Some(slot) = find(tid) else {
        return KERN_INVALID_ARGUMENT;
    };
    if resolved_flavor == ARM_THREAD_STATE64 {
        let slice = unsafe { std::slice::from_raw_parts(given, ARM_THREAD_STATE64_COUNT as usize) };
        let decoded = decode_general_state(slice);
        for (index, &value) in decoded.iter().enumerate() {
            slot.registers[index].store(value, Ordering::Relaxed);
        }
        slot.changed.store(1, Ordering::Release);
    } else {
        let slice = unsafe { std::slice::from_raw_parts(given, ARM_NEON_STATE64_COUNT as usize) };
        let (neon, fpsr, fpcr) = decode_neon_state(slice);
        for (index, &value) in neon.iter().enumerate() {
            slot.neon[index].store(value, Ordering::Relaxed);
        }
        slot.neon_control
            .store(u64::from(fpsr) | (u64::from(fpcr) << 32), Ordering::Relaxed);
        slot.neon_changed.store(1, Ordering::Release);
    }
    if !suspended {
        thread_resume(port);
    }
    KERN_SUCCESS
}

/// Writes the slot's general registers into the interrupted thread's context.
unsafe fn apply_registers(slot: &Slot, context: *mut libc::ucontext_t) {
    let mut general = [0u64; GENERAL_REGISTER_COUNT];
    for (index, target) in general.iter_mut().enumerate() {
        *target = slot.registers[index].load(Ordering::Relaxed);
    }
    write_general_to_context(&general, context);
}

/// Writes the slot's NEON registers into the interrupted thread's context.
unsafe fn apply_neon_registers(slot: &Slot, context: *mut libc::ucontext_t) {
    let mut neon = [0u64; NEON_WORD_COUNT];
    for (index, target) in neon.iter_mut().enumerate() {
        *target = slot.neon[index].load(Ordering::Relaxed);
    }
    let packed = slot.neon_control.load(Ordering::Relaxed);
    write_neon_to_context(&neon, packed as u32, (packed >> 32) as u32, context);
}

#[cfg(feature = "own_tests")]
mod tests {
    use crate::apple::shared::test_gate::HANG_LIMIT;
    use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};

    /// Whether the thread is parked in the suspend handler, `count` suspends deep.
    fn parked(port: u32, count: u32) -> bool {
        let slot = super::find(port as i32);
        super::suspend_count(port as i32) == count
            && slot.is_some_and(|slot| slot.stopped.load(Ordering::Acquire) == super::STOPPED)
    }

    fn function(name: &str) -> usize {
        let mut registry = crate::loader::symbols::Registry::default();
        crate::apple_system::register(&mut registry);
        registry.get(name).unwrap().0
    }

    /// Garbage collectors (Mono's Boehm GC) stop each thread with thread_suspend,
    /// read its registers with thread_get_state, then let it go with thread_resume.
    #[own_test]
    fn suspended_threads_stop_and_show_their_registers() {
        let suspend: extern "C" fn(u32) -> i32 = unsafe { std::mem::transmute(function("thread_suspend")) };
        let resume: extern "C" fn(u32) -> i32 = unsafe { std::mem::transmute(function("thread_resume")) };
        let get_state: extern "C" fn(u32, i32, *mut u64, *mut u32) -> i32 =
            unsafe { std::mem::transmute(function("thread_get_state")) };
        let mach_thread_self: extern "C" fn() -> u32 = unsafe { std::mem::transmute(function("mach_thread_self")) };

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        static PORT: AtomicI32 = AtomicI32::new(0);
        static STACK: AtomicUsize = AtomicUsize::new(0);
        static STOP: AtomicI32 = AtomicI32::new(0);
        // Futex words, so a suspended thread never holds a lock the test needs.
        static STARTED: AtomicU32 = AtomicU32::new(0);
        let (ended, end) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let local = 0u64;
            STACK.store(&local as *const u64 as usize, Ordering::SeqCst);
            PORT.store(mach_thread_self() as i32, Ordering::SeqCst);
            STARTED.store(1, Ordering::SeqCst);
            super::wake(&STARTED);
            while STOP.load(Ordering::Relaxed) == 0 {
                COUNTER.fetch_add(1, Ordering::Relaxed);
            }
            ended.send(()).unwrap();
        });
        let limit = libc::timespec {
            tv_sec: HANG_LIMIT.as_secs() as _,
            tv_nsec: 0,
        };
        super::wait_while(&STARTED, 0, Some(&limit));
        assert_eq!(STARTED.load(Ordering::SeqCst), 1, "hung: the thread never started");
        let port = PORT.load(Ordering::SeqCst) as u32;
        assert_eq!(resume(port), 5, "resuming a running thread worked");
        assert_eq!(suspend(port), 0, "thread_suspend failed");
        assert_eq!(suspend(port), 0, "a second thread_suspend failed");
        let stopped_at = COUNTER.load(Ordering::SeqCst);
        assert!(parked(port, 2), "thread_suspend returned before the thread stopped");
        assert_eq!(
            COUNTER.load(Ordering::SeqCst),
            stopped_at,
            "the thread kept running while suspended"
        );

        let mut state = [0u64; 34];
        let mut count = 68u32;
        assert_eq!(
            get_state(port, 6, state.as_mut_ptr(), &mut count),
            0,
            "thread_get_state failed"
        );
        assert_eq!(count, 68);
        let (sp, pc) = (state[31] as usize, state[32]);
        let stack = STACK.load(Ordering::SeqCst);
        assert!(
            sp <= stack && stack - sp < 64 * 1024,
            "sp {sp:#x} is not near the thread's stack {stack:#x}"
        );
        assert_ne!(pc, 0);
        let mut small = 10u32;
        assert_eq!(
            get_state(port, 6, state.as_mut_ptr(), &mut small),
            4,
            "a too-small state buffer was accepted"
        );

        assert_eq!(resume(port), 0);
        assert!(parked(port, 1), "one resume undid two suspends");
        assert_eq!(
            COUNTER.load(Ordering::SeqCst),
            stopped_at,
            "the thread ran after one of two resumes"
        );
        assert_eq!(resume(port), 0);
        // The thread has to run again to see this and end.
        STOP.store(1, Ordering::SeqCst);
        end.recv_timeout(HANG_LIMIT)
            .expect("hung: the resumed thread never ran");
        worker.join().unwrap();
    }
}
