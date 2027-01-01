//! POSIX thread identities, lifecycle, attributes, and thread-specific keys for 32-bit guests.
//!
//! Used by `super::handler_for`, `super::{egl, signals}`, `crate::engine::runtime`,
//! `crate::android::app`, and `ios/src/guest32/`. Uses `crate::engine::{log, runtime}`,
//! `super::{gles, jni_host}`, and its submodules (`attributes`, `linux_calls`, `pacing`,
//! `scheduling`, `sync`).
//!
//! Each guest thread runs on a real host thread with its own CPU engine. Locks and waits live
//! in `sync`, raw ARM Linux syscalls and futexes in `linux_calls`, and frame-limiter sleep and
//! yield pacing in `pacing`.
//!
//! Main parts, in order: submodules and re-exports, `Threads` and `Identity` types, identity
//! lookup helpers, thread lifecycle and TLS `handler` dispatch, and thread runner helpers.

mod api28_sync;
mod attributes;
mod linux_calls;
mod pacing;
mod scheduling;
mod sync;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::jni_host;
use crate::engine::log;
use crate::engine::memory::{layout, PAGE};
use crate::engine::runtime::{
    self, call_guest, drop_engine, engine, hold_gil, mem, shared, stop_with_fault, wait_until, wake_on, wake_on_count,
    ArgSource, Handler, Ret, Uc,
};
use crate::handler;

pub use attributes::{register_atfork, register_thread_atexit, run_thread_atexit};
pub use linux_calls::linux_syscall;
pub use pacing::{frame_shown, target_window_refresh_rate, TARGET_REFRESH_RATE};
pub use sync::lock_if_free;

pub(super) const EPERM: u32 = 1;
pub(super) const ESRCH: u32 = 3;
pub(super) const EINTR: u32 = 4;
pub(super) const EAGAIN: u32 = 11;
pub(super) const EFAULT: u32 = 14;
pub(super) const EBUSY: u32 = 16;
pub(super) const EINVAL: u32 = 22;
pub(super) const ERANGE: u32 = 34;
pub(super) const EDEADLK: u32 = 35;
pub(super) const ENOSYS: u32 = 38;
pub(super) const ENOTSUP: u32 = 95;
pub(super) const ETIMEDOUT: u32 = 110;

const MINIMUM_CUSTOM_STACK: u32 = 8192;
const MAXIMUM_REQUESTED_STACK: u32 = 16 << 20;
pub const TLS_UNSET: u64 = u64::MAX;
const FIRST_HANDLE: u32 = 0x1000;
/// Most thread-specific data keys a program can make (bionic allows 128).
const KEYS: usize = 1024;
const KEY_LIVE: u64 = 1 << 63;
const THREAD_EXIT: &str = "guest thread called pthread_exit";

/// Every guest thread by pthread_t (finished ones stay, marked dead: handles are never reused).
static IDENTITIES: Mutex<Option<HashMap<u32, Arc<Identity>>>> = Mutex::new(None);
static NEXT_HANDLE: AtomicU32 = AtomicU32::new(FIRST_HANDLE);
/// Thread-specific data keys: bit 63 = in use, low 32 bits = destructor.
static KEY_SLOTS: [AtomicU64; KEYS] = [const { AtomicU64::new(0) }; KEYS];
static NEXT_KEY: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static SELF: RefCell<Option<Arc<Identity>>> = const { RefCell::new(None) };
    /// Set by pthread_exit: the value the thread returns once its guest calls unwind.
    static EXIT_VALUE: Cell<Option<u32>> = const { Cell::new(None) };
}

#[derive(Default)]
pub struct Threads {
    /// pthread_t -> (finished, return value, detached).
    records: HashMap<u32, (bool, u32, bool)>,
    /// Condition variables whose timed waits use CLOCK_MONOTONIC deadlines.
    pub(super) monotonic_conditions: HashSet<u32>,
    /// Registered `pthread_atfork` callbacks: `(prepare, parent, child)`.
    pub(super) atfork_handlers: Vec<(u32, u32, u32)>,
}

/// One guest thread (a pthread_t): its signals and thread-specific data. Made
/// when the handle is handed out, so a signal can be sent before the thread runs.
pub struct Identity {
    pub handle: u32,
    /// Host Linux thread id (`gettid`), filled when the thread starts running.
    pub host_tid: AtomicI32,
    /// Logical guest `TPIDRURO` thread pointer (`__set_tls`), or `TLS_UNSET` before adoption.
    pub tls_pointer: AtomicU64,
    /// Optional caller-owned `(stack_base, stack_size)` from `pthread_attr_setstack`.
    pub custom_stack: Option<(u32, u32)>,
    /// Optional bridge-allocated stack size from `pthread_attr_setstacksize` when non-default.
    pub requested_stack_size: Option<u32>,
    /// Signals sent and not delivered yet / blocked (bit n-1 = signal n).
    pub pending: AtomicU64,
    pub blocked: AtomicU64,
    /// Signals this thread is currently waiting for in `sigwait` / `__rt_sigtimedwait`.
    pub waiting_signals: AtomicU64,
    /// Flags (`SA_*`) of the signal handler most recently delivered on this thread.
    pub last_signal_flags: AtomicU32,
    /// Guest address set by `__set_tid_address` to clear and futex-wake on thread exit.
    pub clear_child_tid: AtomicU32,
    /// Handlers run so far (sigsuspend waits for this to change).
    pub delivered: AtomicU64,
    /// Set once the thread has finished; signals to it then fail with ESRCH.
    pub dead: AtomicBool,
    /// Set once the thread is finishing: no new helper may stand in for it.
    pub exiting: AtomicBool,
    /// pthread_getspecific / pthread_setspecific values by key.
    values: Box<[AtomicU32]>,
    /// Per-thread C++ `thread_local` destructors registered by `__cxa_thread_atexit_impl`.
    pub(super) thread_atexit: Mutex<Vec<(u32, u32)>>,
    /// The host thread running this guest thread's code, told when a signal comes.
    pub runner: Mutex<Option<Arc<runtime::Runner>>>,
    /// The signal helper standing in for this thread while it is stuck in a
    /// phone function (its number, 0 = none), and that helper's runner.
    pub borrower: AtomicU32,
    pub helper_runner: Mutex<Option<Arc<runtime::Runner>>>,
}

impl Identity {
    pub(crate) fn new(handle: u32) -> Identity {
        Self::with_options(handle, 0, None, None)
    }

    fn with_options(
        handle: u32,
        initial_blocked: u64,
        custom_stack: Option<(u32, u32)>,
        requested_stack_size: Option<u32>,
    ) -> Identity {
        Identity {
            handle,
            host_tid: AtomicI32::new(0),
            tls_pointer: AtomicU64::new(TLS_UNSET),
            custom_stack,
            requested_stack_size,
            pending: AtomicU64::new(0),
            blocked: AtomicU64::new(initial_blocked),
            waiting_signals: AtomicU64::new(0),
            last_signal_flags: AtomicU32::new(0),
            clear_child_tid: AtomicU32::new(0),
            delivered: AtomicU64::new(0),
            dead: AtomicBool::new(false),
            exiting: AtomicBool::new(false),
            values: (0..KEYS).map(|_| AtomicU32::new(0)).collect(),
            thread_atexit: Mutex::new(Vec::new()),
            runner: Mutex::new(None),
            borrower: AtomicU32::new(0),
            helper_runner: Mutex::new(None),
        }
    }
}

/// This thread's guest identity, handing one out on first use.
pub fn current_identity() -> Arc<Identity> {
    SELF.with(|me| {
        Arc::clone(me.borrow_mut().get_or_insert_with(|| {
            let created = new_identity();
            created.host_tid.store(unsafe { libc::gettid() }, Ordering::Release);
            created
        }))
    })
}

/// A signal helper takes on (Some) or gives back (None) the identity of the
/// thread it stands in for.
pub fn adopt_identity(identity: Option<Arc<Identity>>) {
    SELF.with(|me| *me.borrow_mut() = identity);
}

/// Returns this thread's guest identity only if this host thread is already a guest thread.
pub fn existing_current_identity() -> Option<Arc<Identity>> {
    SELF.with(|me| me.borrow().clone())
}

/// Returns this thread's `pthread_t` without registering a host service thread as a guest thread.
pub fn existing_current_handle() -> Option<u32> {
    existing_current_identity().map(|me| me.handle)
}

/// This thread's pthread_t, handing one out on first use.
pub fn current_handle() -> u32 {
    current_identity().handle
}

/// The live thread with handle `handle`.
pub fn identity(handle: u32) -> Option<Arc<Identity>> {
    let identities = IDENTITIES.lock().unwrap_or_else(|poison| poison.into_inner());
    identities
        .as_ref()?
        .get(&handle)
        .filter(|found| !found.dead.load(Ordering::Acquire))
        .cloned()
}

/// The live thread with Linux thread id `tid`.
pub fn identity_by_tid(tid: i32) -> Option<Arc<Identity>> {
    if tid <= 0 {
        return None;
    }
    if tid == unsafe { libc::gettid() } {
        return Some(current_identity());
    }
    let identities = IDENTITIES.lock().unwrap_or_else(|poison| poison.into_inner());
    identities
        .as_ref()?
        .values()
        .find(|found| !found.dead.load(Ordering::Acquire) && found.host_tid.load(Ordering::Acquire) == tid)
        .cloned()
}

/// Returns the live host Linux thread id for guest `handle`, waiting briefly if it just spawned.
pub fn thread_tid(handle: u32) -> Option<i32> {
    let found = identity(handle)?;
    loop {
        let tid = found.host_tid.load(Ordering::Acquire);
        if tid != 0 {
            return Some(tid);
        }
        if found.dead.load(Ordering::Acquire) {
            return None;
        }
        wait_until(tid_key(handle), None, || {
            found.host_tid.load(Ordering::Acquire) == 0 && !found.dead.load(Ordering::Acquire)
        });
    }
}

/// Returns every live guest thread identity (for process-directed signal delivery).
pub fn all_live_identities() -> Vec<Arc<Identity>> {
    let identities = IDENTITIES.lock().unwrap_or_else(|poison| poison.into_inner());
    identities
        .as_ref()
        .map(|table| {
            table
                .values()
                .filter(|found| !found.dead.load(Ordering::Acquire))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Clears pending signal bit `mask_bit` across every live guest thread (on `SIG_IGN`).
pub fn clear_pending_all(mask_bit: u64) {
    for found in all_live_identities() {
        found.pending.fetch_and(!mask_bit, Ordering::AcqRel);
    }
}

/// Spawns a detached guest thread running `start(argument)` with an optional custom stack and
/// post-teardown cleanup callback (invoked after the guest engine and stack are released).
pub fn spawn_detached_with_cleanup(
    start: u32,
    argument: u32,
    custom_stack: Option<(u32, u32)>,
    on_exit: Option<Box<dyn FnOnce() + Send>>,
) -> Result<u32, u32> {
    let identity = new_identity_with(0, custom_stack, None);
    let handle = identity.handle;
    shared().state.threads.records.insert(handle, (false, 0, true));
    let spawned = std::thread::Builder::new()
        .name(format!("arm32-guest-{handle:x}"))
        .spawn({
            let identity = Arc::clone(&identity);
            move || run_thread(identity, start, argument, on_exit)
        });
    match spawned {
        Ok(_) => Ok(handle),
        Err(_) => {
            shared().state.threads.records.remove(&handle);
            retire_identity(&identity);
            Err(EAGAIN)
        }
    }
}

/// Whether `handle` is a thread that exists (and hasn't finished).
pub fn is_live(handle: u32) -> bool {
    identity(handle).is_some()
}

/// The guest stack (top, size) of live thread `handle`, once it has run guest code.
pub fn guest_stack(handle: u32) -> Option<(u32, u32)> {
    let found = identity(handle)?;
    if let Some((base, size)) = found.custom_stack {
        return Some((base.wrapping_add(size) & !7, size));
    }
    let runner = found
        .runner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()?;
    let size = found
        .requested_stack_size
        .unwrap_or_else(|| stack_size(runner.thread_id));
    (runner.stack_top != 0).then_some((runner.stack_top, size))
}

pub fn handler(name: &str) -> Option<Handler> {
    sync::handler(name)
        .or_else(|| api28_sync::handler(name))
        .or_else(|| linux_calls::handler(name))
        .or_else(|| attributes::handler(name))
        .or_else(|| scheduling::handler(name))
        .or_else(|| pacing::handler(name))
        .or_else(|| thread_handler(name))
}

/// Returns -1 with the guest's errno set to `error`.
pub(super) fn fail_with(uc: &Uc, error: u32) -> Ret {
    mem().write_u32(uc.get_data().errno_slot, error);
    Ret::U32(u32::MAX)
}

fn thread_handler(name: &str) -> Option<Handler> {
    match name {
        "pthread_attr_init" => handler!(|uc, args| {
            write_attributes(args.u32(), 0, 0, runtime::THREAD_STACK_SIZE);
            Ret::U32(0)
        }),
        "pthread_attr_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_attr_setdetachstate" => handler!(|uc, args| {
            let (attributes, detached) = (args.u32(), args.u32());
            if detached > 1 {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(attributes, (mem().read_u32(attributes) & !1) | detached);
            Ret::U32(0)
        }),
        "pthread_attr_getdetachstate" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes) & 1);
            Ret::U32(0)
        }),
        "pthread_attr_setstacksize" => handler!(|uc, args| {
            let (attributes, size) = (args.u32(), args.u32());
            if size < MINIMUM_CUSTOM_STACK {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(attributes + 8, size);
            Ret::U32(0)
        }),
        "pthread_attr_getstacksize" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes + 8));
            Ret::U32(0)
        }),
        "pthread_attr_getstack" => handler!(|uc, args| {
            let (attributes, base_out, size_out) = (args.u32(), args.u32(), args.u32());
            mem().write_u32(base_out, mem().read_u32(attributes + 4));
            mem().write_u32(size_out, mem().read_u32(attributes + 8));
            Ret::U32(0)
        }),
        // The calling thread's real guest stack (garbage collectors scan it).
        "pthread_getattr_np" => handler!(|uc, args| {
            let (thread, attributes) = (args.u32(), args.u32());
            if let Some((top, size)) = guest_stack(thread) {
                let base = identity(thread)
                    .and_then(|found| found.custom_stack.map(|(base, _)| base))
                    .unwrap_or_else(|| top - size);
                write_attributes(attributes, 0, base, size);
                return Ret::U32(0);
            }
            if thread != current_handle() {
                write_attributes(attributes, 0, 0, runtime::THREAD_STACK_SIZE);
                return Ret::U32(0);
            }
            let data = uc.get_data();
            let (base, size) = data.identity.custom_stack.unwrap_or_else(|| {
                let effective_size = data
                    .identity
                    .requested_stack_size
                    .unwrap_or_else(|| stack_size(data.id));
                (data.stack_top - effective_size, effective_size)
            });
            write_attributes(attributes, 0, base, size);
            Ret::U32(0)
        }),
        "pthread_getschedparam" => handler!(|uc, args| {
            let (_thread, policy, parameters) = (args.u32(), args.u32(), args.u32());
            mem().write_u32(policy, 0);
            mem().write_u32(parameters, 0);
            Ret::U32(0)
        }),
        "pthread_setschedparam" => handler!(|uc, args| Ret::U32(0)),
        "pthread_self" => handler!(|uc, args| Ret::U32(uc.get_data().identity.handle)),
        "pthread_exit" => handler!(|uc, args| {
            EXIT_VALUE.with(|slot| slot.set(Some(args.u32())));
            stop_with_fault(uc, THREAD_EXIT.into());
            Ret::Void
        }),
        "pthread_equal" => handler!(|uc, args| {
            let (x, y) = (args.u32(), args.u32());
            Ret::U32((x == y) as u32)
        }),
        "pthread_create" => handler!(|uc, args| {
            let (out, attributes, start, argument) = (args.u32(), args.u32(), args.u32(), args.u32());
            let mut detached = false;
            let mut custom_stack = None;
            let mut requested_stack_size = None;
            if attributes != 0 {
                let memory = mem();
                detached = memory.read_u32(attributes) & 1 != 0;
                let stack_base = memory.read_u32(attributes + 4);
                let stack_size = memory.read_u32(attributes + 8);
                if stack_base != 0 {
                    if stack_size < MINIMUM_CUSTOM_STACK
                        || ((stack_base | stack_size) & (PAGE - 1)) != 0
                        || !layout().mapped(stack_base, u64::from(stack_base) + u64::from(stack_size))
                    {
                        return Ret::U32(EINVAL);
                    }
                    custom_stack = Some((stack_base, stack_size));
                } else if stack_size != 0 && stack_size != runtime::THREAD_STACK_SIZE {
                    if !(MINIMUM_CUSTOM_STACK..=MAXIMUM_REQUESTED_STACK).contains(&stack_size) {
                        return Ret::U32(EINVAL);
                    }
                    let rounded = (stack_size + PAGE - 1) & !(PAGE - 1);
                    if rounded > runtime::THREAD_STACK_SIZE {
                        requested_stack_size = Some(rounded);
                    }
                }
            }
            let inherited_mask = uc.get_data().identity.blocked.load(Ordering::Acquire);
            let identity = new_identity_with(inherited_mask, custom_stack, requested_stack_size);
            let handle = identity.handle;
            shared().state.threads.records.insert(handle, (false, 0, detached));
            mem().write_u32(out, handle);
            let spawned = std::thread::Builder::new()
                .name(format!("arm32-guest-{handle:x}"))
                .spawn({
                    let identity = Arc::clone(&identity);
                    move || run_thread(identity, start, argument, None)
                });
            match spawned {
                Ok(_) => Ret::U32(0),
                Err(_) => {
                    shared().state.threads.records.remove(&handle);
                    retire_identity(&identity);
                    Ret::U32(EAGAIN)
                }
            }
        }),
        "pthread_detach" => handler!(|uc, args| {
            let handle = args.u32();
            let mut shared = shared();
            let records = &mut shared.state.threads.records;
            match records.get(&handle).copied() {
                Some((true, _, _)) => {
                    records.remove(&handle);
                    Ret::U32(0)
                }
                Some((false, value, _)) => {
                    records.insert(handle, (false, value, true));
                    Ret::U32(0)
                }
                None => Ret::U32(ESRCH),
            }
        }),
        "pthread_join" => handler!(|uc, args| {
            let (handle, out) = (args.u32(), args.u32());
            loop {
                let record = shared().state.threads.records.get(&handle).copied();
                match record {
                    None => return Ret::U32(ESRCH),
                    Some((true, value, _)) => {
                        shared().state.threads.records.remove(&handle);
                        if out != 0 {
                            mem().write_u32(out, value);
                        }
                        return Ret::U32(0);
                    }
                    Some(_) => {
                        wait_until(join_key(handle), None, || {
                            !matches!(shared().state.threads.records.get(&handle), Some((true, _, _)))
                        });
                    }
                }
            }
        }),
        "pthread_once" => handler!(|uc, args| {
            let (control, function) = (args.u32(), args.u32());
            let word = mem().atomic_u32(control);
            loop {
                match word.load(Ordering::Acquire) {
                    0 => {
                        if word
                            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                            .is_err()
                        {
                            continue;
                        }
                        if let Err(error) = call_guest(uc, function, &[]) {
                            stop_with_fault(uc, error);
                        }
                        word.store(2, Ordering::Release);
                        wake_on(control as u64);
                        return Ret::U32(0);
                    }
                    1 => {
                        wait_until(control as u64, None, || word.load(Ordering::Acquire) == 1);
                    }
                    _ => return Ret::U32(0),
                }
            }
        }),
        // Keys are never reused, as before; values live with each thread.
        "pthread_key_create" => handler!(|uc, args| {
            let (out, destructor) = (args.u32(), args.u32());
            let key = NEXT_KEY.fetch_add(1, Ordering::AcqRel);
            if key as usize >= KEYS {
                return Ret::U32(EAGAIN);
            }
            KEY_SLOTS[key as usize].store(KEY_LIVE | destructor as u64, Ordering::Release);
            mem().write_u32(out, key);
            Ret::U32(0)
        }),
        "pthread_key_delete" => handler!(|uc, args| {
            let key = args.u32() as usize;
            if key >= KEYS || KEY_SLOTS[key].swap(0, Ordering::AcqRel) & KEY_LIVE == 0 {
                return Ret::U32(EINVAL);
            }
            Ret::U32(0)
        }),
        "pthread_getspecific" => handler!(|uc, args| {
            let key = args.u32() as usize;
            Ret::U32(
                uc.get_data()
                    .identity
                    .values
                    .get(key)
                    .map_or(0, |value| value.load(Ordering::Relaxed)),
            )
        }),
        "pthread_setspecific" => handler!(|uc, args| {
            let (key, value) = (args.u32() as usize, args.u32());
            if key >= KEYS || KEY_SLOTS[key].load(Ordering::Acquire) & KEY_LIVE == 0 {
                return Ret::U32(EINVAL);
            }
            uc.get_data().identity.values[key].store(value, Ordering::Relaxed);
            Ret::U32(0)
        }),
        _ => None,
    }
}

fn new_identity() -> Arc<Identity> {
    new_identity_with(0, None, None)
}

fn new_identity_with(
    initial_blocked: u64,
    custom_stack: Option<(u32, u32)>,
    requested_stack_size: Option<u32>,
) -> Arc<Identity> {
    let handle = match runtime::platform().thread_record {
        Some(make_record) => make_record(),
        None => NEXT_HANDLE.fetch_add(4, Ordering::Relaxed) + 4,
    };
    let made = Arc::new(Identity::with_options(
        handle,
        initial_blocked,
        custom_stack,
        requested_stack_size,
    ));
    IDENTITIES
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, Arc::clone(&made));
    made
}

/// Marks this thread finished: from now on signals to it fail.
fn retire_identity(identity: &Identity) {
    let _identities = IDENTITIES.lock().unwrap_or_else(|poison| poison.into_inner());
    identity.dead.store(true, Ordering::Release);
}

fn join_key(handle: u32) -> u64 {
    1 << 32 | handle as u64
}

fn tid_key(handle: u32) -> u64 {
    3 << 32 | handle as u64
}

/// Size of the guest stack of thread `id` (see runtime::engine).
fn stack_size(id: u32) -> u32 {
    if id == 1 {
        runtime::MAIN_STACK_SIZE
    } else {
        runtime::THREAD_STACK_SIZE
    }
}

/// Fills a guest pthread_attr_t.
fn write_attributes(attributes: u32, flags: u32, stack_base: u32, stack_size: u32) {
    let values = [flags, stack_base, stack_size, 4096, 0, 0];
    for (i, value) in values.iter().enumerate() {
        mem().write_u32(attributes + i as u32 * 4, *value);
    }
}

/// Body of a guest thread started with pthread_create.
fn run_thread(me: Arc<Identity>, start: u32, argument: u32, on_exit: Option<Box<dyn FnOnce() + Send>>) {
    let handle = me.handle;
    me.host_tid.store(unsafe { libc::gettid() }, Ordering::Release);
    wake_on(tid_key(handle));
    SELF.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&me)));
    let _lock = hold_gil();
    let uc = engine();
    let result = match call_guest(uc, start, &[argument]) {
        Ok(value) => value as u32,
        Err(_) if EXIT_VALUE.with(|slot| slot.get()).is_some() => {
            uc.get_data_mut().fault = None;
            EXIT_VALUE.with(|slot| slot.take()).unwrap_or(0)
        }
        Err(error) => {
            log::line(&format!("[bridge] guest thread {handle:#x} stopped: {error}"));
            0
        }
    };
    run_thread_atexit(uc, &me);
    run_key_destructors(uc, &me);
    me.exiting.store(true, Ordering::SeqCst);
    runtime::wait_for_borrow_end(&me);
    let clear_address = me.clear_child_tid.swap(0, Ordering::AcqRel);
    if clear_address != 0 && (clear_address & 3) == 0 && layout().mapped(clear_address, u64::from(clear_address) + 4) {
        mem().atomic_u32(clear_address).store(0, Ordering::Release);
        wake_on_count(clear_address as u64, 1);
    }
    retire_identity(&me);
    wake_on(tid_key(handle));
    {
        let mut shared = shared();
        let records = &mut shared.state.threads.records;
        let detached = records.get(&handle).map(|record| record.2).unwrap_or(false);
        if detached {
            records.remove(&handle);
        } else {
            records.insert(handle, (true, result, false));
        }
    }
    wake_on(join_key(handle));
    jni_host::detach_current_thread();
    drop_engine();
    if let Some(callback) = on_exit {
        callback();
    }
}

/// Calls the destructors of this thread's non-null thread-specific values
/// (again while a destructor sets new ones, up to 4 rounds, as POSIX allows).
fn run_key_destructors(uc: &mut Uc, me: &Identity) {
    for _ in 0..4 {
        let mut ran = false;
        let limit = (NEXT_KEY.load(Ordering::Acquire) as usize).min(KEYS);
        for (key, entry) in KEY_SLOTS.iter().enumerate().take(limit) {
            let slot = entry.load(Ordering::Acquire);
            let destructor = slot as u32;
            if slot & KEY_LIVE == 0 || destructor == 0 {
                continue;
            }
            let value = me.values[key].swap(0, Ordering::Relaxed);
            if value != 0 {
                let _ = call_guest(uc, destructor, &[value]);
                ran = true;
            }
        }
        if !ran {
            break;
        }
    }
}
