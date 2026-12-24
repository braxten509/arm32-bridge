//! Swift default actors, each run on its own serial GCD queue.
//!
//! Used by `super::register` and `super::concurrency` (to schedule a job on an actor).
//!
//! Uses `super::{concurrency, heap_object, tasks}`, `crate::apple_system::mach`,
//! `crate::loader::symbols::{lookup, Registry}`, and `rustc_hash`.
//!
//! Main parts, in order: the actor layout and queue table, registration, the actor entry
//! points, and private queue helpers.

use std::sync::{Mutex, MutexGuard};

use rustc_hash::FxHashMap as HashMap;

use crate::apple_system::mach;
use crate::loader::symbols::{lookup, Registry};

use super::concurrency::job_run;
use super::heap_object::{dealloc_class_instance, release_single, retain_single};
use super::tasks::AsyncTaskObject;
use super::HeapObject;

/// Swift 5 `DefaultActor` inline object header (16-byte `HeapObject` + 12 words).
#[repr(C)]
pub struct DefaultActor {
    pub heap_object: HeapObject,
    pub private_storage: [usize; 12],
}

/// Each live actor's serial queue.
static ACTOR_QUEUES: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

/// Registers default actor entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_defaultActor_initialize", default_actor_initialize as usize);
    registry.function("swift_defaultActor_destroy", default_actor_destroy as usize);
    registry.function("swift_defaultActor_deallocate", default_actor_deallocate as usize);
    registry.function("swift_defaultActor_enqueue", default_actor_enqueue as usize);
}

/// Schedules a job on `actor`'s queue.
pub(super) extern "C" fn default_actor_enqueue(job: *mut AsyncTaskObject, actor: *mut DefaultActor) {
    if job.is_null() {
        return;
    }
    let queue = queues()
        .as_ref()
        .and_then(|table| table.get(&(actor as usize)).copied());
    let target_queue = queue.unwrap_or_else(|| mach::dispatch_get_global_queue(0, 0));
    retain_single(job as *mut HeapObject);
    let packed = Box::into_raw(Box::new((job as usize, actor as usize))) as usize;
    let block = mach::function_block(packed, run_actor_job_callback as usize);
    mach::send_copied(target_queue, block);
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
    let release = lookup("dispatch_release");
    if let (Some(queue), Some((address, _))) = (queue, release) {
        let release: extern "C" fn(usize) = unsafe { std::mem::transmute(address) };
        release(queue);
    }
}

/// Frees a destroyed actor's storage, in place of `swift_deallocClassInstance`.
extern "C" fn default_actor_deallocate(actor: *mut DefaultActor) {
    default_actor_destroy(actor);
    dealloc_class_instance(actor as *mut HeapObject, 0, 0);
}

// ----- Private helpers -----

extern "C" fn run_actor_job_callback(packed_address: usize) {
    let (job_address, actor_address) = *unsafe { Box::from_raw(packed_address as *mut (usize, usize)) };
    let job = job_address as *mut AsyncTaskObject;
    job_run(job, actor_address, 0);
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
