//! Android API 23–28 64-bit signal (`sig*64`, `sigwaitinfo`, `sigtimedwait`, `sigqueue`) and SysV signal handlers.
//!
//! Used by `super::signals_extra::handler` to dispatch the 21 remaining `<signal.h>` API 28
//! functions on 64-bit signal masks (`sigset64_t`) and 20-byte `struct sigaction64`. Uses
//! `super::signals`, `super::signals_extra`, `super::threads`, and `crate::engine::runtime`.
//!
//! ARM32 `struct sigaction64` (20 bytes) matches Linux's `__kernel_sigaction`: `{ +0 handler,
//! +4 flags, +8 restorer, +12 mask(u64) }`. SysV `sigset` uses `SIG_HOLD = 2`.
//!
//! Main parts, in order: constants, `handler` dispatch, and signal-wait / `siginfo_t` helpers.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::signals::{
    bit, deliver_pending, fail, process_pending_mask, send_to_process, set_action, set_blocked, Action, SignalMetadata,
    EFAULT, EINTR, EINVAL, ESRCH, LAST_SIGNAL, SA_RESTART, SIGINFO_SIZE, SIGKILL, SIGSTOP, SIG_BLOCK, SIG_IGN,
    SIG_SETMASK, SIG_UNBLOCK,
};
use super::signals_extra::{signal_wait_key, wait_for_signals};
use super::threads::current_identity;
use crate::engine::runtime::{mem, wait_until, ArgSource, Handler, Ret, Uc};
use crate::handler;

const SIG_HOLD: u32 = 2;
const SI_QUEUE: i32 = -1;
const NANOSECONDS_PER_SECOND: i32 = 1_000_000_000;

/// Dispatches 64-bit signal APIs (`sig*64`), `sigwaitinfo`/`sigtimedwait`, `sigqueue`, and SysV signals.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "sigemptyset64" => handler!(|uc, args| {
            let set = args.u32();
            if set == 0 {
                return fail(uc, EFAULT);
            }
            mem().write_u64(set, 0);
            Ret::U32(0)
        }),
        "sigfillset64" => handler!(|uc, args| {
            let set = args.u32();
            if set == 0 {
                return fail(uc, EFAULT);
            }
            mem().write_u64(set, u64::MAX);
            Ret::U32(0)
        }),
        "sigaddset64" => handler!(|uc, args| {
            let (set, signal) = (args.u32(), args.u32());
            if set == 0 {
                return fail(uc, EFAULT);
            }
            if signal == 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let memory = mem();
            memory.write_u64(set, memory.read_u64(set) | bit(signal));
            Ret::U32(0)
        }),
        "sigdelset64" => handler!(|uc, args| {
            let (set, signal) = (args.u32(), args.u32());
            if set == 0 {
                return fail(uc, EFAULT);
            }
            if signal == 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let memory = mem();
            memory.write_u64(set, memory.read_u64(set) & !bit(signal));
            Ret::U32(0)
        }),
        "sigismember64" => handler!(|uc, args| {
            let (set, signal) = (args.u32(), args.u32());
            if set == 0 {
                return fail(uc, EFAULT);
            }
            if signal == 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            Ret::U32(u32::from((mem().read_u64(set) & bit(signal)) != 0))
        }),
        "sigaction64" => handler!(|uc, args| {
            let (signal, action, old) = (args.u32(), args.u32(), args.u32());
            if signal == 0 || signal > LAST_SIGNAL || (action != 0 && (signal == SIGKILL || signal == SIGSTOP)) {
                return fail(uc, EINVAL);
            }
            let memory = mem();
            let updated = (action != 0).then(|| Action {
                handler: memory.read_u32(action),
                flags: memory.read_u32(action + 4),
                restorer: memory.read_u32(action + 8),
                mask: memory.read_u64(action + 12),
            });
            let previous = set_action(signal, updated);
            if old != 0 {
                memory.write_u32(old, previous.handler);
                memory.write_u32(old + 4, previous.flags);
                memory.write_u32(old + 8, previous.restorer);
                memory.write_u64(old + 12, previous.mask);
            }
            Ret::U32(0)
        }),
        "sigprocmask64" | "pthread_sigmask64" => handler!(|uc, args| {
            let (how, set, old) = (args.u32(), args.u32(), args.u32());
            let pthread_form = uc.get_data().current_call == "pthread_sigmask64";
            let me = current_identity();
            let current = me.blocked.load(Ordering::Acquire);
            let updated = if set != 0 {
                let given = mem().read_u64(set);
                let next = match how {
                    SIG_BLOCK => current | given,
                    SIG_UNBLOCK => current & !given,
                    SIG_SETMASK => given,
                    _ => {
                        return if pthread_form {
                            Ret::U32(EINVAL)
                        } else {
                            fail(uc, EINVAL)
                        }
                    }
                };
                Some(next)
            } else {
                None
            };
            if old != 0 {
                mem().write_u64(old, current);
            }
            if let Some(next) = updated {
                set_blocked(&me, next);
                deliver_pending();
            }
            Ret::U32(0)
        }),
        "sigpending64" => handler!(|uc, args| {
            let set = args.u32();
            if set == 0 {
                return fail(uc, EFAULT);
            }
            let me = current_identity();
            let pending =
                (me.pending.load(Ordering::Acquire) | process_pending_mask()) & me.blocked.load(Ordering::Acquire);
            mem().write_u64(set, pending);
            Ret::U32(0)
        }),
        "sigsuspend64" => handler!(|uc, args| {
            let mask_address = args.u32();
            if mask_address == 0 {
                return fail(uc, EFAULT);
            }
            let mask = mem().read_u64(mask_address);
            let me = std::sync::Arc::clone(&uc.get_data().identity);
            let saved = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, mask);
            let before = me.delivered.load(Ordering::Acquire);
            deliver_pending();
            while me.delivered.load(Ordering::Acquire) == before {
                wait_until(signal_wait_key(me.handle), None, || {
                    me.delivered.load(Ordering::Acquire) == before
                });
            }
            set_blocked(&me, saved);
            fail(uc, EINTR)
        }),
        "sigwait64" => handler!(|uc, args| {
            let (set_address, signal_out) = (args.u32(), args.u32());
            if set_address == 0 || signal_out == 0 {
                return Ret::U32(EINVAL);
            }
            let wanted = mem().read_u64(set_address);
            match wait_for_signals(uc, wanted, None, true) {
                Ok((signal, _metadata)) => {
                    mem().write_u32(signal_out, signal);
                    Ret::U32(0)
                }
                Err(error) => Ret::U32(error),
            }
        }),
        "sigwaitinfo" => handler!(|uc, args| {
            let (set_address, info_out) = (args.u32(), args.u32());
            timed_wait_info(uc, set_address, info_out, 0, false)
        }),
        "sigwaitinfo64" => handler!(|uc, args| {
            let (set_address, info_out) = (args.u32(), args.u32());
            timed_wait_info(uc, set_address, info_out, 0, true)
        }),
        "sigtimedwait" => handler!(|uc, args| {
            let (set_address, info_out, timeout_address) = (args.u32(), args.u32(), args.u32());
            timed_wait_info(uc, set_address, info_out, timeout_address, false)
        }),
        "sigtimedwait64" => handler!(|uc, args| {
            let (set_address, info_out, timeout_address) = (args.u32(), args.u32(), args.u32());
            timed_wait_info(uc, set_address, info_out, timeout_address, true)
        }),
        "sigqueue" => handler!(|uc, args| {
            let (pid, signal, value) = (args.i32(), args.u32(), args.u32());
            if signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let own = pid == 0 || pid == std::process::id() as i32;
            if !own {
                return fail(uc, ESRCH);
            }
            if signal == 0 {
                return Ret::U32(0);
            }
            let metadata = SignalMetadata {
                code: SI_QUEUE,
                timer_id: 0,
                overruns: 0,
                value,
            };
            match send_to_process(signal, Some(metadata)) {
                0 => Ret::U32(0),
                error => fail(uc, error),
            }
        }),
        "sighold" => handler!(|uc, args| {
            let signal = args.u32();
            if signal == 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let me = current_identity();
            let current = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, current | bit(signal));
            Ret::U32(0)
        }),
        "sigrelse" => handler!(|uc, args| {
            let signal = args.u32();
            if signal == 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let me = current_identity();
            let current = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, current & !bit(signal));
            deliver_pending();
            Ret::U32(0)
        }),
        "sigignore" => handler!(|uc, args| {
            let signal = args.u32();
            if signal == 0 || signal > LAST_SIGNAL || signal == SIGKILL || signal == SIGSTOP {
                return fail(uc, EINVAL);
            }
            set_action(
                signal,
                Some(Action {
                    handler: SIG_IGN,
                    mask: 0,
                    flags: 0,
                    restorer: 0,
                }),
            );
            Ret::U32(0)
        }),
        "sigpause" => handler!(|uc, args| {
            let signal = args.u32();
            if signal == 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let me = std::sync::Arc::clone(&uc.get_data().identity);
            let saved = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, saved & !bit(signal));
            let before = me.delivered.load(Ordering::Acquire);
            deliver_pending();
            while me.delivered.load(Ordering::Acquire) == before {
                wait_until(signal_wait_key(me.handle), None, || {
                    me.delivered.load(Ordering::Acquire) == before
                });
            }
            set_blocked(&me, saved);
            fail(uc, EINTR)
        }),
        "sigset" => handler!(|uc, args| {
            let (signal, disposition) = (args.u32(), args.u32());
            if signal == 0 || signal > LAST_SIGNAL || signal == SIGKILL || signal == SIGSTOP {
                return fail(uc, EINVAL);
            }
            let me = current_identity();
            let current = me.blocked.load(Ordering::Acquire);
            let was_blocked = (current & bit(signal)) != 0;
            let previous = if disposition == SIG_HOLD {
                set_blocked(&me, current | bit(signal));
                set_action(signal, None)
            } else {
                let old = set_action(
                    signal,
                    Some(Action {
                        handler: disposition,
                        mask: 0,
                        flags: SA_RESTART,
                        restorer: 0,
                    }),
                );
                set_blocked(&me, current & !bit(signal));
                deliver_pending();
                old
            };
            Ret::U32(if was_blocked { SIG_HOLD } else { previous.handler })
        }),
        _ => None,
    }
}

fn timed_wait_info(uc: &Uc, set_address: u32, info_out: u32, timeout_address: u32, wide_set: bool) -> Ret {
    const SI_TIMER: i32 = -2;
    let set_bytes = if wide_set { 8u64 } else { 4u64 };
    let memory_layout = crate::engine::memory::layout();
    if set_address == 0 || !memory_layout.mapped(set_address, u64::from(set_address) + set_bytes) {
        return fail(uc, EFAULT);
    }
    if info_out != 0 && !memory_layout.mapped(info_out, u64::from(info_out) + u64::from(SIGINFO_SIZE)) {
        return fail(uc, EFAULT);
    }
    if timeout_address != 0 && !memory_layout.mapped(timeout_address, u64::from(timeout_address) + 8) {
        return fail(uc, EFAULT);
    }
    let deadline = if timeout_address != 0 {
        let seconds = mem().read_u32(timeout_address) as i32;
        let nanoseconds = mem().read_u32(timeout_address + 4) as i32;
        if seconds < 0 || !(0..NANOSECONDS_PER_SECOND).contains(&nanoseconds) {
            return fail(uc, EINVAL);
        }
        Some(Instant::now() + Duration::new(seconds as u64, nanoseconds as u32))
    } else {
        None
    };
    let wanted = if wide_set {
        mem().read_u64(set_address)
    } else {
        u64::from(mem().read_u32(set_address))
    };
    match wait_for_signals(uc, wanted, deadline, false) {
        Ok((signal, metadata)) => {
            if info_out != 0 {
                let memory = mem();
                unsafe { std::ptr::write_bytes(memory.host(info_out), 0, SIGINFO_SIZE as usize) };
                memory.write_u32(info_out, signal);
                if let Some(meta) = metadata {
                    memory.write_u32(info_out + 8, meta.code as u32);
                    if meta.code == SI_TIMER {
                        memory.write_u32(info_out + 12, meta.timer_id);
                        memory.write_u32(info_out + 16, meta.overruns as u32);
                    } else {
                        memory.write_u32(info_out + 12, unsafe { libc::getpid() } as u32);
                        memory.write_u32(info_out + 16, unsafe { libc::getuid() });
                    }
                    memory.write_u32(info_out + 20, meta.value);
                }
            }
            Ret::U32(signal)
        }
        Err(error) => fail(uc, error),
    }
}
