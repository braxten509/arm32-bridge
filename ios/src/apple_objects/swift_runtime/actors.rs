//! Swift default actors, each run on its own serial GCD queue.
//!
//! Used by `super::register` and `super::concurrency` (to schedule a job on an actor).
//!
//! Uses `super::{concurrency, heap_object, tasks}`, `crate::apple_system::mach`,
//! `crate::loader::symbols::{lookup, Registry}`, and `rustc_hash`.
//!
//! Main parts, in order: the actor layout and queue table, registration, the actor entry
//! points, and private queue helpers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use rustc_hash::FxHashMap as HashMap;

use crate::apple_system::mach;
use crate::loader::symbols::{lookup, Registry};

use super::concurrency::{job_run, ExecutorReference};
use super::heap_object::{dealloc_class_instance, release_single, retain_single};
use super::tasks::AsyncTaskObject;
use super::HeapObject;

/// Swift 5 `DefaultActor` inline object header (16-byte `HeapObject` + 12 words).
#[repr(C)]
pub struct DefaultActor {
    pub heap_object: HeapObject,
    pub private_storage: [usize; 12],
}

/// Each live default actor's serial queue (freed by `swift_defaultActor_destroy`).
static ACTOR_QUEUES: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
/// Fallback serial queues for custom executors, freed when the executor object deallocs.
static FALLBACK_QUEUES: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
/// Fast lock-free check so object deallocation pays no lock when no fallback queue exists.
static HAS_FALLBACK_QUEUES: AtomicBool = AtomicBool::new(false);

/// Registers default actor entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_defaultActor_initialize", default_actor_initialize as usize);
    registry.function("swift_defaultActor_destroy", default_actor_destroy as usize);
    registry.function("swift_defaultActor_deallocate", default_actor_deallocate as usize);
    registry.function("swift_defaultActor_enqueue", default_actor_enqueue as usize);
}

/// Schedules a job on `actor`'s serial queue.
pub(super) extern "C" fn default_actor_enqueue(job: *mut AsyncTaskObject, actor: *mut DefaultActor) {
    if job.is_null() {
        return;
    }
    let identity = actor as usize;
    let target_queue = *queues()
        .get_or_insert_with(HashMap::default)
        .entry(identity)
        .or_insert_with(create_serial_queue);
    dispatch_job_on_queue(
        target_queue,
        job,
        ExecutorReference {
            identity,
            implementation: 0,
        },
    );
}

/// Schedules `job` on a dedicated serial queue for a custom `executor`, keeping both executor words.
///
/// The queue is tied to `executor.identity`'s object lifetime via [`forget_executor_queue`].
pub(super) fn enqueue_on_serial_queue(job: *mut AsyncTaskObject, executor: ExecutorReference) {
    if job.is_null() {
        return;
    }
    let target_queue = {
        let mut table = fallback_queues();
        let map = table.get_or_insert_with(HashMap::default);
        let queue = *map.entry(executor.identity).or_insert_with(create_serial_queue);
        HAS_FALLBACK_QUEUES.store(true, Ordering::Release);
        queue
    };
    dispatch_job_on_queue(target_queue, job, executor);
}

/// Releases any fallback serial queue owned by the executor object at `identity` on deallocation.
pub(crate) fn forget_executor_queue(identity: usize) {
    if identity == 0 || !HAS_FALLBACK_QUEUES.load(Ordering::Acquire) {
        return;
    }
    let queue = {
        let mut table = fallback_queues();
        let removed = table.as_mut().and_then(|map| map.remove(&identity));
        if table.as_ref().is_none_or(HashMap::is_empty) {
            HAS_FALLBACK_QUEUES.store(false, Ordering::Release);
        }
        removed
    };
    if let Some(queue) = queue {
        release_dispatch_queue(queue);
    }
}

extern "C" fn default_actor_initialize(actor: *mut DefaultActor) {
    if actor.is_null() {
        return;
    }
    let queue = create_serial_queue();
    queues()
        .get_or_insert_with(HashMap::default)
        .insert(actor as usize, queue);
}

extern "C" fn default_actor_destroy(actor: *mut DefaultActor) {
    let queue = queues().as_mut().and_then(|table| table.remove(&(actor as usize)));
    if let Some(queue) = queue {
        release_dispatch_queue(queue);
    }
}

/// Frees a destroyed actor's storage, in place of `swift_deallocClassInstance`.
extern "C" fn default_actor_deallocate(actor: *mut DefaultActor) {
    default_actor_destroy(actor);
    dealloc_class_instance(actor as *mut HeapObject, 0, 0);
}

// ----- Private helpers -----

fn dispatch_job_on_queue(target_queue: usize, job: *mut AsyncTaskObject, executor: ExecutorReference) {
    retain_single(job as *mut HeapObject);
    let packed = Box::into_raw(Box::new((job as usize, executor.identity, executor.implementation))) as usize;
    let block = mach::function_block(packed, run_actor_job_callback as usize);
    mach::send_copied(target_queue, block);
}

fn release_dispatch_queue(queue: usize) {
    if let Some((address, _)) = lookup("dispatch_release") {
        let release: extern "C" fn(usize) = unsafe { std::mem::transmute(address) };
        release(queue);
    }
}

extern "C" fn run_actor_job_callback(packed_address: usize) {
    let (job_address, identity, implementation) =
        *unsafe { Box::from_raw(packed_address as *mut (usize, usize, usize)) };
    let job = job_address as *mut AsyncTaskObject;
    job_run(job, identity, implementation);
    release_single(job as *mut HeapObject);
}

fn create_serial_queue() -> usize {
    if let Some((create_address, _)) = lookup("dispatch_queue_create") {
        let create: extern "C" fn(*const libc::c_char, usize) -> usize = unsafe { std::mem::transmute(create_address) };
        let label = c"com.apple.swift.default-actor";
        return create(label.as_ptr(), 0);
    }
    mach::dispatch_get_global_queue(0, 0)
}

fn queues() -> MutexGuard<'static, Option<HashMap<usize, usize>>> {
    ACTOR_QUEUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fallback_queues() -> MutexGuard<'static, Option<HashMap<usize, usize>>> {
    FALLBACK_QUEUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
