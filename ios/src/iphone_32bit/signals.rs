//! Darwin signal handling: `sigaction`, `signal`, `sigprocmask`, `raise`, `kill`, `sigaltstack`, `strsignal`.
//!
//! Used by `super::register_all` and `super::system_tests`. Uses `arm32_bridge::engine::runtime`
//! to call guest signal handlers and record Darwin error numbers.
//!
//! Darwin signal numbers diverge from Linux starting at 7 (`SIGBUS` 10, `SIGUSR1` 30), and its
//! `sigaction`, `SA_*`, `SIG_BLOCK`, `siginfo_t`, and `ucontext_t` layouts are Darwin-specific.
//!
//! Only self-raised signals are delivered synchronously on the calling thread; hardware faults in
//! translated code stay with the bridge's own fault handler while crash-reporter actions are kept.
//!
//! Main parts, in order: Darwin signal/layout constants, `Action` state and per-thread masks,
//! `register`, and private delivery/mask helpers.

use std::cell::Cell;
use std::sync::Mutex;

use arm32_bridge::android::system_calls::signals::{
    self as shared_signals, blocked_signals, set_blocked_signals, SharedHandler,
};
use arm32_bridge::android::system_calls::threads;
use arm32_bridge::engine::runtime::{call_guest, mem, shared, stop_with_fault, ArgSource, GuestCpu, Ret, Uc};
use arm32_bridge::handler;

use super::function;

/// Ignore the signal; 0 (`SIG_DFL`) leaves it to what it does by itself, and more is the address of a handler.
const SIG_IGN: u32 = 1;
const SIG_ERROR: u32 = u32::MAX;
const SIGKILL: u32 = 9;
const SIGSTOP: u32 = 17;
/// Darwin has signals 1-31 (`NSIG` = 32).
const LAST: u32 = 31;

const SA_RESTART: u32 = 0x2;
const SA_RESETHAND: u32 = 0x4;
const SA_NODEFER: u32 = 0x10;
const SA_SIGINFO: u32 = 0x40;

const SIG_BLOCK: u32 = 1;
const SIG_UNBLOCK: u32 = 2;
const SIG_SETMASK: u32 = 3;

const SS_DISABLE: u32 = 4;
const MINSIGSTKSZ: u32 = 32768;

const EPERM: u32 = 1;
const ESRCH: u32 = 3;
const EINVAL: u32 = 22;
const ENOMEM: u32 = 12;

/// Darwin `siginfo_t` (64 B), `ucontext_t` (32 B), and `mcontext` (exception + regs + VFP = 340 B).
const SIGINFO_SIZE: u32 = 64;
const UCONTEXT_SIZE: u32 = 32;
const MCONTEXT_SIZE: u32 = 340;
const SI_USER: u32 = 0x10001;
const LINK_REGISTER: usize = 14;
const USER_MODE_CPSR: u32 = 0x10;
const THUMB_CPSR_SHIFT: u32 = 5;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Action {
    handler: u32,
    mask: u32,
    flags: u32,
}

/// Process-wide signal dispositions indexed by Darwin signal number.
static ACTIONS: Mutex<[Action; 32]> = Mutex::new(
    [Action {
        handler: 0,
        mask: 0,
        flags: 0,
    }; 32],
);

thread_local! {
    /// Signals raised while blocked (bit `n - 1` = signal `n`); which are blocked is the translator's to keep.
    static PENDING: Cell<u32> = const { Cell::new(0) };
    /// Per-thread `sigaltstack` `stack_t { sp, size, flags }`.
    static ALT_STACK: Cell<[u32; 3]> = const { Cell::new([0, 0, SS_DISABLE]) };
}

/// Registers Darwin signal-handling C functions for 32-bit guest code.
pub fn register() {
    // sigaction(signal, const struct sigaction *new, struct sigaction *old)
    function(
        "sigaction",
        handler!(|uc, args| {
            let (signal, new, old) = (args.u32(), args.u32(), args.u32());
            if signal == 0 || signal > LAST || (new != 0 && (signal == SIGKILL || signal == SIGSTOP)) {
                return fail(uc, EINVAL);
            }
            let memory = mem();
            let previous = {
                let mut actions = actions();
                let previous = actions[signal as usize];
                if new != 0 {
                    actions[signal as usize] = Action {
                        handler: memory.read_u32(new),
                        mask: memory.read_u32(new + 4),
                        flags: memory.read_u32(new + 8),
                    };
                    share_handler(signal, actions[signal as usize]);
                }
                previous
            };
            if old != 0 {
                memory.write_u32(old, previous.handler);
                memory.write_u32(old + 4, previous.mask);
                memory.write_u32(old + 8, previous.flags);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    // signal(signal, handler) -> previous handler, or SIG_ERR. BSD semantics set SA_RESTART.
    function(
        "signal",
        handler!(|uc, args| {
            let (signal, handler) = (args.u32(), args.u32());
            if signal == 0 || signal > LAST || signal == SIGKILL || signal == SIGSTOP {
                fail(uc, EINVAL);
                return Ret::U32(SIG_ERROR);
            }
            let new = Action {
                handler,
                mask: 0,
                flags: SA_RESTART,
            };
            share_handler(signal, new);
            Ret::U32(std::mem::replace(&mut actions()[signal as usize], new).handler)
        })
        .unwrap(),
    );
    function(
        "sigprocmask",
        handler!(|uc, args| {
            let (how, set, old) = (args.u32(), args.u32(), args.u32());
            match change_mask(uc, how, set, old) {
                Some(()) => Ret::U32(0),
                None => fail(uc, EINVAL),
            }
        })
        .unwrap(),
    );
    function(
        "pthread_sigmask",
        handler!(|uc, args| {
            let (how, set, old) = (args.u32(), args.u32(), args.u32());
            Ret::U32(if change_mask(uc, how, set, old).is_some() {
                0
            } else {
                EINVAL
            })
        })
        .unwrap(),
    );
    function(
        "raise",
        handler!(|uc, args| {
            let signal = args.u32();
            if signal == 0 || signal > LAST {
                return fail(uc, EINVAL);
            }
            raise(uc, signal);
            Ret::U32(0)
        })
        .unwrap(),
    );
    // pthread_kill(thread, signal): an error number, not errno. Signal 0 only asks whether the thread is there.
    function(
        "pthread_kill",
        handler!(|uc, args| {
            let (thread, signal) = (args.u32(), args.u32());
            if !threads::is_live(thread) {
                return Ret::U32(ESRCH);
            }
            if signal > LAST {
                return Ret::U32(EINVAL);
            }
            if signal != 0 && thread != threads::current_handle() {
                let handler = actions()[signal as usize].handler;
                if handler > SIG_IGN {
                    return Ret::U32(shared_signals::send_to_thread(thread, signal));
                }
                without_handler(uc, signal, handler);
            } else if signal != 0 {
                raise(uc, signal);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    // kill(process, signal): an app may signal only itself.
    function(
        "kill",
        handler!(|uc, args| {
            let (process, signal) = (args.i32(), args.u32());
            if signal > LAST {
                return fail(uc, EINVAL);
            }
            if process != 0 && process != std::process::id() as i32 {
                return fail(uc, EPERM);
            }
            if signal != 0 {
                raise(uc, signal);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    // sigaltstack(const stack_t *new, stack_t *old): stored for queries; handlers use the caller stack.
    function(
        "sigaltstack",
        handler!(|uc, args| {
            let (new, old) = (args.u32(), args.u32());
            let memory = mem();
            let current = ALT_STACK.get();
            if new != 0 {
                let given = [memory.read_u32(new), memory.read_u32(new + 4), memory.read_u32(new + 8)];
                if given[2] & !SS_DISABLE != 0 {
                    return fail(uc, EINVAL);
                }
                if given[2] & SS_DISABLE == 0 && given[1] < MINSIGSTKSZ {
                    return fail(uc, ENOMEM);
                }
                ALT_STACK.set(if given[2] & SS_DISABLE != 0 {
                    [0, 0, SS_DISABLE]
                } else {
                    given
                });
            }
            if old != 0 {
                for (i, word) in current.iter().enumerate() {
                    memory.write_u32(old + i as u32 * 4, *word);
                }
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "strsignal",
        handler!(|uc, args| {
            let signal = args.u32();
            let text = match name(signal) {
                Some(text) if signal <= LAST => text.to_string(),
                _ => format!("Unknown signal: {}", signal as i32),
            };
            Ret::U32(shared().cached_cstr(format!("darwin-strsignal:{signal}"), &text))
        })
        .unwrap(),
    );
}

fn bit(signal: u32) -> u32 {
    1 << (signal - 1)
}

/// Clears `SIGKILL` and `SIGSTOP`, which can never be blocked.
fn blockable(mask: u32) -> u32 {
    mask & !(bit(SIGKILL) | bit(SIGSTOP))
}

fn actions() -> std::sync::MutexGuard<'static, [Action; 32]> {
    ACTIONS.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Timers and signals between threads are the translator's work, and it looks handlers up in its own table.
fn share_handler(signal: u32, action: Action) {
    shared_signals::share_handler(
        signal,
        &SharedHandler {
            handler: action.handler,
            mask: blockable(action.mask),
            with_information: action.flags & SA_SIGINFO != 0,
            restarts: action.flags & SA_RESTART != 0,
            only_once: action.flags & SA_RESETHAND != 0,
            may_nest: action.flags & SA_NODEFER != 0,
        },
    );
}

fn fail(uc: &Uc, error: u32) -> Ret {
    mem().write_u32(uc.get_data().errno_slot, error);
    Ret::U32(u32::MAX)
}

/// Darwin's default action ignores `SIGURG`, `SIGCONT`, `SIGCHLD`, `SIGIO`, `SIGWINCH`, `SIGINFO`.
fn ignored_by_default(signal: u32) -> bool {
    matches!(signal, 16 | 19 | 20 | 23 | 28 | 29)
}

/// Darwin's `sys_siglist` names by signal number.
fn name(signal: u32) -> Option<&'static str> {
    const NAMES: [&str; 32] = [
        "Signal 0",
        "Hangup",
        "Interrupt",
        "Quit",
        "Illegal instruction",
        "Trace/BPT trap",
        "Abort trap",
        "EMT trap",
        "Floating point exception",
        "Killed",
        "Bus error",
        "Segmentation fault",
        "Bad system call",
        "Broken pipe",
        "Alarm clock",
        "Terminated",
        "Urgent I/O condition",
        "Suspended (signal)",
        "Suspended",
        "Continued",
        "Child exited",
        "Stopped (tty input)",
        "Stopped (tty output)",
        "I/O possible",
        "Cputime limit exceeded",
        "Filesize limit exceeded",
        "Virtual timer expired",
        "Profiling timer expired",
        "Window size changes",
        "Information request",
        "User defined signal 1",
        "User defined signal 2",
    ];
    NAMES.get(signal as usize).copied()
}

/// Delivers `signal` on this thread now, or queues it in `PENDING` if currently blocked.
fn raise(uc: &mut Uc, signal: u32) {
    if blocked_signals() & bit(signal) != 0 {
        PENDING.set(PENDING.get() | bit(signal));
        return;
    }
    let action = {
        let mut actions = actions();
        let action = actions[signal as usize];
        if action.handler > SIG_IGN && action.flags & SA_RESETHAND != 0 {
            actions[signal as usize] = Action::default();
            share_handler(signal, Action::default());
        }
        action
    };
    if action.handler > SIG_IGN {
        run_handler(uc, signal, action.handler, action);
    } else {
        without_handler(uc, signal, action.handler);
    }
}

/// What a signal does by itself: nothing when it is ignored, otherwise it ends the game.
fn without_handler(uc: &mut Uc, signal: u32, handler: u32) {
    if handler == SIG_IGN || ignored_by_default(signal) {
        return;
    }
    let text = name(signal).unwrap_or("unknown signal");
    stop_with_fault(
        uc,
        format!("the game raised signal {signal} ({text}) with no handler set, which ends it"),
    );
}

/// Runs a guest signal handler with Darwin masking and optional `SA_SIGINFO` context frame.
fn run_handler(uc: &mut Uc, signal: u32, handler: u32, action: Action) {
    let blocked = blocked_signals();
    let deferred = if action.flags & SA_NODEFER == 0 { bit(signal) } else { 0 };
    set_blocked_signals(blockable(blocked | action.mask | deferred));
    let result = if action.flags & SA_SIGINFO != 0 {
        let frame = super::alloc(SIGINFO_SIZE + UCONTEXT_SIZE + MCONTEXT_SIZE);
        let memory = mem();
        unsafe {
            std::ptr::write_bytes(
                memory.host(frame),
                0,
                (SIGINFO_SIZE + UCONTEXT_SIZE + MCONTEXT_SIZE) as usize,
            )
        };
        let (info, context) = (frame, frame + SIGINFO_SIZE);
        let machine = context + UCONTEXT_SIZE;
        memory.write_u32(info, signal);
        memory.write_u32(info + 8, SI_USER);
        memory.write_u32(info + 12, std::process::id());
        memory.write_u32(info + 16, unsafe { libc::getuid() });
        let [stack, size, flags] = ALT_STACK.get();
        for (offset, word) in [
            (4, blocked),
            (8, stack),
            (12, size),
            (16, flags),
            (24, MCONTEXT_SIZE),
            (28, machine),
        ] {
            memory.write_u32(context + offset, word);
        }
        // r0-r12, sp, lr; pc is where raise returns to.
        let state = machine + 12;
        for register in 0..15u32 {
            memory.write_u32(state + register * 4, uc.reg(register as usize));
        }
        let resume = uc.reg(LINK_REGISTER);
        memory.write_u32(state + 15 * 4, resume & !1);
        memory.write_u32(state + 16 * 4, USER_MODE_CPSR | (resume & 1) << THUMB_CPSR_SHIFT);
        let result = call_guest(uc, handler, &[signal, info, context]);
        super::free(frame);
        result
    } else {
        call_guest(uc, handler, &[signal])
    };
    set_blocked_signals(blocked);
    if let Err(error) = result {
        stop_with_fault(uc, format!("handler for signal {signal}: {error}"));
        return;
    }
    // Deliver any signal raised while blocked now that the previous mask is restored.
    deliver_unblocked(uc);
}

/// Delivers signals waiting in `PENDING` that are no longer masked, lowest number first.
fn deliver_unblocked(uc: &mut Uc) {
    loop {
        let ready = PENDING.get() & !blocked_signals();
        if ready == 0 || uc.get_data().fault.is_some() {
            return;
        }
        let signal = ready.trailing_zeros() + 1;
        PENDING.set(PENDING.get() & !bit(signal));
        raise(uc, signal);
    }
}

/// Updates this thread's signal mask for `sigprocmask` / `pthread_sigmask`; `None` for invalid `how`.
fn change_mask(uc: &mut Uc, how: u32, set: u32, old: u32) -> Option<()> {
    let current = blocked_signals();
    if set != 0 {
        let given = mem().read_u32(set);
        let next = match how {
            SIG_BLOCK => current | given,
            SIG_UNBLOCK => current & !given,
            SIG_SETMASK => given,
            _ => return None,
        };
        set_blocked_signals(blockable(next));
    }
    if old != 0 {
        mem().write_u32(old, current);
    }
    deliver_unblocked(uc);
    shared_signals::deliver_pending_on(uc);
    Some(())
}
