//! Extended ARM32 POSIX/BSD and raw Linux RT signal calls (`__rt_sig*`, `sigwait`, `tgkill`).
//!
//! Used by `super::signals::handler` to dispatch the remaining Android API 21 signal calls without
//! pushing `signals.rs` past the file-length limit. Uses `super::signals` shared action/delivery
//! helpers, `super::threads`, and `crate::engine::runtime`.
//!
//! ARM32 `struct __kernel_sigaction` (20 bytes) orders its fields `{ handler, flags, restorer,
//! mask(u64) }`, unlike bionic's 16-byte `struct sigaction`. All `__rt_sig*` syscalls require an
//! 8-byte `sigsetsize` matching the 64-signal kernel mask.
//!
//! Main parts, in order: constants, `handler` dispatch, and `wait_for_signals` helper.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::signals::{
    claim_signal, deliver_pending, fail, process_pending_mask, send, send_to_process, set_action, set_blocked,
    set_restart_flag, Action, SignalMetadata, EAGAIN, EFAULT, EINTR, EINVAL, ESRCH, LAST_SIGNAL, SA_RESTART,
    SIGINFO_SIZE, SIGKILL, SIGSTOP, SIG_BLOCK, SIG_SETMASK, SIG_UNBLOCK, SI_TKILL,
};
use super::threads::{self, current_handle, current_identity};
use crate::engine::log;
use crate::engine::runtime::{mem, wait_on, wait_until, ArgSource, GuestCpu, Handler, Ret, Uc, Wait};
use crate::handler;

const KERNEL_SIGSET_BYTES: u32 = 8;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // Linux ARM32 __kernel_sigaction: { +0 handler, +4 flags, +8 restorer, +12 mask(u64) }.
        "__rt_sigaction" => handler!(|uc, args| {
            let (signal, action, old, size) = (args.u32(), args.u32(), args.u32(), args.u32());
            if size != KERNEL_SIGSET_BYTES
                || signal == 0
                || signal > LAST_SIGNAL
                || (action != 0 && (signal == SIGKILL || signal == SIGSTOP))
            {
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
        "__rt_sigprocmask" => handler!(|uc, args| {
            let (how, set, old, size) = (args.u32(), args.u32(), args.u32(), args.u32());
            if size != KERNEL_SIGSET_BYTES {
                return fail(uc, EINVAL);
            }
            let me = current_identity();
            let current = me.blocked.load(Ordering::Acquire);
            let updated = if set != 0 {
                let given = mem().read_u64(set);
                let next = match how {
                    SIG_BLOCK => current | given,
                    SIG_UNBLOCK => current & !given,
                    SIG_SETMASK => given,
                    _ => return fail(uc, EINVAL),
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
        "sigpending" => handler!(|uc, args| {
            let set = args.u32();
            if set == 0 {
                return fail(uc, EFAULT);
            }
            let me = current_identity();
            let pending =
                (me.pending.load(Ordering::Acquire) | process_pending_mask()) & me.blocked.load(Ordering::Acquire);
            mem().write_u32(set, pending as u32);
            Ret::U32(0)
        }),
        "__rt_sigpending" => handler!(|uc, args| {
            let (set, size) = (args.u32(), args.u32());
            if size == 0 || size > KERNEL_SIGSET_BYTES {
                return fail(uc, EINVAL);
            }
            if set == 0 {
                return fail(uc, EFAULT);
            }
            let me = current_identity();
            let pending =
                (me.pending.load(Ordering::Acquire) | process_pending_mask()) & me.blocked.load(Ordering::Acquire);
            mem().write_bytes(set, &pending.to_le_bytes()[..size as usize]);
            Ret::U32(0)
        }),
        "__rt_sigsuspend" => handler!(|uc, args| {
            let (mask_address, size) = (args.u32(), args.u32());
            if size != KERNEL_SIGSET_BYTES {
                return fail(uc, EINVAL);
            }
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
        "sigwait" => handler!(|uc, args| {
            let (set_address, signal_out) = (args.u32(), args.u32());
            if set_address == 0 || signal_out == 0 {
                return Ret::U32(EINVAL);
            }
            let wanted = u64::from(mem().read_u32(set_address));
            match wait_for_signals(uc, wanted, None, true) {
                Ok((signal, _metadata)) => {
                    mem().write_u32(signal_out, signal);
                    Ret::U32(0)
                }
                Err(error) => Ret::U32(error),
            }
        }),
        "__rt_sigtimedwait" => handler!(|uc, args| {
            let (set_address, info_out, timeout_address, size) = (args.u32(), args.u32(), args.u32(), args.u32());
            if size != KERNEL_SIGSET_BYTES {
                return fail(uc, EINVAL);
            }
            if set_address == 0 {
                return fail(uc, EFAULT);
            }
            let deadline = if timeout_address == 0 {
                None
            } else {
                let seconds = mem().read_u32(timeout_address) as i32;
                let nanoseconds = mem().read_u32(timeout_address + 4) as i32;
                if seconds < 0 || !(0..1_000_000_000).contains(&nanoseconds) {
                    return fail(uc, EINVAL);
                }
                Some(Instant::now() + Duration::new(seconds as u64, nanoseconds as u32))
            };
            let wanted = mem().read_u64(set_address);
            match wait_for_signals(uc, wanted, deadline, false) {
                Ok((signal, metadata)) => {
                    if info_out != 0 {
                        let memory = mem();
                        unsafe { std::ptr::write_bytes(memory.host(info_out), 0, SIGINFO_SIZE as usize) };
                        memory.write_u32(info_out, signal);
                        if let Some(info_data) = metadata {
                            memory.write_u32(info_out + 8, info_data.code as u32);
                            memory.write_u32(info_out + 12, info_data.timer_id);
                            memory.write_u32(info_out + 16, info_data.overruns as u32);
                            memory.write_u32(info_out + 20, info_data.value);
                        } else {
                            memory.write_u32(info_out + 8, SI_TKILL as u32);
                            memory.write_u32(info_out + 12, std::process::id());
                        }
                    }
                    Ret::U32(signal)
                }
                Err(error) => fail(uc, error),
            }
        }),
        "sigblock" => handler!(|uc, args| {
            let mask = u64::from(args.u32());
            let me = current_identity();
            let previous = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, previous | mask);
            Ret::U32(previous as u32)
        }),
        "sigsetmask" => handler!(|uc, args| {
            let mask = u64::from(args.u32());
            let me = current_identity();
            let previous = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, (previous & !0xFFFF_FFFF) | mask);
            deliver_pending();
            Ret::U32(previous as u32)
        }),
        "siginterrupt" => handler!(|uc, args| {
            let (signal, flag) = (args.u32(), args.i32());
            if signal == 0 || signal > LAST_SIGNAL || signal == SIGKILL || signal == SIGSTOP {
                return fail(uc, EINVAL);
            }
            set_restart_flag(signal, flag == 0);
            Ret::U32(0)
        }),
        "tgkill" => handler!(|uc, args| {
            let (tgid, tid, signal) = (args.i32(), args.i32(), args.u32());
            if tgid <= 0 || tid <= 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            if tgid != std::process::id() as i32 {
                return fail(uc, ESRCH);
            }
            let Some(target) = threads::identity_by_tid(tid) else {
                return fail(uc, ESRCH);
            };
            if signal == SIGKILL {
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            }
            match send(target.handle, signal) {
                0 => Ret::U32(0),
                error => fail(uc, error),
            }
        }),
        "killpg" => handler!(|uc, args| {
            let (group, signal) = (args.i32(), args.u32());
            if group < 0 || signal > LAST_SIGNAL {
                return fail(uc, EINVAL);
            }
            let own_group = unsafe { libc::getpgrp() };
            if group != 0 && group != own_group {
                return fail(uc, ESRCH);
            }
            if signal == SIGKILL {
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            }
            match send_to_process(signal, None) {
                0 => Ret::U32(0),
                error => fail(uc, error),
            }
        }),
        "pause" => handler!(|uc, args| {
            let me = std::sync::Arc::clone(&uc.get_data().identity);
            let before = me.delivered.load(Ordering::Acquire);
            deliver_pending();
            while me.delivered.load(Ordering::Acquire) == before {
                wait_until(signal_wait_key(me.handle), None, || {
                    me.delivered.load(Ordering::Acquire) == before
                });
            }
            fail(uc, EINTR)
        }),
        "bsd_signal" | "signal" => handler!(|uc, args| {
            let (signal, function) = (args.u32(), args.u32());
            if signal == 0 || signal > LAST_SIGNAL || signal == SIGKILL || signal == SIGSTOP {
                return fail(uc, EINVAL);
            }
            let previous = set_action(
                signal,
                Some(Action {
                    handler: function,
                    mask: 0,
                    flags: SA_RESTART,
                    restorer: 0,
                }),
            );
            Ret::U32(previous.handler)
        }),
        "sigsuspend" => handler!(|uc, args| {
            let mask = mem().read_u32(args.u32()) as u64;
            let me = std::sync::Arc::clone(&uc.get_data().identity);
            let saved = me.blocked.load(Ordering::Acquire);
            set_blocked(&me, (saved & !0xFFFF_FFFF) | mask);
            let before = me.delivered.load(Ordering::Acquire);
            deliver_pending();
            while me.delivered.load(Ordering::Acquire) == before {
                wait_on(signal_wait_key(me.handle), None);
            }
            set_blocked(&me, saved);
            fail(uc, EINTR)
        }),
        "raise" => handler!(|uc, args| {
            let signal = args.u32();
            if matches!(signal, 4 | 6 | 7 | 8 | 11) {
                let sp = uc.reg(13);
                let registers: Vec<String> = (0..16)
                    .map(|register| format!("r{register}={:#x}", uc.reg(register)))
                    .collect();
                let stack: Vec<String> = (0..32).map(|i| format!("{:#x}", mem().read_u32(sp + i * 4))).collect();
                log::line(&format!(
                    "[bridge] raise({signal}) from {}; stack: {}",
                    registers.join(" "),
                    stack.join(" ")
                ));
            }
            match send(current_handle(), signal) {
                0 => Ret::U32(0),
                error => fail(uc, error),
            }
        }),
        // Only this process can be signalled; SIGKILL to itself really ends it.
        "kill" => handler!(|uc, args| {
            let (pid, signal) = (args.i32(), args.u32());
            let own = pid == 0 || pid == std::process::id() as i32;
            if !own {
                log::line(&format!("[bridge] kill({pid}, {signal}) of another process ignored"));
                return Ret::U32(0);
            }
            if signal == SIGKILL {
                unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            }
            match send_to_process(signal, None) {
                0 => Ret::U32(0),
                error => fail(uc, error),
            }
        }),
        "__libc_current_sigrtmin" => handler!(|uc, args| Ret::U32(rt_signal_range().0)),
        "__libc_current_sigrtmax" => handler!(|uc, args| Ret::U32(rt_signal_range().1)),
        _ => super::signals_api28::handler(name),
    }
}

#[allow(non_snake_case)]
fn rt_signal_range() -> (u32, u32) {
    extern "C" {
        fn __libc_current_sigrtmin() -> libc::c_int;
        fn __libc_current_sigrtmax() -> libc::c_int;
    }
    unsafe { (__libc_current_sigrtmin() as u32, __libc_current_sigrtmax() as u32) }
}

pub(super) fn signal_wait_key(handle: u32) -> u64 {
    2 << 32 | u64::from(handle)
}

/// Atomically claims the lowest pending signal in `wanted`, sleeping until one arrives or timeout.
pub(super) fn wait_for_signals(
    uc: &Uc,
    wanted: u64,
    deadline: Option<Instant>,
    retry_on_handler: bool,
) -> Result<(u32, Option<SignalMetadata>), u32> {
    let me = std::sync::Arc::clone(&uc.get_data().identity);
    let previous_waiting = me.waiting_signals.swap(wanted, Ordering::SeqCst);
    let result = loop {
        if let Some(claimed) = claim_signal(&me, wanted) {
            break Ok(claimed);
        }
        if let Some(until) = deadline {
            if Instant::now() >= until {
                break Err(EAGAIN);
            }
        }
        let before = me.delivered.load(Ordering::Acquire);
        let outcome = wait_until(signal_wait_key(me.handle), deadline, || {
            ((me.pending.load(Ordering::Acquire) | process_pending_mask()) & wanted) == 0
                && me.delivered.load(Ordering::Acquire) == before
        });
        if !retry_on_handler && me.delivered.load(Ordering::Acquire) != before {
            break Err(EINTR);
        }
        if matches!(outcome, Wait::TimedOut)
            && ((me.pending.load(Ordering::Acquire) | process_pending_mask()) & wanted) == 0
        {
            break Err(EAGAIN);
        }
    };
    me.waiting_signals.store(previous_waiting, Ordering::SeqCst);
    result
}
