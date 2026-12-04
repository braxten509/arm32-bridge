//! POSIX thread identities, lifecycle, attributes, and thread-specific keys for 32-bit guests.
//!
//! Used by `super::handler_for`, `super::{egl, signals}`, `crate::engine::runtime`,
//! `crate::android::app`, and `ios/src/guest32/`. Uses `crate::engine::{log, runtime}`,
//! `super::{gles, jni_host}`, and its submodules (`pacing`, `sync`).
//!
//! Each guest thread runs on a real host thread with its own CPU engine. Synchronization
//! primitives and Linux syscalls live in `sync`; frame-limiter sleep and yield pacing live in
//! `pacing`.
//!
//! Main parts, in order: submodules and re-exports, `Threads` and `Identity` types, identity
//! lookup helpers, thread lifecycle and TLS `handler` dispatch, and thread runner helpers.

mod pacing;
mod sync;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::{gles, jni_host};
use crate::engine::log;
use crate::engine::runtime::{
    self, call_guest, drop_engine, engine, hold_gil, mem, shared, stop_with_fault, wait_until, wake_on, ArgSource,
    Handler, Ret, Uc,
};
use crate::handler;

pub use pacing::{frame_shown, TARGET_REFRESH_RATE};
pub use sync::{linux_syscall, lock_if_free};

pub(super) const EPERM: u32 = 1;
pub(super) const ESRCH: u32 = 3;
pub(super) const EINTR: u32 = 4;
pub(super) const EAGAIN: u32 = 11;
pub(super) const EBUSY: u32 = 16;
pub(super) const EINVAL: u32 = 22;
pub(super) const EDEADLK: u32 = 35;
pub(super) const ETIMEDOUT: u32 = 110;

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
}

/// One guest thread (a pthread_t): its signals and thread-specific data. Made
/// when the handle is handed out, so a signal can be sent before the thread runs.
pub struct Identity {
    pub handle: u32,
    /// Signals sent and not delivered yet / blocked (bit n-1 = signal n).
    pub pending: AtomicU64,
    pub blocked: AtomicU64,
    /// Handlers run so far (sigsuspend waits for this to change).
    pub delivered: AtomicU64,
    /// Set once the thread has finished; signals to it then fail with ESRCH.
    pub dead: AtomicBool,
    /// Set once the thread is finishing: no new helper may stand in for it.
    pub exiting: AtomicBool,
    /// pthread_getspecific / pthread_setspecific values by key.
    values: Box<[AtomicU32]>,
    /// The host thread running this guest thread's code, told when a signal comes.
    pub runner: Mutex<Option<Arc<runtime::Runner>>>,
    /// The signal helper standing in for this thread while it is stuck in a
    /// phone function (its number, 0 = none), and that helper's runner.
    pub borrower: AtomicU32,
    pub helper_runner: Mutex<Option<Arc<runtime::Runner>>>,
}

impl Identity {
    pub(crate) fn new(handle: u32) -> Identity {
        Identity {
            handle,
            pending: AtomicU64::new(0),
            blocked: AtomicU64::new(0),
            delivered: AtomicU64::new(0),
            dead: AtomicBool::new(false),
            exiting: AtomicBool::new(false),
            values: (0..KEYS).map(|_| AtomicU32::new(0)).collect(),
            runner: Mutex::new(None),
            borrower: AtomicU32::new(0),
            helper_runner: Mutex::new(None),
        }
    }
}

/// This thread's guest identity, handing one out on first use.
pub fn current_identity() -> Arc<Identity> {
    SELF.with(|me| Arc::clone(me.borrow_mut().get_or_insert_with(new_identity)))
}

/// A signal helper takes on (Some) or gives back (None) the identity of the
/// thread it stands in for.
pub fn adopt_identity(identity: Option<Arc<Identity>>) {
    SELF.with(|me| *me.borrow_mut() = identity);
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

/// Whether `handle` is a thread that exists (and hasn't finished).
pub fn is_live(handle: u32) -> bool {
    identity(handle).is_some()
}

/// The guest stack (top, size) of live thread `handle`, once it has run guest code.
pub fn guest_stack(handle: u32) -> Option<(u32, u32)> {
    let runner = identity(handle)?
        .runner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()?;
    (runner.stack_top != 0).then(|| (runner.stack_top, stack_size(runner.thread_id)))
}

pub fn handler(name: &str) -> Option<Handler> {
    sync::handler(name)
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
        // Guest threads get the bridge's fixed stack size whatever is asked.
        "pthread_attr_setstacksize" => handler!(|uc, args| {
            let (attributes, size) = (args.u32(), args.u32());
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
            if thread != current_handle() {
                write_attributes(attributes, 0, 0, runtime::THREAD_STACK_SIZE);
                return Ret::U32(0);
            }
            let data = uc.get_data();
            let size = stack_size(data.id);
            write_attributes(attributes, 0, data.stack_top - size, size);
            Ret::U32(0)
        }),
        "pthread_getschedparam" => handler!(|uc, args| {
            let (_thread, policy, parameters) = (args.u32(), args.u32(), args.u32());
            mem().write_u32(policy, 0);
            mem().write_u32(parameters, 0);
            Ret::U32(0)
        }),
        "pthread_setschedparam" => handler!(|uc, args| Ret::U32(0)),
        "pthread_setname_np" => handler!(|uc, args| Ret::U32(0)),
        // SCHED_OTHER (0) has only priority 0; SCHED_FIFO (1) and SCHED_RR (2) 1-99.
        "sched_get_priority_max" => handler!(|uc, args| Ret::U32(if matches!(args.u32(), 1 | 2) { 99 } else { 0 })),
        "sched_get_priority_min" => handler!(|uc, args| Ret::U32(if matches!(args.u32(), 1 | 2) { 1 } else { 0 })),
        "sched_getcpu" => handler!(|uc, args| Ret::U32(unsafe { libc::sched_getcpu() } as u32)),
        "sched_getaffinity" => handler!(|uc, args| {
            let (_pid, size, mask) = (args.u32(), args.u32(), args.u32());
            let result =
                unsafe { libc::sched_getaffinity(0, size as usize, gles::guest_pointer(mask) as *mut libc::cpu_set_t) };
            if result < 0 {
                return fail_with(uc, EINVAL);
            }
            Ret::U32(0)
        }),
        // The guest's threads are the bridge's; leave their CPUs alone.
        "sched_setaffinity" => handler!(|uc, args| Ret::U32(0)),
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
            let identity = new_identity();
            let handle = identity.handle;
            let detached = attributes != 0 && mem().read_u32(attributes) & 1 != 0;
            shared().state.threads.records.insert(handle, (false, 0, detached));
            mem().write_u32(out, handle);
            let spawned = std::thread::Builder::new()
                .name(format!("arm32-guest-{handle:x}"))
                .spawn({
                    let identity = Arc::clone(&identity);
                    move || run_thread(identity, start, argument)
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
    let handle = NEXT_HANDLE.fetch_add(4, Ordering::Relaxed) + 4;
    let made = Arc::new(Identity::new(handle));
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
fn run_thread(me: Arc<Identity>, start: u32, argument: u32) {
    let handle = me.handle;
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
    run_key_destructors(uc, &me);
    me.exiting.store(true, Ordering::SeqCst);
    runtime::wait_for_borrow_end(&me);
    retire_identity(&me);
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
