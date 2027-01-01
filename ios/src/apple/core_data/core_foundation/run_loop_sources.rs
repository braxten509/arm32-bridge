//! CoreFoundation `CFRunLoopSource` (version 0 and Mach-port version 1) entry points.
//!
//! Used by `super::register`, `super::run_loop_control`, `super::ports`, `super::file_security`,
//! and `super::sockets` to create, signal, fire, and invalidate sources.
//!
//! Uses `super::{base_allocator, run_loop_control, run_loop_timers}`, `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: context structs, `SourceState` table, `register`, sibling helpers,
//! `CFRunLoopSource*` entry points (with a loop's add/remove and owed `schedule`/`cancel` calls),
//! and version 1 Mach-port delivery helpers.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use super::base_allocator::cf_allocator_deallocate;
use super::run_loop_control::{loop_extras, mode_key, remove_source_everywhere};
pub use super::run_loop_timers::CFRunLoopTimerContext;
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach;
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const MACH_HEADER_BYTES: usize = 24;
const MACH_HEADER_SIZE_OFFSET: usize = 4;
const MACH_HEADER_REMOTE_OFFSET: usize = 8;
const MACH_TRAILER_BYTES: usize = 8;

/// C ABI layout of `CFRunLoopSourceContext` (version 0).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFRunLoopSourceContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
    pub equal: Option<extern "C" fn(usize, usize) -> bool>,
    pub hash: Option<extern "C" fn(usize) -> usize>,
    pub schedule: Option<extern "C" fn(usize, Id, Id)>,
    pub cancel: Option<extern "C" fn(usize, Id, Id)>,
    pub perform: Option<extern "C" fn(usize)>,
}

/// C ABI layout of `CFRunLoopSourceContext1` (version 1, Mach-port backed).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CFRunLoopSourceContext1 {
    version: isize,
    info: usize,
    retain: Option<extern "C" fn(usize) -> usize>,
    release: Option<extern "C" fn(usize)>,
    copy_description: Option<extern "C" fn(usize) -> Id>,
    equal: Option<extern "C" fn(usize, usize) -> bool>,
    hash: Option<extern "C" fn(usize) -> usize>,
    get_port: Option<extern "C" fn(usize) -> u32>,
    perform: Option<extern "C" fn(*mut u8, isize, usize, usize) -> *mut u8>,
}

/// Stored context for either a version 0 or version 1 `CFRunLoopSource`.
#[derive(Clone, Copy)]
enum SourceContext {
    Version0(CFRunLoopSourceContext),
    Version1(CFRunLoopSourceContext1),
}

impl SourceContext {
    fn info(&self) -> usize {
        match self {
            SourceContext::Version0(context) => context.info,
            SourceContext::Version1(context) => context.info,
        }
    }

    fn release(&self) -> Option<extern "C" fn(usize)> {
        match self {
            SourceContext::Version0(context) => context.release,
            SourceContext::Version1(context) => context.release,
        }
    }

    fn schedule(&self) -> Option<extern "C" fn(usize, Id, Id)> {
        match self {
            SourceContext::Version0(context) => context.schedule,
            SourceContext::Version1(_) => None,
        }
    }

    fn cancel(&self) -> Option<extern "C" fn(usize, Id, Id)> {
        match self {
            SourceContext::Version0(context) => context.cancel,
            SourceContext::Version1(_) => None,
        }
    }

    fn perform_version0(&self) -> Option<extern "C" fn(usize)> {
        match self {
            SourceContext::Version0(context) => context.perform,
            SourceContext::Version1(_) => None,
        }
    }

    fn get_port(&self) -> Option<extern "C" fn(usize) -> u32> {
        match self {
            SourceContext::Version0(_) => None,
            SourceContext::Version1(context) => context.get_port,
        }
    }

    fn perform_version1(&self) -> Option<extern "C" fn(*mut u8, isize, usize, usize) -> *mut u8> {
        match self {
            SourceContext::Version0(_) => None,
            SourceContext::Version1(context) => context.perform,
        }
    }
}

/// Active Mach-port watcher installed for a version 1 source on one `(run_loop, mode)` pair.
struct PortWatch {
    run_loop_id: Id,
    mode: String,
    port: u32,
    token: u64,
    live: Arc<AtomicBool>,
}

/// Releases a retained `CFRunLoopSource` whether its queued work runs or is discarded.
struct HeldSource(Id);

impl Drop for HeldSource {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

pub(super) struct SourceState {
    order: isize,
    context: SourceContext,
    valid: bool,
    signaled: bool,
    scheduled_loops: Vec<(Id, String)>,
    /// Active Mach-port watchers for version 1 sources.
    port_watches: Vec<PortWatch>,
    /// Cleared on invalidation, so that a signal still queued on a loop counts for nothing.
    live: Arc<AtomicBool>,
    /// The `schedule` and `cancel` calls still to be made, oldest first.
    owed: VecDeque<Owed>,
    /// The thread making them now.
    telling: Option<ThreadId>,
}

/// One `schedule` or `cancel` call the app is owed. It holds the source until it is made.
struct Owed {
    callback: extern "C" fn(usize, Id, Id),
    run_loop_id: Id,
    mode: String,
}

impl SourceState {
    fn owe(&mut self, source: Id, callback: Option<extern "C" fn(usize, Id, Id)>, run_loop_id: Id, mode: String) {
        if let Some(callback) = callback {
            counted::retain(source);
            self.owed.push_back(Owed {
                callback,
                run_loop_id,
                mode,
            });
        }
    }
}

static SOURCE_CLASS: OnceLock<Class> = OnceLock::new();
static SOURCE_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Locked before the loops' table wherever both are needed.
fn sources() -> &'static Mutex<HashMap<Id, SourceState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SourceState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_sources() -> std::sync::MutexGuard<'static, HashMap<Id, SourceState>> {
    sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers `__CFRunLoopSource`, bridged `__CFRunLoopTimer`, and their C entry points.
pub(super) fn register(registry: &mut Registry) {
    let source_class = object::define_class("__CFRunLoopSource", "NSObject", OBJECT_INSTANCE_SIZE);
    let source_type_id = type_ids::bind_counted_class(source_class);
    SOURCE_CLASS.set(source_class).ok();
    SOURCE_TYPE_ID.set(source_type_id).ok();

    registry.function("CFRunLoopSourceCreate", cf_run_loop_source_create as usize);
    registry.function("CFRunLoopSourceGetContext", cf_run_loop_source_get_context as usize);
    registry.function("CFRunLoopSourceGetOrder", cf_run_loop_source_get_order as usize);
    registry.function("CFRunLoopSourceGetTypeID", cf_run_loop_source_get_type_id as usize);
    registry.function("CFRunLoopSourceInvalidate", cf_run_loop_source_invalidate as usize);
    registry.function("CFRunLoopSourceIsValid", cf_run_loop_source_is_valid as usize);
    registry.function("CFRunLoopSourceSignal", cf_run_loop_source_signal as usize);

    super::run_loop_timers::register(registry);
}

/// Helper creating a simple version-0 `CFRunLoopSource` for ports, file descriptors, and sockets.
pub(super) fn create_simple_source(order: isize, info: usize, perform: Option<extern "C" fn(usize)>) -> Id {
    let context = CFRunLoopSourceContext {
        version: 0,
        info,
        perform,
        ..CFRunLoopSourceContext::default()
    };
    cf_run_loop_source_create(0, order, &context)
}

/// Helper creating a Mach-port-backed version-1 `CFRunLoopSource` (such as for `CFMachPort`).
pub(super) fn create_version1_source(
    order: isize,
    info: usize,
    retain: Option<extern "C" fn(usize) -> usize>,
    release: Option<extern "C" fn(usize)>,
    get_port: Option<extern "C" fn(usize) -> u32>,
    perform: Option<extern "C" fn(*mut u8, isize, usize, usize) -> *mut u8>,
) -> Id {
    let context = CFRunLoopSourceContext1 {
        version: 1,
        info,
        retain,
        release,
        get_port,
        perform,
        ..CFRunLoopSourceContext1::default()
    };
    cf_run_loop_source_create(0, order, (&context as *const CFRunLoopSourceContext1).cast())
}

/// Whether any of these sources can still fire: one that was invalidated cannot.
pub(super) fn any_live_source(source_ids: &[Id]) -> bool {
    let table = lock_sources();
    source_ids
        .iter()
        .any(|id| !matches!(table.get(id), Some(state) if !state.valid))
}

fn clean_up_source(object_id: Id) {
    let removed = lock_sources().remove(&object_id);
    if let Some(state) = removed {
        if let Some(release) = state.context.release() {
            release(state.context.info());
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_run_loop_source_get_type_id() -> usize {
    *SOURCE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_run_loop_source_create(_allocator: usize, order: isize, context: *const CFRunLoopSourceContext) -> Id {
    let Some(&class) = SOURCE_CLASS.get() else {
        return 0;
    };
    let stored = if context.is_null() {
        SourceContext::Version0(CFRunLoopSourceContext::default())
    } else if unsafe { (*context).version } == 1 {
        let mut version_one = unsafe { *(context as *const CFRunLoopSourceContext1) };
        if let Some(retain) = version_one.retain {
            version_one.info = retain(version_one.info);
        }
        SourceContext::Version1(version_one)
    } else {
        let mut version_zero = unsafe { *context };
        if let Some(retain) = version_zero.retain {
            version_zero.info = retain(version_zero.info);
        }
        SourceContext::Version0(version_zero)
    };
    let object_id = runtime::alloc_instance(class);
    lock_sources().insert(
        object_id,
        SourceState {
            order,
            context: stored,
            valid: true,
            signaled: false,
            scheduled_loops: Vec::new(),
            port_watches: Vec::new(),
            live: Arc::new(AtomicBool::new(true)),
            owed: VecDeque::new(),
            telling: None,
        },
    );
    counted::track(object_id, clean_up_source);
    object_id
}

extern "C" fn cf_run_loop_source_get_context(source: Id, context: *mut CFRunLoopSourceContext) {
    if context.is_null() {
        return;
    }
    let requested_version = unsafe { (*context).version };
    if let Some(stored) = lock_sources().get(&source).map(|state| state.context) {
        match (requested_version, stored) {
            (0, SourceContext::Version0(version_zero)) => unsafe { *context = version_zero },
            (1, SourceContext::Version1(version_one)) => unsafe {
                *(context as *mut CFRunLoopSourceContext1) = version_one;
            },
            (1, SourceContext::Version0(version_zero)) => unsafe {
                std::ptr::copy_nonoverlapping(
                    (&version_zero as *const CFRunLoopSourceContext).cast::<u8>(),
                    context.cast::<u8>(),
                    std::mem::size_of::<CFRunLoopSourceContext1>(),
                );
            },
            (0, SourceContext::Version1(version_one)) => unsafe {
                std::ptr::write_bytes(context.cast::<u8>(), 0, std::mem::size_of::<CFRunLoopSourceContext>());
                *(context as *mut CFRunLoopSourceContext1) = version_one;
            },
            _ => {}
        }
    }
}

extern "C" fn cf_run_loop_source_get_order(source: Id) -> isize {
    lock_sources().get(&source).map_or(0, |state| state.order)
}

/// Makes the owed `schedule` and `cancel` calls, in order and with no lock held. A thread that finds
/// another one at it leaves its calls to that one; a callback that changes its own source makes the
/// new calls at once.
fn tell_owed(source: Id) {
    let here = std::thread::current().id();
    let lock_sources = || sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = {
        let mut table = lock_sources();
        let Some(state) = table.get_mut(&source) else {
            return;
        };
        if state.telling.is_some_and(|thread| thread != here) {
            return;
        }
        state.telling.replace(here)
    };
    counted::retain(source);
    loop {
        // Found empty and handed back under one lock, so that no call is left behind.
        let next = lock_sources().get_mut(&source).and_then(|state| {
            let next = state.owed.pop_front().map(|owed| (owed, state.context.info()));
            if next.is_none() {
                state.telling = before;
            }
            next
        });
        let Some((owed, info)) = next else {
            break;
        };
        (owed.callback)(info, owed.run_loop_id, string::hand_out(&owed.mode));
        counted::release(source);
    }
    counted::release(source);
}

/// `CFRunLoopAddSource`: an invalid source is not added.
pub(super) extern "C" fn cf_run_loop_add_source(run_loop_id: Id, source: Id, mode: Id) {
    if run_loop_id == 0 || source == 0 {
        return;
    }
    let key = mode_key(mode);
    let (signaled, port_query) = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.get_mut(&source);
        if state.as_ref().is_some_and(|state| !state.valid) {
            return;
        }
        {
            let mut loops = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let list = loops
                .entry(run_loop_id)
                .or_default()
                .sources
                .entry(key.clone())
                .or_default();
            if list.contains(&source) {
                return;
            }
            list.push(source);
        }
        counted::retain(source);
        state.map_or((false, None), |state| {
            state.scheduled_loops.push((run_loop_id, key.clone()));
            let schedule = state.context.schedule();
            state.owe(source, schedule, run_loop_id, key.clone());
            let query = state
                .context
                .get_port()
                .map(|get_port| (get_port, state.context.info()));
            (state.signaled, query)
        })
    };
    tell_owed(source);
    if signaled {
        cf_run_loop_source_signal(source);
    }
    if let Some((get_port, info)) = port_query {
        attach_port_watch(source, run_loop_id, &key, get_port(info));
    }
}

pub(super) extern "C" fn cf_run_loop_remove_source(run_loop_id: Id, source: Id, mode: Id) {
    if run_loop_id == 0 || source == 0 {
        return;
    }
    let key = mode_key(mode);
    let dropped_watches = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let removed = {
            let mut loops = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            loops
                .get_mut(&run_loop_id)
                .and_then(|entry| entry.sources.get_mut(&key))
                .is_some_and(|list| {
                    let before = list.len();
                    list.retain(|&item| item != source);
                    list.len() != before
                })
        };
        if !removed {
            return;
        }
        let mut watches = Vec::new();
        if let Some(state) = table.get_mut(&source) {
            state
                .scheduled_loops
                .retain(|(saved_loop, saved_mode)| !(*saved_loop == run_loop_id && *saved_mode == key));
            let mut index = 0;
            while index < state.port_watches.len() {
                if state.port_watches[index].run_loop_id == run_loop_id && state.port_watches[index].mode == key {
                    let watch = state.port_watches.swap_remove(index);
                    watch.live.store(false, Ordering::SeqCst);
                    watches.push((watch.port, watch.token));
                } else {
                    index += 1;
                }
            }
            let cancel = state.context.cancel();
            state.owe(source, cancel, run_loop_id, key);
        }
        watches
    };
    for (port, token) in dropped_watches {
        mach::unwatch_port(port, token);
    }
    tell_owed(source);
    // The mode's hold.
    counted::release(source);
}

extern "C" fn cf_run_loop_source_invalidate(source: Id) {
    if source == 0 {
        return;
    }
    counted::retain(source);
    let dropped_watches = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut watches = Vec::new();
        if let Some(state) = table.get_mut(&source).filter(|state| state.valid) {
            state.valid = false;
            state.signaled = false;
            state.scheduled_loops.clear();
            state.live.store(false, Ordering::SeqCst);
            for watch in state.port_watches.drain(..) {
                watch.live.store(false, Ordering::SeqCst);
                watches.push((watch.port, watch.token));
            }
            // Still locked, so that an add on another thread waits and then finds the source invalid.
            let cancel = state.context.cancel();
            for (run_loop_id, mode_name) in remove_source_everywhere(source) {
                state.owe(source, cancel, run_loop_id, mode_name);
                // The mode's hold; the one taken above keeps this from being the last.
                counted::release(source);
            }
        }
        watches
    };
    for (port, token) in dropped_watches {
        mach::unwatch_port(port, token);
    }
    tell_owed(source);
    counted::release(source);
}

extern "C" fn cf_run_loop_source_is_valid(source: Id) -> bool {
    lock_sources().get(&source).is_some_and(|state| state.valid)
}

pub(super) extern "C" fn cf_run_loop_source_signal(source: Id) {
    let target = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&source) else {
            return;
        };
        if !state.valid {
            return;
        }
        let Some(perform) = state.context.perform_version0() else {
            return;
        };
        state.signaled = true;
        state.scheduled_loops.first().map(|&(run_loop_id, _)| {
            let modes: Vec<String> = state
                .scheduled_loops
                .iter()
                .filter(|(saved_loop, _)| *saved_loop == run_loop_id)
                .map(|(_, saved_mode)| saved_mode.clone())
                .collect();
            (run_loop_id, modes, perform, state.context.info(), state.live.clone())
        })
    };
    if let Some((run_loop_id, modes, perform, info, live)) = target {
        let held = HeldSource(counted::retain(source));
        run_loop::post_to_object(
            run_loop_id,
            run_loop::Work::Signal {
                live,
                modes: Some(modes),
                version1: false,
                perform: Box::new(move || {
                    let _held = held;
                    let run_now = {
                        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        table.get_mut(&source).is_some_and(|state| {
                            let ready = state.valid && state.signaled;
                            state.signaled = false;
                            ready
                        })
                    };
                    if run_now {
                        perform(info);
                    }
                    run_now
                }),
            },
        );
    }
}

fn attach_port_watch(source: Id, run_loop_id: Id, mode: &str, port: u32) {
    if port == 0 {
        return;
    }
    let live = Arc::new(AtomicBool::new(true));
    let pending = Arc::new(AtomicBool::new(false));
    let mode_name = mode.to_string();
    let watcher_live = live.clone();
    let watcher_pending = pending.clone();
    let watcher: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        queue_port_delivery(source, run_loop_id, &mode_name, port, &watcher_live, &watcher_pending);
    });
    let token = mach::watch_port(port, watcher);
    if token == 0 {
        return;
    }
    let kept = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&source).is_some_and(|state| {
            let active = state.valid
                && state
                    .scheduled_loops
                    .iter()
                    .any(|(saved_loop, saved_mode)| *saved_loop == run_loop_id && saved_mode == mode);
            if active {
                state.port_watches.push(PortWatch {
                    run_loop_id,
                    mode: mode.to_string(),
                    port,
                    token,
                    live: live.clone(),
                });
            }
            active
        })
    };
    if !kept {
        live.store(false, Ordering::SeqCst);
        mach::unwatch_port(port, token);
    }
}

fn queue_port_delivery(
    source: Id,
    run_loop_id: Id,
    mode: &str,
    port: u32,
    live: &Arc<AtomicBool>,
    pending: &Arc<AtomicBool>,
) {
    if !live.load(Ordering::Acquire) || pending.swap(true, Ordering::AcqRel) {
        return;
    }
    let held = HeldSource(counted::retain(source));
    let run_live = live.clone();
    let run_pending = pending.clone();
    let mode_name = mode.to_string();
    run_loop::post_to_object(
        run_loop_id,
        run_loop::Work::Signal {
            live: live.clone(),
            modes: Some(vec![mode_name.clone()]),
            version1: true,
            perform: Box::new(move || {
                let _held = held;
                run_pending.store(false, Ordering::Release);
                if !run_live.load(Ordering::Acquire) {
                    return false;
                }
                let callback = {
                    let table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    table.get(&source).filter(|state| state.valid).and_then(|state| {
                        state
                            .context
                            .perform_version1()
                            .map(|perform| (perform, state.context.info()))
                    })
                };
                let Some((perform, info)) = callback else {
                    return false;
                };
                let Some(message) = mach::try_receive_port_message(port) else {
                    return false;
                };
                let words = (message.len() + MACH_TRAILER_BYTES).div_ceil(8);
                let mut buffer = vec![0u64; words];
                let start = buffer.as_mut_ptr().cast::<u8>();
                unsafe {
                    std::ptr::copy_nonoverlapping(message.as_ptr(), start, message.len());
                    (start.add(message.len()) as *mut [u32; 2]).write_unaligned([0, MACH_TRAILER_BYTES as u32]);
                }
                let reply = perform(start, message.len() as isize, 0, info);
                if !reply.is_null() {
                    let (size, remote_port) = unsafe {
                        (
                            (reply.add(MACH_HEADER_SIZE_OFFSET) as *const u32).read_unaligned() as usize,
                            (reply.add(MACH_HEADER_REMOTE_OFFSET) as *const u32).read_unaligned(),
                        )
                    };
                    if remote_port != 0 && size >= MACH_HEADER_BYTES {
                        let reply_bytes = unsafe { std::slice::from_raw_parts(reply, size) };
                        mach::send_port_message(reply_bytes);
                    }
                    cf_allocator_deallocate(0, reply);
                }
                if run_live.load(Ordering::Acquire) && mach::port_has_messages(port) {
                    queue_port_delivery(source, run_loop_id, &mode_name, port, &run_live, &run_pending);
                }
                true
            }),
        },
    );
}
