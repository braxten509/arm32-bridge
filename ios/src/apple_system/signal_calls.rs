//! Darwin's calls that set signal handlers and send signals (`sigaction`, `raise`, `pthread_kill`, ...).
//!
//! Used by `super::register`. Uses `super::signals` (numbers, masks and the handlers themselves),
//! `super::sources` (dispatch sources that listen for a signal) and `crate::loader::report`.
//!
//! A signal without a handler that would end an app on an iPhone ends the game here with a line in
//! the log. .NET and Go move their threads with signals they send to one thread.
//!
//! Main parts, in order: Darwin numbers, `register`, handlers, sending, and the signal stack.

use super::set_host_errno;
use super::signals::{self, SIGNAL_COUNT, SIG_DFL, SIG_IGN};
use crate::loader::report;
use crate::loader::symbols::Registry;
use std::cell::Cell;

const SS_ONSTACK: i32 = 1;
const SS_DISABLE: i32 = 4;
/// The smallest signal stack Darwin takes on arm64.
const SMALLEST_STACK_BYTES: usize = 32768;

/// Darwin's `stack_t`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SignalStack {
    start: usize,
    size: usize,
    flags: i32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("sigaction", set_action as usize);
    registry.function("signal", set_handler as usize);
    registry.function("sigaltstack", set_stack as usize);
    registry.function("raise", raise as usize);
    registry.function("kill", kill as usize);
    registry.function("pthread_kill", send_to_thread as usize);
}

// ----- Handlers -----

extern "C" fn set_action(signal: i32, new: usize, old: *mut u8) -> i32 {
    if signals::has_host_handler(signal) {
        return signals::host_action(signal, new, old);
    }
    if (1..SIGNAL_COUNT).contains(&signal) && (new == 0 || !signals::is_fixed(signal)) {
        return signals::remembered_action(signal, new, old);
    }
    set_host_errno(libc::EINVAL);
    -1
}

extern "C" fn set_handler(signal: i32, handler: usize) -> usize {
    if signals::has_host_handler(signal) {
        return signals::host_handler(signal, handler);
    }
    if (1..SIGNAL_COUNT).contains(&signal) && !signals::is_fixed(signal) {
        return signals::remembered_handler(signal, handler);
    }
    set_host_errno(libc::EINVAL);
    signals::SIG_ERROR
}

// ----- Sending -----

/// Sends a Darwin signal with `send`, which takes the system's number and returns an error number.
///
/// A signal nobody handles does what it does to an app by itself.
fn send_with(signal: i32, name: &str, send: impl Fn(i32) -> i32) -> i32 {
    if signal == 0 {
        return send(0);
    }
    // A dispatch signal source listening for it hears it, whatever its handler does.
    let heard = super::sources::signal_raised(signal);
    let handler = signals::handler_of(signal);
    let waits = signals::is_blocked(signal);
    match signals::host_signal(signal) {
        Some(host) if signals::has_host_handler(signal) && (waits || (handler != SIG_DFL && handler != SIG_IGN)) => {
            send(host)
        }
        _ if handler == SIG_IGN || heard || signals::does_nothing_by_itself(signal) => 0,
        _ => {
            crate::log!("STOP: the game sent itself signal {signal} ({name})");
            report::finish(1);
        }
    }
}

extern "C" fn raise(signal: i32) -> i32 {
    if !(0..SIGNAL_COUNT).contains(&signal) {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    // The handler of a crash signal runs here and now; the layer keeps the real one.
    if signals::call_remembered_handler(signal) {
        return 0;
    }
    send_with(signal, "raise", |host| unsafe { libc::raise(host) })
}

/// Returns an error number, as all `pthread` calls do.
extern "C" fn send_to_thread(thread: libc::pthread_t, signal: i32) -> i32 {
    if !(0..SIGNAL_COUNT).contains(&signal) {
        return super::io::apple_errno(libc::EINVAL);
    }
    let own = unsafe { libc::pthread_equal(thread, libc::pthread_self()) } != 0;
    if own && signals::call_remembered_handler(signal) {
        return 0;
    }
    let error = send_with(signal, "pthread_kill", |host| unsafe {
        libc::pthread_kill(thread, host)
    });
    super::io::apple_errno(error)
}

/// An app may signal only itself; other processes are outside its sandbox.
pub(super) extern "C" fn kill(process: i32, signal: i32) -> i32 {
    if !(0..SIGNAL_COUNT).contains(&signal) {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    let own = unsafe { libc::getpid() };
    if process != own && process != 0 && process != -unsafe { libc::getpgrp() } {
        // Signal 0 only asks whether the process is there.
        let there = unsafe { libc::kill(process, 0) == 0 || *super::host_errno() == libc::EPERM };
        set_host_errno(if there { libc::EPERM } else { libc::ESRCH });
        return -1;
    }
    if signals::call_remembered_handler(signal) {
        return 0;
    }
    send_with(signal, "kill", |host| unsafe { libc::kill(own, host) })
}

// ----- The signal stack -----

/// `sigaltstack`: the calling thread's stack for handlers set with `SA_ONSTACK`.
///
/// The layer's own (and Android's) signal stack comes back when the game takes its stack away.
extern "C" fn set_stack(new: *const SignalStack, old: *mut SignalStack) -> i32 {
    const NONE: SignalStack = SignalStack {
        start: 0,
        size: 0,
        flags: SS_DISABLE,
    };
    thread_local! {
        static GIVEN: Cell<SignalStack> = const { Cell::new(NONE) };
        static BEFORE: Cell<Option<libc::stack_t>> = const { Cell::new(None) };
    }
    let mut host: libc::stack_t = unsafe { std::mem::zeroed() };
    unsafe { libc::sigaltstack(std::ptr::null(), &mut host) };
    let given = GIVEN.get();
    let in_use = given.flags != SS_DISABLE && host.ss_flags & libc::SS_ONSTACK != 0;
    if let Some(&new) = unsafe { new.as_ref() } {
        if in_use || new.flags & !SS_DISABLE != 0 {
            set_host_errno(if in_use { libc::EPERM } else { libc::EINVAL });
            return -1;
        }
        let taken_away = new.flags & SS_DISABLE != 0;
        if !taken_away && new.size < SMALLEST_STACK_BYTES {
            set_host_errno(libc::ENOMEM);
            return -1;
        }
        let before = BEFORE.get().unwrap_or(host);
        let wanted = if taken_away {
            before
        } else {
            libc::stack_t {
                ss_sp: new.start as *mut _,
                ss_flags: 0,
                ss_size: new.size,
            }
        };
        if unsafe { libc::sigaltstack(&wanted, std::ptr::null_mut()) } != 0 {
            return -1;
        }
        BEFORE.set((!taken_away).then_some(before));
        GIVEN.set(if taken_away { NONE } else { new });
    }
    if let Some(old) = unsafe { old.as_mut() } {
        *old = SignalStack {
            flags: if in_use { SS_ONSTACK } else { given.flags },
            ..given
        };
    }
    0
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

    static RUNS: AtomicI32 = AtomicI32::new(0);
    static PLACE: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn note(signal: i32) {
        let local = 0u8;
        PLACE.store(&local as *const u8 as usize, Ordering::SeqCst);
        RUNS.fetch_add(signal, Ordering::SeqCst);
    }

    /// Go moves threads with `SIGURG` (16) sent by `pthread_kill`; its handler runs on the thread's own signal
    /// stack. `SIGUSR1` (30) belongs to Android's Java runtime, and still reaches the game's handler.
    #[own_test]
    fn threads_get_the_signals_sent_to_them() {
        const SIGURG: i32 = 16;
        const SIGUSR1: i32 = 30;
        const SA_ONSTACK: u64 = 1;
        let action = [note as usize as u64, SA_ONSTACK << 32];
        let own = unsafe { libc::pthread_self() };
        assert_eq!(send_to_thread(own, SIGURG), 0, "nothing by itself");
        let mut stack = vec![0u8; 65536];
        let given = SignalStack {
            start: stack.as_mut_ptr() as usize,
            size: stack.len(),
            flags: 0,
        };
        let mut before = given;
        assert_eq!(set_stack(&given, &mut before), 0);
        assert_eq!(before.flags, SS_DISABLE, "the layer's own stack is not shown");
        for signal in [SIGURG, SIGUSR1] {
            assert_eq!(set_action(signal, action.as_ptr() as usize, std::ptr::null_mut()), 0);
            assert_eq!(send_to_thread(own, signal), 0);
        }
        assert_eq!(RUNS.load(Ordering::SeqCst), SIGURG + SIGUSR1);
        assert!(stack
            .as_ptr_range()
            .contains(&(PLACE.load(Ordering::SeqCst) as *const u8)));
        assert_eq!(set_handler(SIGURG, SIG_DFL), note as usize);
        set_handler(SIGUSR1, SIG_DFL);
        assert_eq!(
            set_stack(
                &SignalStack {
                    flags: SS_DISABLE,
                    ..given
                },
                std::ptr::null_mut()
            ),
            0
        );
    }
}
