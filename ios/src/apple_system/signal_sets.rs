//! Apple's calls on sets of signals, waiting for one, and the older BSD and System V forms.
//!
//! Used by `super::register`. Uses `super::signals` (Darwin's numbers, masks and timers),
//! `crate::loader::symbols` and the host's signal calls.
//!
//! A Darwin `sigset_t` is 32 bits, one for each signal from 1. Handlers other than the timers' are
//! never installed (`super::threads`), and these older calls keep to that.
//!
//! Main parts, in order: `register`, sets, masks, waiting, and timers and other processes.

use crate::apple_system::set_host_errno;
use crate::apple_system::signals::{
    self, bit, change_mask, host_set, host_signal, APPLE_SIG_BLOCK, APPLE_SIG_SETMASK, APPLE_SIG_UNBLOCK, SIGNAL_COUNT,
};
use crate::apple_system::threads::blocking;
use crate::loader::symbols::Registry;

const SIG_IGN: usize = 1;
/// `sigset`'s way of asking for a signal to be held back.
const SIG_HOLD: usize = 5;
/// `ITIMER_REAL`: the timer that counts real time.
const REAL_TIME: i32 = 0;
const SIG_ERROR: usize = usize::MAX;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "sigemptyset": empty, "sigfillset": fill, "sigaddset": add, "sigdelset": remove, "sigismember": contains,
        "sigblock": block, "sigsetmask": replace_mask, "sighold": hold, "sigrelse": release, "sigignore": ignore,
        "sigset": set_handler, "sigpending": pending, "sigsuspend": suspend, "sigpause": pause, "sigwait": wait,
        "siginterrupt": keep_calls_going, "alarm": libc::alarm, "ualarm": alarm_in_millionths, "killpg": kill_group,
    );
}

fn known(signal: i32) -> bool {
    let known = (1..SIGNAL_COUNT).contains(&signal);
    if !known {
        set_host_errno(libc::EINVAL);
    }
    known
}

// ----- Sets -----

unsafe extern "C" fn empty(set: *mut u32) -> i32 {
    *set = 0;
    0
}

unsafe extern "C" fn fill(set: *mut u32) -> i32 {
    *set = u32::MAX;
    0
}

unsafe extern "C" fn add(set: *mut u32, signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    *set |= bit(signal);
    0
}

unsafe extern "C" fn remove(set: *mut u32, signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    *set &= !bit(signal);
    0
}

unsafe extern "C" fn contains(set: *const u32, signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    i32::from(*set & bit(signal) != 0)
}

// ----- Masks -----

fn change(how: i32, set: u32) -> u32 {
    let mut before = 0;
    change_mask(how, &set, &mut before);
    before
}

extern "C" fn block(set: u32) -> u32 {
    change(APPLE_SIG_BLOCK, set)
}

extern "C" fn replace_mask(set: u32) -> u32 {
    change(APPLE_SIG_SETMASK, set)
}

extern "C" fn hold(signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    change(APPLE_SIG_BLOCK, bit(signal));
    0
}

extern "C" fn release(signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    change(APPLE_SIG_UNBLOCK, bit(signal));
    0
}

extern "C" fn ignore(signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    if signals::has_host_handler(signal) {
        signals::host_handler(signal, SIG_IGN);
    }
    0
}

/// `sigset`: a handler, or `SIG_HOLD`; answers what was there before.
extern "C" fn set_handler(signal: i32, handler: usize) -> usize {
    if !known(signal) {
        return SIG_ERROR;
    }
    let holds = handler == SIG_HOLD;
    let mask = change(if holds { APPLE_SIG_BLOCK } else { APPLE_SIG_UNBLOCK }, bit(signal));
    let before = match signals::has_host_handler(signal) {
        true if holds => signals::handler_of(signal),
        true => signals::host_handler(signal, handler),
        false => 0,
    };
    if mask & bit(signal) != 0 {
        SIG_HOLD
    } else {
        before
    }
}

/// `siginterrupt`: handlers here always let an interrupted call go on.
extern "C" fn keep_calls_going(signal: i32, _interrupt: i32) -> i32 {
    if known(signal) {
        0
    } else {
        -1
    }
}

// ----- Waiting -----

unsafe extern "C" fn pending(out: *mut u32) -> i32 {
    let mut host: libc::sigset_t = std::mem::zeroed();
    if libc::sigpending(&mut host) != 0 {
        return -1;
    }
    *out = (1..SIGNAL_COUNT)
        .filter(|&signal| host_signal(signal).is_some_and(|number| libc::sigismember(&host, number) == 1))
        .fold(0, |set, signal| set | bit(signal));
    0
}

/// `sigsuspend`: waits for a signal with another mask. It always ends with -1 and `EINTR`.
unsafe extern "C" fn suspend(set: *const u32) -> i32 {
    let set = host_set(*set & !signals::HOST_OWNED);
    blocking(|| libc::sigsuspend(&set))
}

/// `sigpause`: waits while one signal, held back until now, may come through.
unsafe extern "C" fn pause(signal: i32) -> i32 {
    if !known(signal) {
        return -1;
    }
    let mask = change(APPLE_SIG_BLOCK, 0) & !bit(signal);
    suspend(&mask)
}

/// `sigwait`: takes one of the set's signals without running its handler. Answers an error number.
unsafe extern "C" fn wait(set: *const u32, out: *mut i32) -> i32 {
    let wanted = host_set(*set & !signals::HOST_OWNED);
    let mut number = 0;
    let result = blocking(|| libc::sigwait(&wanted, &mut number));
    if result != 0 {
        return crate::apple_system::io::apple_errno(result);
    }
    *out = (1..SIGNAL_COUNT)
        .find(|&signal| host_signal(signal) == Some(number))
        .unwrap_or(0);
    0
}

// ----- Timers and other processes -----

/// `ualarm`: like `alarm`, in millionths of a second, and again after each `interval`.
extern "C" fn alarm_in_millionths(first: u32, interval: u32) -> u32 {
    const MILLION: u32 = 1_000_000;
    let time = |millionths: u32| libc::timeval {
        tv_sec: (millionths / MILLION) as _,
        tv_usec: (millionths % MILLION) as _,
    };
    let new = libc::itimerval {
        it_interval: time(interval),
        it_value: time(first),
    };
    let mut before: libc::itimerval = unsafe { std::mem::zeroed() };
    if unsafe { libc::setitimer(REAL_TIME, &new, &mut before) } != 0 {
        return u32::MAX;
    }
    before.it_value.tv_sec as u32 * MILLION + before.it_value.tv_usec as u32
}

/// `killpg`: an app is alone in its group.
extern "C" fn kill_group(group: i32, signal: i32) -> i32 {
    if group < 0 {
        crate::apple_system::set_host_errno(libc::ESRCH);
        return -1;
    }
    crate::apple_system::signal_calls::kill(-group, signal)
}
