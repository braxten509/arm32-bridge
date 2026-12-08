//! Multi-threaded guest coordination: safe points, stopping the world, and signal-helper borrowing.
//!
//! Re-exported from `crate::engine::runtime`. Used by `call_guest`, `stubs`, `translator`, and
//! `crate::android::system_calls::{signals, threads}`. Uses `super::{engines, guest_lock, platform}`.
//!
//! In translator mode, guest threads run concurrently without a global guest lock. Each runner
//! tracks whether it is in guest code, outside, waiting, or parked so rare world-stops and
//! signal-helper deliveries synchronize safely.
//!
//! Main parts, in order: `parallel()` toggle, `Runner` registry, guest entry/exit and register
//! parking, signal-helper borrowing (`deliver_for`), `stop_world`, and `check_in`/`safe_point`.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use unicorn_engine::RegisterARM;

use crate::android::system_calls::threads::Identity;
use crate::engine::log;

use super::engines::engine;
use super::guest_lock::{preempt_flag_address, preempt_requested, share_gil, HELPER};
use super::stubs::clear_exclusive;
use super::suspension::{self, Suspension};
use super::{assert_no_bridge_locks, live_native, GuestCpu, Uc};

/// Host thread is currently executing translated guest code.
pub const IN_GUEST: u32 = 0;
/// Host thread is in a phone function, host code, or idle.
pub const OUTSIDE: u32 = 1;
/// Host thread is asleep in a bridge wait (wakes itself for signals).
pub const WAITING: u32 = 2;
/// Host thread is parked at a safe point during `stop_world`.
pub const PARKED: u32 = 3;

/// Times the world was stopped (reported with translator statistics).
pub static STOPS: AtomicU64 = AtomicU64::new(0);

static RUNNERS: Mutex<Vec<Arc<Runner>>> = Mutex::new(Vec::new());
static STOP: AtomicBool = AtomicBool::new(false);
static STOPPER: Mutex<()> = Mutex::new(());
static RELEASED: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

impl Runner {
    /// Whether Mach has requested that this runner stop.
    pub fn suspension_requested(&self) -> bool {
        self.suspension.requested()
    }
}

/// Per-engine coordination block for parallel execution, world-stops, and signal helpers.
pub struct Runner {
    pub state: AtomicU32,
    pub(super) suspension: Suspension,
    pub(super) host_thread: std::thread::ThreadId,
    /// Non-zero requests translated code to exit to the dispatcher at the next block boundary.
    pub attention: AtomicU32,
    /// Helper thread number (`signals.rs`), or 0 for normal guest threads.
    pub helper: u32,
    /// Saved r0-r14 plus resume address while parked inside a phone function.
    pub parked: [AtomicU32; 16],
    pub parked_valid: AtomicBool,
    pub thread_id: u32,
    pub errno_slot: u32,
    pub tls_block: u32,
    /// Current guest `TPIDRURO` thread pointer (may be updated via `__set_tls`).
    pub tls_pointer: AtomicU32,
    /// Top of the thread's guest stack (0 for an idle pooled engine).
    pub stack_top: u32,
}

/// Reports whether guest threads execute concurrently (translator mode without checker).
///
/// Set `ARM32_PARALLEL=0` or `debug.arm32bridge.parallel=0` to force single-threaded GIL mode.
pub fn parallel() -> bool {
    static PARALLEL: OnceLock<bool> = OnceLock::new();
    *PARALLEL.get_or_init(|| {
        let setting = std::env::var("ARM32_PARALLEL")
            .ok()
            .or_else(|| crate::translator::property("debug.arm32bridge.parallel"));
        crate::translator::enabled() && !crate::translator::check::enabled() && setting.as_deref() != Some("0")
    })
}

/// Marks this thread as leaving guest code for a phone function or host code.
pub fn leave_guest(uc: &Uc) {
    if parallel() || suspension::enabled() {
        uc.get_data().runner.state.store(OUTSIDE, Ordering::SeqCst);
    }
}

/// Transitions back into guest code, waiting if a world-stop or signal helper is active.
///
/// Pairs `SeqCst` stores of `runner.state` with `stop_world`'s `STOP` store and signal-helper
/// `borrower` stores so neither side misses the other.
pub fn enter_guest(uc: &Uc) {
    if !parallel() && !suspension::enabled() {
        return;
    }
    let (runner, identity) = (&uc.get_data().runner, &uc.get_data().identity);
    loop {
        runner.state.store(IN_GUEST, Ordering::SeqCst);
        if suspension::enabled() {
            let owner = suspension::owner(uc);
            if owner.suspension_requested() {
                suspension::wait(uc, &owner);
                continue;
            }
        }
        let stop = STOP.load(Ordering::SeqCst);
        if !stop && !borrowed_from(runner, identity) {
            return;
        }
        runner
            .state
            .store(if stop { PARKED } else { OUTSIDE }, Ordering::SeqCst);
        let (lock, released) = &RELEASED;
        let mut guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        while STOP.load(Ordering::SeqCst) || borrowed_from(runner, identity) {
            guard = released.wait(guard).unwrap_or_else(|poison| poison.into_inner());
        }
    }
}

/// Ends a signal helper's borrow of `identity` and wakes its thread if waiting to re-enter guest code.
pub fn clear_borrower(identity: &Identity) {
    let (lock, released) = &RELEASED;
    let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    identity.borrower.store(0, Ordering::SeqCst);
    released.notify_all();
}

/// Waits until no signal helper is borrowing `identity` before tearing down a finishing thread.
pub fn wait_for_borrow_end(identity: &Identity) {
    let started = Instant::now();
    let mut warned = false;
    let (lock, released) = &RELEASED;
    let mut guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    while identity.borrower.load(Ordering::SeqCst) != 0 {
        guard = released
            .wait_timeout(guard, Duration::from_millis(100))
            .unwrap_or_else(|poison| poison.into_inner())
            .0;
        if !warned && started.elapsed() > Duration::from_secs(5) {
            warned = true;
            log::line(&format!(
                "[bridge] thread {:#x} is finishing but a signal handler still runs for it after 5 s",
                identity.handle
            ));
        }
    }
}

/// Runs a thread's pending signal handlers on a signal helper using `target`'s parked registers.
pub fn deliver_for(identity: &Arc<Identity>, target: &Runner) {
    crate::android::system_calls::threads::adopt_identity(Some(Arc::clone(identity)));
    let uc = engine();
    {
        let flag = attention_flag_address(uc);
        let thread = uc.get_data_mut();
        thread.identity = Arc::clone(identity);
        thread.id = target.thread_id;
        thread.errno_slot = target.errno_slot;
        thread.tls_block = target.tls_block;
        thread.depth = 1;
        let pointer = {
            let logical = identity.tls_pointer.load(Ordering::Acquire);
            if logical != crate::android::system_calls::threads::TLS_UNSET {
                logical as u32
            } else {
                target.tls_pointer.load(Ordering::Acquire)
            }
        };
        let native = thread
            .native
            .get_or_insert_with(|| Box::new(crate::translator::Native::new(pointer, flag)));
        native.state.tls = pointer;
        for register in 0..15 {
            native.state.r[register] = target.parked[register].load(Ordering::Relaxed);
        }
        native.state.clear_exclusive();
        native.active = true;
    }
    let helper_tls = {
        let logical = identity.tls_pointer.load(Ordering::Acquire);
        if logical != crate::android::system_calls::threads::TLS_UNSET {
            logical as u32
        } else {
            target.tls_pointer.load(Ordering::Acquire)
        }
    };
    let _ = uc.reg_write(RegisterARM::C13_C0_3, helper_tls as u64);
    uc.get_data().runner.suspension.restore(target.suspension.saved());
    // Signals sent meanwhile poke this helper too.
    *identity
        .helper_runner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(Arc::clone(&uc.get_data().runner));
    let resume_before = uc
        .get_data_mut()
        .resume_at
        .replace(target.parked[15].load(Ordering::Relaxed));
    enter_guest(uc);
    crate::android::system_calls::signals::deliver_pending_on(uc);
    leave_guest(uc);
    uc.get_data_mut().resume_at = resume_before;
    let thread = uc.get_data_mut();
    thread.depth = 0;
    thread.fault = None;
    thread.exit_code = None;
    if let Some(native) = thread.native.as_mut() {
        native.active = false;
    }
    crate::android::system_calls::threads::adopt_identity(None);
}

/// Pauses every other guest thread at a safe point, runs `work`, and resumes them.
///
/// Used for rare changes no guest code may observe half-done (such as invalidating translated code).
/// Callers must hold no bridge locks; concurrent stoppers serialize on `STOPPER`.
pub fn stop_world<ResultValue>(uc: &Uc, work: impl FnOnce() -> ResultValue) -> ResultValue {
    if !parallel() {
        return work();
    }
    assert_no_bridge_locks("stopping every thread");
    let me = &uc.get_data().runner;
    let was = me.state.swap(PARKED, Ordering::SeqCst);
    let stopper = STOPPER.lock().unwrap_or_else(|poison| poison.into_inner());
    STOP.store(true, Ordering::SeqCst);
    let runners: Vec<Arc<Runner>> = RUNNERS.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
    for runner in &runners {
        runner.attention.store(1, Ordering::SeqCst);
    }
    let started = Instant::now();
    let mut warned = false;
    for runner in runners.iter().filter(|runner| !Arc::ptr_eq(runner, me)) {
        while runner.state.load(Ordering::SeqCst) == IN_GUEST {
            std::thread::yield_now();
            if !warned && started.elapsed() > Duration::from_secs(2) {
                warned = true;
                log::line("[bridge] stopping the world: a thread has not reached a safe point after 2 s");
            }
        }
    }
    STOPS.fetch_add(1, Ordering::Relaxed);
    let result = work();
    {
        let (lock, released) = &RELEASED;
        let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        STOP.store(false, Ordering::SeqCst);
        released.notify_all();
    }
    drop(stopper);
    me.state.store(was, Ordering::SeqCst);
    if was == IN_GUEST {
        enter_guest(uc);
    }
    result
}

/// Address of the flag checked at linked exits: per-runner attention in parallel mode, or `PREEMPT`.
pub fn attention_flag_address(uc: &Uc) -> u64 {
    if parallel() {
        uc.get_data().runner.attention.as_ptr() as u64
    } else {
        preempt_flag_address()
    }
}

/// Dispatcher hook between translated blocks: handles safe points (parallel) or GIL handoff.
pub fn check_in(uc: &mut Uc, resume: u32) {
    if parallel() {
        if uc.get_data().runner.attention.load(Ordering::Relaxed) != 0 {
            safe_point(uc, resume);
        }
    } else if preempt_requested() {
        share_gil(uc, resume);
    }
}

/// Clears this runner's attention flag, waits out any world-stop, and delivers pending signals.
pub fn safe_point(uc: &mut Uc, resume: u32) {
    let runner = Arc::clone(&uc.get_data().runner);
    runner.attention.store(0, Ordering::SeqCst);
    std::sync::atomic::fence(Ordering::SeqCst);
    if suspension::enabled() {
        let owner = suspension::owner(uc);
        if owner.suspension_requested() {
            park_registers(uc, resume);
            suspension::wait(uc, &owner);
            enter_guest(uc);
            clear_exclusive(uc);
        }
    }
    if STOP.load(Ordering::SeqCst) {
        if suspension::enabled() {
            park_registers(uc, resume);
        }
        runner.state.store(PARKED, Ordering::SeqCst);
        enter_guest(uc);
        // Stopped like an interrupt: clear any outstanding LDREX so STREX retries.
        clear_exclusive(uc);
    }
    let resume_before = uc.get_data_mut().resume_at.replace(resume);
    crate::android::system_calls::signals::deliver_pending_on(uc);
    uc.get_data_mut().resume_at = resume_before;
    let logical_tls = uc.get_data().identity.tls_pointer.load(Ordering::Acquire);
    if logical_tls != crate::android::system_calls::threads::TLS_UNSET {
        if let Some(native) = uc.get_data_mut().native.as_mut() {
            native.state.tls = logical_tls as u32;
        }
        let _ = uc.reg_write(RegisterARM::C13_C0_3, logical_tls);
    }
}

pub(super) fn new_runner(
    thread_id: u32,
    errno_slot: u32,
    tls_block: u32,
    tls_pointer: u32,
    stack_top: u32,
) -> Arc<Runner> {
    let runner = make_runner(thread_id, errno_slot, tls_block, tls_pointer, stack_top);
    RUNNERS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push(Arc::clone(&runner));
    runner
}

pub(super) fn make_runner(
    thread_id: u32,
    errno_slot: u32,
    tls_block: u32,
    tls_pointer: u32,
    stack_top: u32,
) -> Arc<Runner> {
    Arc::new(Runner {
        state: AtomicU32::new(OUTSIDE),
        suspension: Suspension::default(),
        host_thread: std::thread::current().id(),
        attention: AtomicU32::new(0),
        helper: HELPER.with(std::cell::Cell::get),
        parked: std::array::from_fn(|_| AtomicU32::new(0)),
        parked_valid: AtomicBool::new(false),
        thread_id,
        errno_slot,
        tls_block,
        tls_pointer: AtomicU32::new(tls_pointer),
        stack_top,
    })
}

pub(super) fn forget_runner(runner: &Arc<Runner>) {
    RUNNERS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .retain(|other| !Arc::ptr_eq(other, runner));
}

pub(super) fn park_registers(uc: &Uc, resume: u32) {
    if parallel() || suspension::enabled() {
        park(uc, &core_registers(uc), resume);
    }
}

pub(super) fn park(uc: &Uc, registers: &[u32; 16], resume: u32) {
    let runner = &uc.get_data().runner;
    if suspension::enabled() {
        runner.suspension.save(suspension::registers(uc, registers, resume));
    }
    if !parallel() {
        return;
    }
    for (parked, &value) in runner.parked[..15].iter().zip(&registers[..15]) {
        parked.store(value, Ordering::Relaxed);
    }
    runner.parked[15].store(resume, Ordering::Relaxed);
    runner.parked_valid.store(true, Ordering::Relaxed);
}

/// Reads r0-r15 once from whichever engine (translator or Unicorn) is live.
pub(super) fn core_registers(uc: &Uc) -> [u32; 16] {
    match live_native(uc) {
        Some(state) => state.r,
        None => std::array::from_fn(|index| uc.reg(index)),
    }
}

fn borrowed_from(runner: &Runner, identity: &Identity) -> bool {
    let borrower = identity.borrower.load(Ordering::SeqCst);
    borrower != 0 && borrower != runner.helper
}
