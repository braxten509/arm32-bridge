//! Guest-to-guest POSIX signals for 32-bit Android threads (Mono GC pause/resume and `sigaction`).
//!
//! Used by `super::handler_for`, `crate::engine::runtime` (delivering pending signals at safe
//! points), and `crate::android::app` (borrow stats). Uses `crate::engine::{log, runtime}` and
//! `super::threads`.
//!
//! Host signals never reach guest code; only signals sent by guest code are delivered. Signalled
//! threads run handlers when holding the guest lock or via a helper thread when parked in a
//! blocking host call under parallel mode.
//!
//! Guest layouts (bionic ARM32): `sigset_t` is one word and `struct sigaction` is `{ handler,
//! mask, flags, restorer }`. Main parts, in order: signal constants, `Signals` state, `send`,
//! parallel `helpers`, `deliver_pending`/`run_handler`, and `handler` dispatch.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use super::threads::{self, current_handle, current_identity, existing_current_handle, Identity};
use crate::engine::log;
use crate::engine::runtime::{self, engine, gil_held, mem, shared, ArgSource, GuestCpu, Handler, Ret, Uc};
use crate::handler;

pub(super) const SIG_DFL: u32 = 0;
pub(super) const SIG_IGN: u32 = 1;
pub(super) const SIG_BLOCK: u32 = 0;
pub(super) const SIG_UNBLOCK: u32 = 1;
pub(super) const SIG_SETMASK: u32 = 2;
const SA_SIGINFO: u32 = 0x4;
pub(super) const SA_RESTART: u32 = 0x1000_0000;
const SA_NODEFER: u32 = 0x4000_0000;
const SA_RESETHAND: u32 = 0x8000_0000;
pub(super) const SIGKILL: u32 = 9;
pub(super) const SIGSTOP: u32 = 19;
const SIGALRM: u32 = 14;
const SIGCHLD: u32 = 17;
const SIGCONT: u32 = 18;
const SIGURG: u32 = 23;
const SIGVTALRM: u32 = 26;
const SIGPROF: u32 = 27;
const SIGWINCH: u32 = 28;
pub(super) const SI_TIMER: i32 = -2;
pub(super) const SI_TKILL: i32 = -6;
pub(super) const SI_KERNEL: i32 = 0x80;
pub(super) const EAGAIN: u32 = 11;
pub(super) const EFAULT: u32 = 14;
pub(super) const EINVAL: u32 = 22;
pub(super) const EINTR: u32 = 4;
pub(super) const ESRCH: u32 = 3;
pub(super) const LAST_SIGNAL: u32 = 64;

/// Lock-free mirror of `Signals.process_pending` for cheap delivery checks.
static PROCESS_PENDING: AtomicU64 = AtomicU64::new(0);

/// siginfo_t is 128 bytes; ucontext_t (with VFP register space) 744.
pub(super) const SIGINFO_SIZE: u32 = 128;
const UCONTEXT_SIZE: u32 = 744;
/// Offsets in ucontext_t: uc_mcontext (struct sigcontext) and uc_sigmask.
const MCONTEXT: u32 = 20;
const MCONTEXT_REGS: u32 = MCONTEXT + 12;
const MCONTEXT_PC: u32 = MCONTEXT_REGS + 15 * 4;
const MCONTEXT_CPSR: u32 = MCONTEXT_PC + 4;
const SIGMASK: u32 = MCONTEXT + 84;

#[derive(Clone, Copy, Default)]
pub(super) struct Action {
    pub(super) handler: u32,
    pub(super) mask: u64,
    pub(super) flags: u32,
    pub(super) restorer: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SignalMetadata {
    pub(super) code: i32,
    pub(super) timer_id: u32,
    pub(super) overruns: i32,
    pub(super) value: u32,
}

/// Signal actions and queued per-signal metadata (per-thread pending/blocked sets live on `Identity`).
#[derive(Default)]
pub struct Signals {
    actions: HashMap<u32, Action>,
    metadata: HashMap<(u32, u32), SignalMetadata>,
    process_pending: u64,
    process_metadata: HashMap<u32, SignalMetadata>,
}

/// Whether `identity` has any thread- or process-directed unblocked pending signal.
pub fn has_deliverable(identity: &Identity) -> bool {
    let pending = identity.pending.load(Ordering::SeqCst) | PROCESS_PENDING.load(Ordering::SeqCst);
    (pending & !identity.blocked.load(Ordering::SeqCst)) != 0
}

/// Whether this thread has a signal it could run a handler for now.
pub fn any_pending() -> bool {
    has_deliverable(&current_identity())
}

pub(super) fn process_pending_mask() -> u64 {
    PROCESS_PENDING.load(Ordering::Acquire)
}

/// Whether the signal most recently delivered on `uc`'s thread had `SA_RESTART`.
pub(super) fn last_signal_restarts(uc: &Uc) -> bool {
    (uc.get_data().identity.last_signal_flags.load(Ordering::Acquire) & SA_RESTART) != 0
}

pub(super) fn bit(signal: u32) -> u64 {
    1u64 << (signal - 1)
}

/// SIGKILL and SIGSTOP can't be blocked.
fn blockable(mask: u64) -> u64 {
    mask & !(bit(SIGKILL) | bit(SIGSTOP))
}

pub(super) fn set_blocked(me: &Identity, mask: u64) {
    me.blocked.store(blockable(mask), Ordering::SeqCst);
}

/// Sends `signal` to guest thread `target`; returns an errno value (0 = sent).
pub(super) fn send(target: u32, signal: u32) -> u32 {
    send_with_metadata(target, signal, None)
}

/// Sends a process-directed signal onto the shared process queue and wakes one eligible thread.
pub(super) fn send_to_process(signal: u32, metadata: Option<SignalMetadata>) -> u32 {
    if signal > LAST_SIGNAL {
        return EINVAL;
    }
    if signal == 0 {
        return 0;
    }
    let mask_bit = bit(signal);
    let live = threads::all_live_identities();
    if live.is_empty() {
        return ESRCH;
    }
    let caller = existing_current_handle();
    let eligible = |identity: &threads::Identity| {
        let blocked = identity.blocked.load(Ordering::Acquire);
        let waited = identity.waiting_signals.load(Ordering::Acquire);
        (mask_bit & (!blocked | waited)) != 0
    };
    let any_waited = live
        .iter()
        .any(|identity| (identity.waiting_signals.load(Ordering::Acquire) & mask_bit) != 0);
    let any_unblocked = live
        .iter()
        .any(|identity| (identity.blocked.load(Ordering::Acquire) & mask_bit) == 0);
    let timer_default_ignored =
        metadata.is_some_and(|info| info.code == SI_KERNEL) && matches!(signal, SIGVTALRM | SIGPROF);
    {
        let mut runtime = shared();
        let signals = &mut runtime.state.signals;
        let action = signals.actions.get(&signal).copied().unwrap_or_default();
        if (action.handler == SIG_IGN || (action.handler == SIG_DFL && timer_default_ignored))
            && any_unblocked
            && !any_waited
        {
            return 0;
        }
        let already_pending = (signals.process_pending & mask_bit) != 0;
        merge_metadata(&mut signals.process_metadata, signal, already_pending, metadata);
        signals.process_pending |= mask_bit;
        PROCESS_PENDING.store(signals.process_pending, Ordering::SeqCst);
    }
    if let Some(chosen) = caller
        .and_then(|handle| {
            live.iter()
                .find(|identity| identity.handle == handle && eligible(identity))
        })
        .or_else(|| live.iter().find(|identity| eligible(identity)))
    {
        if (chosen.blocked.load(Ordering::Acquire) & mask_bit) == 0 {
            wake_target(chosen, caller);
        } else {
            runtime::wake_thread(chosen.handle);
        }
    }
    0
}

/// Sends `signal` with optional `metadata` to guest thread `target`.
pub(super) fn send_with_metadata(target: u32, signal: u32, metadata: Option<SignalMetadata>) -> u32 {
    if signal > LAST_SIGNAL {
        return EINVAL;
    }
    let Some(identity) = threads::identity(target) else {
        return ESRCH;
    };
    if signal == 0 {
        return 0;
    }
    let mask_bit = bit(signal);
    {
        let mut runtime = shared();
        let action = runtime.state.signals.actions.get(&signal).copied().unwrap_or_default();
        let blocked = identity.blocked.load(Ordering::SeqCst);
        let waited = identity.waiting_signals.load(Ordering::SeqCst);
        // Drop unblocked SIG_IGN (and default-action interval profiling timers) immediately;
        // blocked arrivals stay queued so `sigwait` can take them.
        let ignored_default = action.handler == SIG_DFL
            && metadata.is_some_and(|info| info.code == SI_KERNEL)
            && matches!(signal, SIGVTALRM | SIGPROF);
        if (action.handler == SIG_IGN || ignored_default) && (blocked & mask_bit) == 0 && (waited & mask_bit) == 0 {
            return 0;
        }
        let already_pending = (identity.pending.load(Ordering::SeqCst) & mask_bit) != 0;
        merge_metadata(
            &mut runtime.state.signals.metadata,
            (target, signal),
            already_pending,
            metadata,
        );
        identity.pending.fetch_or(mask_bit, Ordering::SeqCst);
    }
    let caller = existing_current_handle();
    let unblocked = (mask_bit & !identity.blocked.load(Ordering::SeqCst)) != 0;
    let being_waited = (mask_bit & identity.waiting_signals.load(Ordering::SeqCst)) != 0;
    if unblocked {
        wake_target(&identity, caller);
    } else if being_waited {
        runtime::wake_thread(target);
    }
    0
}

/// Atomically claims the lowest pending signal in `mask` (thread-directed first, then process-wide)
/// together with its paired metadata.
pub(super) fn claim_signal(me: &Identity, mask: u64) -> Option<(u32, Option<SignalMetadata>)> {
    let claimed = {
        let mut runtime = shared();
        let signals = &mut runtime.state.signals;
        let thread_ready = me.pending.load(Ordering::SeqCst) & mask;
        if thread_ready != 0 {
            let signal = thread_ready.trailing_zeros() + 1;
            me.pending.fetch_and(!bit(signal), Ordering::SeqCst);
            let metadata = signals.metadata.remove(&(me.handle, signal));
            Some((signal, metadata))
        } else {
            let process_ready = signals.process_pending & mask;
            if process_ready != 0 {
                let signal = process_ready.trailing_zeros() + 1;
                signals.process_pending &= !bit(signal);
                PROCESS_PENDING.store(signals.process_pending, Ordering::SeqCst);
                let metadata = signals.process_metadata.remove(&signal);
                Some((signal, metadata))
            } else {
                None
            }
        }
    };
    if let Some((_, Some(metadata))) = claimed {
        if metadata.code == SI_TIMER {
            super::libc_calls::record_timer_delivery(metadata.timer_id, metadata.overruns);
        }
    }
    claimed
}

fn claim_for_delivery(me: &Identity, mask: u64) -> Option<(u32, Action, Option<SignalMetadata>)> {
    let claimed = {
        let mut runtime = shared();
        let signals = &mut runtime.state.signals;
        let thread_ready = me.pending.load(Ordering::SeqCst) & mask;
        let (signal, metadata) = if thread_ready != 0 {
            let signal = thread_ready.trailing_zeros() + 1;
            me.pending.fetch_and(!bit(signal), Ordering::SeqCst);
            (signal, signals.metadata.remove(&(me.handle, signal)))
        } else {
            let process_ready = signals.process_pending & mask;
            if process_ready == 0 {
                return None;
            }
            let signal = process_ready.trailing_zeros() + 1;
            signals.process_pending &= !bit(signal);
            PROCESS_PENDING.store(signals.process_pending, Ordering::SeqCst);
            (signal, signals.process_metadata.remove(&signal))
        };
        let action = signals.actions.get(&signal).copied().unwrap_or_default();
        if action.flags & SA_RESETHAND != 0 {
            signals.actions.remove(&signal);
        }
        (signal, action, metadata)
    };
    if let Some(metadata) = claimed.2 {
        if metadata.code == SI_TIMER {
            super::libc_calls::record_timer_delivery(metadata.timer_id, metadata.overruns);
        }
    }
    Some(claimed)
}

fn merge_metadata<Key: Eq + std::hash::Hash>(
    table: &mut HashMap<Key, SignalMetadata>,
    key: Key,
    already_pending: bool,
    metadata: Option<SignalMetadata>,
) {
    match metadata {
        Some(incoming) if already_pending && incoming.code == SI_TIMER => {
            if let Some(existing) = table.get_mut(&key) {
                if existing.code == SI_TIMER && existing.timer_id == incoming.timer_id {
                    existing.overruns = existing.overruns.saturating_add(1).saturating_add(incoming.overruns);
                    return;
                }
            }
            table.insert(key, incoming);
        }
        Some(incoming) => {
            table.insert(key, incoming);
        }
        None => {
            if !already_pending {
                table.remove(&key);
            }
        }
    }
}

fn wake_target(identity: &Identity, caller: Option<u32>) {
    let target = identity.handle;
    let runner = identity
        .runner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    for runner in [
        runner.as_ref(),
        identity
            .helper_runner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        runner.attention.store(1, Ordering::SeqCst);
    }
    runtime::wake_thread(target);
    if runtime::parallel() && caller != Some(target) {
        super::signal_helpers::request(target);
    }
    if caller == Some(target) {
        deliver_pending();
    }
}

pub fn borrows() -> u64 {
    super::signal_helpers::BORROWS.load(Ordering::Relaxed)
}

/// Runs handlers for this thread's pending, unblocked signals. Only while the
/// thread is inside guest code (parked in a phone function); otherwise they
/// wait until it is. Returns whether any handler ran.
pub fn deliver_pending() -> bool {
    if !gil_held() {
        return false;
    }
    deliver_pending_on(engine())
}

/// `deliver_pending` for the thread running `uc` (cheap when nothing is pending).
pub fn deliver_pending_on(uc: &mut Uc) -> bool {
    if uc.get_data().depth == 0 || !has_deliverable(&uc.get_data().identity) {
        return false;
    }
    let me = std::sync::Arc::clone(&uc.get_data().identity);
    let runner = std::sync::Arc::clone(&uc.get_data().runner);
    let was = runner.state.load(Ordering::SeqCst);
    let entered = runtime::parallel() && was != runtime::IN_GUEST;
    if entered {
        runtime::enter_guest(uc);
    }
    let mut delivered = false;
    loop {
        let blocked = me.blocked.load(Ordering::SeqCst);
        let Some((signal, action, metadata)) = claim_for_delivery(&me, !blocked) else {
            break;
        };
        if run_handler(uc, &me, signal, action, metadata, blocked) {
            delivered = true;
        }
        if uc.get_data().exit_code.is_some() || uc.get_data().fault.is_some() {
            break;
        }
    }
    if entered {
        runner.state.store(was, Ordering::SeqCst);
    }
    delivered
}

/// Calls the guest handler with a siginfo_t and a ucontext_t describing where
/// the thread is parked (the phone function's return address).
fn run_handler(
    uc: &mut Uc,
    me: &Identity,
    signal: u32,
    action: Action,
    metadata: Option<SignalMetadata>,
    blocked: u64,
) -> bool {
    if action.handler == SIG_IGN {
        return false;
    }
    if action.handler == SIG_DFL {
        let ignored_timer_default =
            metadata.is_some_and(|info| info.code == SI_KERNEL) && matches!(signal, SIGVTALRM | SIGPROF);
        if matches!(signal, SIGCHLD | SIGCONT | SIGURG | SIGWINCH) || ignored_timer_default {
            return false;
        }
        log::line(&format!("[bridge] signal {signal} terminated guest (SIG_DFL)"));
        uc.get_data_mut().exit_code = Some(128 + signal as i32);
        uc.stop();
        return true;
    }
    me.last_signal_flags.store(action.flags, Ordering::Release);
    let mut during = blocked | action.mask;
    if action.flags & SA_NODEFER == 0 {
        during |= bit(signal);
    }
    set_blocked(me, during);

    // The frame goes on the thread's own stack, below its stack pointer, as the
    // kernel puts it: a garbage collector's pause handler (Boehm GC in Mono)
    // scans the stack from its own frame up and counts on finding the
    // interrupted code's registers there.
    let interrupted_sp = uc.reg(13);
    let frame = interrupted_sp.wrapping_sub(SIGINFO_SIZE + UCONTEXT_SIZE) & !7;
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(frame), 0, (SIGINFO_SIZE + UCONTEXT_SIZE) as usize) };
    let info = frame;
    memory.write_u32(info, signal);
    if let Some(info_data) = metadata {
        memory.write_u32(info + 8, info_data.code as u32);
        memory.write_u32(info + 12, info_data.timer_id);
        memory.write_u32(info + 16, info_data.overruns as u32);
        memory.write_u32(info + 20, info_data.value);
    } else {
        memory.write_u32(info + 8, SI_TKILL as u32);
        memory.write_u32(info + 12, std::process::id());
    }
    let context = frame + SIGINFO_SIZE;
    for register in 0..15 {
        memory.write_u32(context + MCONTEXT_REGS + register as u32 * 4, uc.reg(register));
    }
    // Parked in a phone function: the thread carries on at its return address.
    let resume = runtime::resume_point(uc).unwrap_or_else(|| uc.reg(14));
    let thumb = resume & 1;
    memory.write_u32(context + MCONTEXT_PC, resume & !1);
    memory.write_u32(context + MCONTEXT_CPSR, 0x10 | (thumb << 5));
    memory.write_u32(context + MCONTEXT + 8, blocked as u32);
    memory.write_u32(context + SIGMASK, blocked as u32);
    memory.write_u32(context + SIGMASK + 4, (blocked >> 32) as u32);

    let is_timer =
        metadata.is_some_and(|info| info.code == SI_TIMER) || matches!(signal, SIGALRM | SIGVTALRM | SIGPROF);
    static TIMER_LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let log_delivery = !is_timer || TIMER_LOGS.fetch_add(1, Ordering::Relaxed) < 3;
    let before = log_delivery.then(|| (0..16).map(|register| uc.reg(register)).collect::<Vec<u32>>());
    let arguments: &[u32] = if action.flags & SA_SIGINFO != 0 {
        &[signal, info, context]
    } else {
        &[signal]
    };
    // The handler runs below the frame; the thread's own stack pointer comes back after.
    uc.set_reg(13, frame);
    if let Err(error) = runtime::call_guest(uc, action.handler, arguments) {
        log::line(&format!("[bridge] handler for signal {signal} stopped: {error}"));
    }
    uc.set_reg(13, interrupted_sp);
    if let Some(before) = before {
        let after: Vec<u32> = (0..16).map(|register| uc.reg(register)).collect();
        let changed: Vec<String> = (0..16)
            .filter(|&register| before[register] != after[register])
            .map(|register| format!("r{register} {:#x}->{:#x}", before[register], after[register]))
            .collect();
        log::line(&format!(
            "[signal] {signal} ran on thread {} (depth {}); registers changed: {}",
            current_handle(),
            uc.get_data().depth,
            if changed.is_empty() {
                "none".to_string()
            } else {
                changed.join(", ")
            }
        ));
    }
    if memory.read_u32(context + MCONTEXT_PC) != resume & !1 {
        log::line(&format!(
            "[bridge] handler for signal {signal} moved the resume point; not supported"
        ));
    }
    // Returning from a handler restores the mask saved in the context.
    let restored = memory.read_u32(context + SIGMASK) as u64 | (memory.read_u32(context + SIGMASK + 4) as u64) << 32;
    set_blocked(me, restored);
    me.delivered.fetch_add(1, Ordering::AcqRel);
    true
}

/// Changes this thread's blocked set (pthread_sigmask / sigprocmask).
fn change_mask(how: u32, set: u32, old: u32) -> u32 {
    let me = current_identity();
    let current = me.blocked.load(Ordering::Acquire);
    let next = if set != 0 {
        let given = mem().read_u32(set) as u64;
        let updated = match how {
            SIG_BLOCK => current | given,
            SIG_UNBLOCK => current & !given,
            SIG_SETMASK => (current & !0xFFFF_FFFF) | given,
            _ => return EINVAL,
        };
        Some(updated)
    } else {
        None
    };
    if old != 0 {
        mem().write_u32(old, current as u32);
    }
    if let Some(updated) = next {
        set_blocked(&me, updated);
        deliver_pending();
    }
    0
}

pub(super) fn fail(uc: &Uc, error: u32) -> Ret {
    mem().write_u32(uc.get_data().errno_slot, error);
    Ret::U32(u32::MAX)
}

/// Stores a new action for `signal`, returning the old one.
pub(super) fn set_action(signal: u32, action: Option<Action>) -> Action {
    let mut shared = shared();
    let signals = &mut shared.state.signals;
    let old = signals.actions.get(&signal).copied().unwrap_or_default();
    if let Some(action) = action {
        signals.actions.insert(signal, action);
        if action.handler == SIG_IGN {
            let mask_bit = bit(signal);
            signals.metadata.retain(|&(_, queued), _| queued != signal);
            signals.process_pending &= !mask_bit;
            signals.process_metadata.remove(&signal);
            PROCESS_PENDING.store(signals.process_pending, Ordering::SeqCst);
            threads::clear_pending_all(mask_bit);
        }
    }
    old
}

/// A handler set by a game whose own system (an iPhone's) keeps its handlers elsewhere.
pub struct SharedHandler {
    pub handler: u32,
    pub mask: u32,
    /// The handler takes three arguments.
    pub with_information: bool,
    pub restarts: bool,
    /// The handler serves one signal, then the default comes back.
    pub only_once: bool,
    /// The same signal may come again while it is handled.
    pub may_nest: bool,
}

/// Enters such a handler here, where timers and signals between threads look for it.
///
/// Signals keep the number the game's system gives them.
pub fn share_handler(signal: u32, shared: &SharedHandler) {
    let flag = |wanted: bool, flag: u32| if wanted { flag } else { 0 };
    let action = Action {
        handler: shared.handler,
        mask: u64::from(shared.mask),
        flags: flag(shared.with_information, SA_SIGINFO)
            | flag(shared.restarts, SA_RESTART)
            | flag(shared.only_once, SA_RESETHAND)
            | flag(shared.may_nest, SA_NODEFER),
        ..Action::default()
    };
    set_action(signal, Some(action));
}

/// The signals this thread blocks, numbers 1 to 32 from the lowest bit on.
pub fn blocked_signals() -> u32 {
    current_identity().blocked.load(Ordering::SeqCst) as u32
}

pub fn set_blocked_signals(mask: u32) {
    let me = current_identity();
    let above = me.blocked.load(Ordering::SeqCst) & !u64::from(u32::MAX);
    me.blocked.store(above | u64::from(mask), Ordering::SeqCst);
}

/// Queues a signal for one thread and wakes it; returns an errno value (0 = sent).
pub fn send_to_thread(thread: u32, signal: u32) -> u32 {
    send(thread, signal)
}

/// Updates only `SA_RESTART` on `signal`'s stored action under one lock acquisition.
pub(super) fn set_restart_flag(signal: u32, restart: bool) {
    let mut shared = shared();
    let entry = shared.state.signals.actions.entry(signal).or_default();
    if restart {
        entry.flags |= SA_RESTART;
    } else {
        entry.flags &= !SA_RESTART;
    }
}

pub fn handler(name: &str) -> Option<Handler> {
    match name {
        "sigaction" | "__sigaction" => handler!(|uc, args| {
            let (signal, action, old) = (args.u32(), args.u32(), args.u32());
            if signal == 0 || signal > LAST_SIGNAL || (action != 0 && (signal == SIGKILL || signal == SIGSTOP)) {
                return fail(uc, EINVAL);
            }
            let new = (action != 0).then(|| Action {
                handler: mem().read_u32(action),
                mask: u64::from(mem().read_u32(action + 4)),
                flags: mem().read_u32(action + 8),
                restorer: mem().read_u32(action + 12),
            });
            let previous = set_action(signal, new);
            if old != 0 {
                mem().write_u32(old, previous.handler);
                mem().write_u32(old + 4, previous.mask as u32);
                mem().write_u32(old + 8, previous.flags);
                mem().write_u32(old + 12, previous.restorer);
            }
            Ret::U32(0)
        }),
        "pthread_sigmask" => handler!(|uc, args| {
            let (how, set, old) = (args.u32(), args.u32(), args.u32());
            Ret::U32(change_mask(how, set, old))
        }),
        "sigprocmask" => handler!(|uc, args| {
            let (how, set, old) = (args.u32(), args.u32(), args.u32());
            match change_mask(how, set, old) {
                0 => Ret::U32(0),
                error => fail(uc, error),
            }
        }),
        "pthread_kill" => handler!(|uc, args| {
            let (thread, signal) = (args.u32(), args.u32());
            Ret::U32(send(thread, signal))
        }),
        _ => super::signals_extra::handler(name),
    }
}
