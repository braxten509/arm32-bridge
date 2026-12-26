//! Darwin's signals on the system's: numbers, masks, interval timers, and the handlers a game sets.
//!
//! Used by `super::register`, `super::signal_calls` (`sigaction`, `raise`, `pthread_kill` and the like) and
//! `super::signal_sets`. Uses `crate::loader::symbols` and the system's signals.
//!
//! Signal numbers, sets and structures are Darwin's. Crash signals keep the layer's own handlers,
//! which pass a fault in the game's own code on to the game's handler (.NET games turn a read of
//! nothing into an error they catch). The other signals' handlers are installed for real.
//!
//! Main parts, in order: Darwin numbers, structures, handler table, `register`, the entry points,
//! handler delivery, and the signal number translations.

use crate::apple_system::host_errno;
use crate::apple_system::mach::register_state::{
    read_context_registers, write_general_to_context, write_neon_to_context, GENERAL_REGISTER_COUNT, NEON_WORD_COUNT,
};
use crate::loader::symbols::Registry;
use std::cell::Cell;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::OnceLock;

pub(super) const SIG_DFL: usize = 0;
pub(super) const SIG_IGN: usize = 1;
pub(super) const SIG_ERROR: usize = usize::MAX;

/// Darwin has signals 1 to 31.
pub(super) const SIGNAL_COUNT: i32 = 32;
const SIGILL: i32 = 4;
const SIGTRAP: i32 = 5;
const SIGABRT: i32 = 6;
const SIGFPE: i32 = 8;
const SIGKILL: i32 = 9;
const SIGBUS: i32 = 10;
const SIGSEGV: i32 = 11;
const SIGSYS: i32 = 12;
const SIGPIPE: i32 = 13;
const SIGURG: i32 = 16;
const SIGSTOP: i32 = 17;
const SIGCONT: i32 = 19;
const SIGCHLD: i32 = 20;
const SIGIO: i32 = 23;
const SIGWINCH: i32 = 28;
const SIGINFO: i32 = 29;

/// Signals whose blocking and handlers are only remembered: the bridge keeps the crash signals, and
/// nothing here sends `SIGPIPE` (a closed socket answers with an error, as `SO_NOSIGPIPE` asks).
pub(super) const HOST_OWNED: u32 =
    bit(SIGILL) | bit(SIGTRAP) | bit(SIGABRT) | bit(SIGFPE) | bit(SIGBUS) | bit(SIGSEGV) | bit(SIGSYS) | bit(SIGPIPE);

pub(super) const APPLE_SIG_BLOCK: i32 = 1;
pub(super) const APPLE_SIG_UNBLOCK: i32 = 2;
pub(super) const APPLE_SIG_SETMASK: i32 = 3;

const APPLE_SA_ONSTACK: i32 = 0x1;
const APPLE_SA_RESTART: i32 = 0x2;
const APPLE_SA_RESETHAND: i32 = 0x4;
const APPLE_SA_NODEFER: i32 = 0x10;
const APPLE_SA_SIGINFO: i32 = 0x40;

/// `ITIMER_REAL`, `_VIRTUAL` and `_PROF` are 0, 1 and 2 on both systems.
const TIMER_KINDS: std::ops::RangeInclusive<i32> = 0..=2;
/// The longest timer Darwin accepts, in seconds.
const TIMER_MAXIMUM_SECONDS: i64 = 100_000_000;
const MICROSECONDS_PER_SECOND: i32 = 1_000_000;

/// Darwin's `siginfo_t`, `ucontext_t` and arm64 `mcontext`, in 8-byte words.
const SIGINFO_WORDS: usize = 13;
const UCONTEXT_WORDS: usize = 7;
const MACHINE_CONTEXT_WORDS: usize = 102;
/// Where the registers start in the `mcontext`, after the exception state.
const MACHINE_REGISTERS_WORD: usize = 2;
/// `v0` to `v31`, right after `x0` to `x30`, the stack pointer, the program counter and the flags.
const MACHINE_VECTORS_WORD: usize = MACHINE_REGISTERS_WORD + GENERAL_REGISTER_COUNT;
const MACHINE_VECTOR_STATUS_WORD: usize = MACHINE_VECTORS_WORD + NEON_WORD_COUNT;

/// Linux's `SEGV_ACCERR`: there is memory, but it may not be used this way.
const LINUX_SEGV_ACCESS_ERROR: i32 = 2;
/// How many faults given to the game are written in the log.
const LOGGED_FAULTS: u32 = 20;

/// Darwin's `struct sigaction`.
#[repr(C)]
#[derive(Clone, Copy)]
struct AppleAction {
    handler: usize,
    mask: u32,
    flags: i32,
}

/// Darwin's `struct timeval` (its microseconds are 32 bits wide).
#[repr(C)]
#[derive(Clone, Copy)]
struct AppleTimeValue {
    seconds: i64,
    microseconds: i32,
    padding: i32,
}

/// Darwin's `struct itimerval`.
#[repr(C)]
#[derive(Clone, Copy)]
struct AppleTimer {
    interval: AppleTimeValue,
    value: AppleTimeValue,
}

#[repr(C, align(16))]
struct MachineContext([u64; MACHINE_CONTEXT_WORDS]);

static HANDLERS: [AtomicUsize; SIGNAL_COUNT as usize] = [const { AtomicUsize::new(SIG_DFL) }; SIGNAL_COUNT as usize];
static MASKS: [AtomicU32; SIGNAL_COUNT as usize] = [const { AtomicU32::new(0) }; SIGNAL_COUNT as usize];
static FLAGS: [AtomicI32; SIGNAL_COUNT as usize] = [const { AtomicI32::new(0) }; SIGNAL_COUNT as usize];

thread_local! {
    /// The host-owned signals this thread believes it blocked.
    static REMEMBERED: Cell<u32> = const { Cell::new(0) };
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("sigprocmask", change_mask as usize);
    registry.function("pthread_sigmask", thread_signal_mask as usize);
    registry.function("setitimer", set_timer as usize);
    registry.function("getitimer", get_timer as usize);
}

/// Whether a handler for this Darwin signal is installed for real.
pub(crate) fn has_host_handler(signal: i32) -> bool {
    (1..SIGNAL_COUNT).contains(&signal) && !is_fixed(signal) && bit(signal) & HOST_OWNED == 0
}

/// Whether a Darwin signal can't have a handler.
pub(super) fn is_fixed(signal: i32) -> bool {
    matches!(signal, SIGKILL | SIGSTOP)
}

/// Whether an app without a handler for this signal goes on when it comes.
pub(super) fn does_nothing_by_itself(signal: i32) -> bool {
    matches!(signal, SIGURG | SIGCONT | SIGCHLD | SIGIO | SIGWINCH | SIGINFO)
}

/// `sigaction` for a signal with a handler for real.
pub(crate) fn host_action(signal: i32, new: usize, old: *mut u8) -> i32 {
    let new = unsafe { (new as *const AppleAction).as_ref().copied() };
    let before = action_of(signal);
    if let Some(new) = new {
        if !install(signal, new) {
            return -1;
        }
    }
    if !old.is_null() {
        unsafe { (old as *mut AppleAction).write_unaligned(before) };
    }
    0
}

/// `sigaction` for a signal whose handler is only remembered.
pub(crate) fn remembered_action(signal: i32, new: usize, old: *mut u8) -> i32 {
    let before = action_of(signal);
    if let Some(&new) = unsafe { (new as *const AppleAction).as_ref() } {
        remember(signal, new);
    }
    if !old.is_null() {
        unsafe { (old as *mut AppleAction).write_unaligned(before) };
    }
    0
}

/// `signal` for a signal whose handler is only remembered.
pub(crate) fn remembered_handler(signal: i32, handler: usize) -> usize {
    let before = action_of(signal).handler;
    remember(
        signal,
        AppleAction {
            handler,
            mask: 0,
            flags: APPLE_SA_RESTART,
        },
    );
    before
}

/// `signal` for a signal with a handler for real: BSD's version restarts interrupted calls.
pub(crate) fn host_handler(signal: i32, handler: usize) -> usize {
    let before = action_of(signal).handler;
    let new = AppleAction {
        handler,
        mask: 0,
        flags: APPLE_SA_RESTART,
    };
    if install(signal, new) {
        before
    } else {
        SIG_ERROR
    }
}

/// Calls the handler of a crash signal the game sends to its own thread; false when it has none.
/// It gets no registers: nothing went wrong, and the thread goes on after it.
pub(super) fn call_remembered_handler(signal: i32) -> bool {
    if !(1..SIGNAL_COUNT).contains(&signal) || bit(signal) & HOST_OWNED == 0 {
        return false;
    }
    let action = action_of(signal);
    if action.handler == SIG_DFL || action.handler == SIG_IGN {
        return false;
    }
    if action.flags & APPLE_SA_RESETHAND != 0 {
        HANDLERS[signal as usize].store(SIG_DFL, Ordering::SeqCst);
    }
    if action.flags & APPLE_SA_SIGINFO != 0 {
        let mut registers: libc::ucontext_t = unsafe { std::mem::zeroed() };
        let information = [signal as u64, sent_by_user(), 0, 0];
        unsafe { call_with_context(action.handler, information, &mut registers) };
    } else {
        let handler: extern "C" fn(i32) = unsafe { std::mem::transmute(action.handler) };
        handler(signal);
    }
    true
}

/// The `si_code` and `si_pid` of a signal the game sends itself.
fn sent_by_user() -> u64 {
    const SI_USER: u64 = 0x10001;
    SI_USER | (unsafe { libc::getpid() } as u64) << 32
}

/// Whether the calling thread holds this signal back.
pub(super) fn is_blocked(signal: i32) -> bool {
    current_mask() & bit(signal) != 0
}

/// The signals this thread only believes it blocked, which a thread it starts takes over.
pub(super) fn remembered_mask() -> u32 {
    REMEMBERED.get()
}

/// Gives a new thread the mask of [`remembered_mask`].
pub(super) fn remember_mask(mask: u32) {
    REMEMBERED.set(mask);
}

/// `sigprocmask` on Darwin's 32-bit sets, for the calling thread.
pub(super) extern "C" fn change_mask(how: i32, set: *const u32, old: *mut u32) -> i32 {
    match update_mask(how, set, old) {
        Ok(()) => 0,
        Err(host_error) => refused(host_error),
    }
}

/// `pthread_sigmask` on Darwin's 32-bit sets: returns 0 or an Apple error without changing errno.
extern "C" fn thread_signal_mask(how: i32, set: *const u32, old: *mut u32) -> i32 {
    let saved_errno = unsafe { *host_errno() };
    let result = match update_mask(how, set, old) {
        Ok(()) => 0,
        Err(host_error) => crate::apple_system::io::apple_errno(host_error),
    };
    unsafe { *host_errno() = saved_errno };
    result
}

/// The calling thread's mask as a Darwin set.
fn current_mask() -> u32 {
    let mut host: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut host) };
    (1..SIGNAL_COUNT)
        .filter(|&signal| bit(signal) & HOST_OWNED == 0)
        .filter(|&signal| host_signal(signal).is_some_and(|number| unsafe { libc::sigismember(&host, number) } == 1))
        .fold(REMEMBERED.get(), |mask, signal| mask | bit(signal))
}

fn update_mask(how: i32, set: *const u32, old: *mut u32) -> Result<(), i32> {
    let current = current_mask();
    if let Some(&given) = unsafe { set.as_ref() } {
        let given = given & !(bit(SIGKILL) | bit(SIGSTOP));
        let next = match how {
            APPLE_SIG_BLOCK => current | given,
            APPLE_SIG_UNBLOCK => current & !given,
            APPLE_SIG_SETMASK => given,
            _ => return Err(libc::EINVAL),
        };
        REMEMBERED.set(next & HOST_OWNED);
        let block = host_set(next & !HOST_OWNED);
        let unblock = host_set(current & !next & !HOST_OWNED);
        unsafe {
            libc::pthread_sigmask(libc::SIG_BLOCK, &block, std::ptr::null_mut());
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &unblock, std::ptr::null_mut());
        }
    }
    if !old.is_null() {
        unsafe { *old = current };
    }
    Ok(())
}

extern "C" fn set_timer(which: i32, new: *const AppleTimer, old: *mut AppleTimer) -> i32 {
    if !TIMER_KINDS.contains(&which) {
        return refused(libc::EINVAL);
    }
    let Some(new) = (unsafe { new.as_ref() }) else {
        return if old.is_null() { 0 } else { get_timer(which, old) };
    };
    let (Some(interval), Some(value)) = (host_time(new.interval), host_time(new.value)) else {
        return refused(libc::EINVAL);
    };
    let host = libc::itimerval {
        it_interval: interval,
        it_value: value,
    };
    let mut before: libc::itimerval = unsafe { std::mem::zeroed() };
    if unsafe { libc::setitimer(which as _, &host, &mut before) } != 0 {
        return -1;
    }
    if !old.is_null() {
        unsafe { old.write(apple_timer(&before)) };
    }
    0
}

extern "C" fn get_timer(which: i32, out: *mut AppleTimer) -> i32 {
    if !TIMER_KINDS.contains(&which) {
        return refused(libc::EINVAL);
    }
    if out.is_null() {
        return refused(libc::EFAULT);
    }
    let mut host: libc::itimerval = unsafe { std::mem::zeroed() };
    if unsafe { libc::getitimer(which as _, &mut host) } != 0 {
        return -1;
    }
    unsafe { out.write(apple_timer(&host)) };
    0
}

fn host_time(time: AppleTimeValue) -> Option<libc::timeval> {
    let valid = (0..=TIMER_MAXIMUM_SECONDS).contains(&time.seconds)
        && (0..MICROSECONDS_PER_SECOND).contains(&time.microseconds);
    valid.then_some(libc::timeval {
        tv_sec: time.seconds as _,
        tv_usec: time.microseconds as _,
    })
}

fn apple_timer(host: &libc::itimerval) -> AppleTimer {
    let apple = |time: &libc::timeval| AppleTimeValue {
        seconds: time.tv_sec as i64,
        microseconds: time.tv_usec as i32,
        padding: 0,
    };
    AppleTimer {
        interval: apple(&host.it_interval),
        value: apple(&host.it_value),
    }
}

fn action_of(signal: i32) -> AppleAction {
    let index = signal as usize;
    AppleAction {
        handler: HANDLERS[index].load(Ordering::SeqCst),
        mask: MASKS[index].load(Ordering::SeqCst),
        flags: FLAGS[index].load(Ordering::SeqCst),
    }
}

/// The handler a signal has now.
pub(crate) fn handler_of(signal: i32) -> usize {
    action_of(signal).handler
}

fn remember(signal: i32, new: AppleAction) {
    let index = signal as usize;
    MASKS[index].store(new.mask, Ordering::SeqCst);
    FLAGS[index].store(new.flags, Ordering::SeqCst);
    // Last: a signal that comes now must not meet the new handler with the old flags.
    HANDLERS[index].store(new.handler, Ordering::SeqCst);
}

/// Records the game's action and gives the system the matching one.
fn install(signal: i32, new: AppleAction) -> bool {
    let Some(host) = host_signal(signal) else {
        refused(libc::EINVAL);
        return false;
    };
    // What the system (or Android's Java runtime) had set, for when the game wants none of its own.
    static BEFORE: [OnceLock<libc::sigaction>; SIGNAL_COUNT as usize] =
        [const { OnceLock::new() }; SIGNAL_COUNT as usize];
    let before = BEFORE[signal as usize].get_or_init(|| unsafe {
        let mut before: libc::sigaction = std::mem::zeroed();
        libc::sigaction(host, std::ptr::null(), &mut before);
        before
    });
    remember(signal, new);
    if new.handler == SIG_DFL {
        return unsafe { libc::sigaction(host, before, std::ptr::null_mut()) == 0 };
    }
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = match new.handler {
        SIG_IGN => libc::SIG_IGN,
        _ => deliver as *const () as usize,
    };
    action.sa_flags = libc::SA_SIGINFO;
    if new.flags & APPLE_SA_ONSTACK != 0 {
        action.sa_flags |= libc::SA_ONSTACK;
    }
    if new.flags & APPLE_SA_RESTART != 0 {
        action.sa_flags |= libc::SA_RESTART;
    }
    if new.flags & APPLE_SA_NODEFER != 0 {
        action.sa_flags |= libc::SA_NODEFER;
    }
    action.sa_mask = host_set(new.mask & !HOST_OWNED);
    unsafe { libc::sigaction(host, &action, std::ptr::null_mut()) == 0 }
}

/// Runs in signal context: calls the game's handler with Darwin's number and structures.
extern "C" fn deliver(host: i32, _info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let error = unsafe { *host_errno() };
    if let Some(signal) = (1..SIGNAL_COUNT).find(|&signal| host_signal(signal) == Some(host)) {
        let action = action_of(signal);
        if action.handler != SIG_DFL && action.handler != SIG_IGN {
            if action.flags & APPLE_SA_RESETHAND != 0 {
                HANDLERS[signal as usize].store(SIG_DFL, Ordering::SeqCst);
                unsafe { libc::signal(host, libc::SIG_DFL) };
            }
            if action.flags & APPLE_SA_SIGINFO != 0 {
                let information = [signal as u64, sent_by_user(), 0, 0];
                unsafe { call_with_context(action.handler, information, context as *mut libc::ucontext_t) };
            } else {
                let handler: extern "C" fn(i32) = unsafe { std::mem::transmute(action.handler) };
                handler(signal);
            }
        }
    }
    unsafe { *host_errno() = error };
}

/// Calls the handler the game set for a fault in its own code; false when it has none.
///
/// Runs in signal context. The handler may move the thread elsewhere.
///
/// Faults in the layer's or the system's code stay crashes: the game could not go on after them.
/// An abort can't be handled, only heard of, so it stays one too.
pub(crate) fn hand_fault_to_game(host: i32, details: *const libc::siginfo_t, context: *mut libc::c_void) -> bool {
    if details.is_null() || context.is_null() {
        return false;
    }
    let context = context as *mut libc::ucontext_t;
    let (code, fault, place) = unsafe {
        let place = (*context).uc_mcontext.pc;
        ((*details).si_code, (*details).si_addr() as u64, place)
    };
    // `raise` and `kill` send codes of 0 and below.
    if code <= 0 || !crate::loader::images::is_game_code(place as usize) {
        return false;
    }
    let (signal, darwin_code) = match host {
        // Darwin's `SIGSEGV` is for places with no memory, `SIGBUS` for memory that may not be used so.
        libc::SIGSEGV if code == LINUX_SEGV_ACCESS_ERROR => (SIGBUS, 1),
        libc::SIGSEGV => (SIGSEGV, 2),
        libc::SIGBUS => (SIGBUS, 1),
        libc::SIGILL => (SIGILL, 2),
        libc::SIGFPE => (SIGFPE, 1),
        libc::SIGTRAP => (SIGTRAP, 0),
        _ => return false,
    };
    let action = action_of(signal);
    if action.handler == SIG_DFL || action.handler == SIG_IGN {
        return false;
    }
    static LOGGED: AtomicU32 = AtomicU32::new(0);
    if LOGGED.fetch_add(1, Ordering::Relaxed) < LOGGED_FAULTS {
        crate::log!("fault: signal {signal} at {place:#x} using {fault:#x}, given to the game's own handler");
    }
    if action.flags & APPLE_SA_RESETHAND != 0 {
        HANDLERS[signal as usize].store(SIG_DFL, Ordering::SeqCst);
    }
    let error = unsafe { *host_errno() };
    if action.flags & APPLE_SA_SIGINFO != 0 {
        unsafe { call_with_context(action.handler, [signal as u64, darwin_code, 0, fault], context) };
    } else {
        let handler: extern "C" fn(i32) = unsafe { std::mem::transmute(action.handler) };
        handler(signal);
    }
    unsafe { *host_errno() = error };
    true
}

/// `handler(signal, siginfo_t *, ucontext_t *)`, with the interrupted registers.
///
/// `information` starts the `siginfo_t`: signal, code, sender and fault address. The thread goes
/// on with the registers as the handler leaves them (.NET's null checks change them).
unsafe fn call_with_context(handler: usize, information: [u64; 4], host: *mut libc::ucontext_t) {
    let mut details = [0u64; SIGINFO_WORDS];
    details[..information.len()].copy_from_slice(&information);
    let mut machine = MachineContext([0; MACHINE_CONTEXT_WORDS]);
    machine.0[0] = information[3];
    let registers = read_context_registers(host);
    machine.0[MACHINE_REGISTERS_WORD..][..GENERAL_REGISTER_COUNT].copy_from_slice(&registers.general);
    machine.0[MACHINE_VECTORS_WORD..][..NEON_WORD_COUNT].copy_from_slice(&registers.neon_words);
    // `fpsr` and `fpcr` share a word.
    machine.0[MACHINE_VECTOR_STATUS_WORD] = u64::from(registers.fpsr) | (u64::from(registers.fpcr) << 32);
    let mut context = [0u64; UCONTEXT_WORDS];
    context[5] = std::mem::size_of::<MachineContext>() as u64;
    context[6] = machine.0.as_mut_ptr() as u64;
    let handler: extern "C" fn(i32, *const u64, *mut u64) = std::mem::transmute(handler);
    handler(information[0] as i32, details.as_ptr(), context.as_mut_ptr());
    let machine = std::ptr::read_volatile(&machine.0);
    let mut general = [0u64; GENERAL_REGISTER_COUNT];
    general.copy_from_slice(&machine[MACHINE_REGISTERS_WORD..][..GENERAL_REGISTER_COUNT]);
    write_general_to_context(&general, host);
    let mut vectors = [0u64; NEON_WORD_COUNT];
    vectors.copy_from_slice(&machine[MACHINE_VECTORS_WORD..][..NEON_WORD_COUNT]);
    let status = machine[MACHINE_VECTOR_STATUS_WORD];
    write_neon_to_context(&vectors, status as u32, (status >> 32) as u32, host);
}

pub(super) const fn bit(signal: i32) -> u32 {
    1 << (signal - 1)
}

/// The system's signals for a Darwin set.
pub(crate) fn host_set(apple: u32) -> libc::sigset_t {
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe { libc::sigemptyset(&mut set) };
    for signal in (1..SIGNAL_COUNT).filter(|&signal| apple & bit(signal) != 0) {
        if let Some(host) = host_signal(signal) {
            unsafe { libc::sigaddset(&mut set, host) };
        }
    }
    set
}

/// How far past `SIGRTMIN` the signals are that carry Darwin's `SIGQUIT`, `SIGEMT`, `SIGINFO` and `SIGUSR1`:
/// Android's Java runtime needs two of the system's own, and the other two do not exist here.
const SPARE_SIGNALS: [(i32, i32); 4] = [(3, 11), (7, 12), (SIGINFO, 13), (30, 10)];

/// The system's number for a Darwin signal.
pub(super) fn host_signal(apple: i32) -> Option<i32> {
    if let Some((_, offset)) = SPARE_SIGNALS.iter().find(|&&(signal, _)| signal == apple) {
        return Some(libc::SIGRTMIN() + offset);
    }
    const HOST: [i32; SIGNAL_COUNT as usize] = [
        0,
        libc::SIGHUP,
        libc::SIGINT,
        0,
        libc::SIGILL,
        libc::SIGTRAP,
        libc::SIGABRT,
        0,
        libc::SIGFPE,
        libc::SIGKILL,
        libc::SIGBUS,
        libc::SIGSEGV,
        libc::SIGSYS,
        libc::SIGPIPE,
        libc::SIGALRM,
        libc::SIGTERM,
        libc::SIGURG,
        libc::SIGSTOP,
        libc::SIGTSTP,
        libc::SIGCONT,
        libc::SIGCHLD,
        libc::SIGTTIN,
        libc::SIGTTOU,
        libc::SIGIO,
        libc::SIGXCPU,
        libc::SIGXFSZ,
        libc::SIGVTALRM,
        libc::SIGPROF,
        libc::SIGWINCH,
        0,
        0,
        libc::SIGUSR2,
    ];
    let host = *HOST.get(usize::try_from(apple).ok()?)?;
    (host != 0).then_some(host)
}

fn refused(host_error: i32) -> i32 {
    unsafe { *host_errno() = host_error };
    -1
}
