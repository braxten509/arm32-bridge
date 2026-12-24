//! Swift Concurrency tasks: creation, completion, destruction, and task-local memory.
//!
//! Used by `super::register`, `super::concurrency`, `super::continuations`, and
//! `super::cancellation`.
//!
//! Uses `super` ABI helpers, `super::{concurrency, continuations, errors, heap_object,
//! trampolines, cancellation}`, and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: flag constants, `AsyncContext` and `AsyncTaskObject`, registration,
//! task creation and completion, task memory, and destruction.
//!
//! A task holds one reference on itself from creation until it finishes, so dropping every
//! handle never frees a task that is still running or suspended.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::loader::report;
use crate::loader::symbols::{leak, Registry};

use super::cancellation::forget_task;
use super::concurrency::{clear_current_task, task_enqueue, task_get_current, ExecutorReference, GENERIC_EXECUTOR};
use super::continuations::wake_future_waiters;
use super::errors::error_release;
use super::heap_object::{alloc_object, dealloc_object, release_single, retain_single};
use super::trampolines::ios_swift_task_complete;
use super::{
    guest_allocate, guest_allocate_zeroed, guest_deallocate, resolve_relative_pointer, value_witness_table,
    HeapMetadata, HeapObject, Metadata, ValueWitnessTable, HEAP_OBJECT_HEADER_SIZE, METADATA_KIND_HEAP_LOCAL_VARIABLE,
    MINIMUM_ALIGNMENT_MASK, POINTER_SIZE, VWT_ALIGNMENT_MASK,
};

/// `TaskCreateFlags`: the low byte is the requested priority.
const CREATE_PRIORITY_MASK: usize = 0xFF;
const CREATE_ENQUEUE_JOB: usize = 1 << 12;
const CREATE_FUNCTION_CONSUMED: usize = 1 << 15;
const CREATE_SYNCHRONOUS_OPERATION: usize = 1 << 17;
/// `TaskOptionRecord`: kind in the low byte of the first word, then the parent record.
const OPTION_KIND_MASK: usize = 0xFF;
const OPTION_INITIAL_SERIAL_EXECUTOR: usize = 0;
const OPTION_PARENT_OFFSET: usize = 8;
const OPTION_PAYLOAD_OFFSET: usize = 16;
/// The smallest first context given to a task's entry function.
const MINIMUM_CONTEXT_SIZE: usize = 64;

/// Swift 5 `AsyncContext` header passed in `x22` under ARM64 `swiftasync` calling convention.
#[repr(C)]
pub struct AsyncContext {
    pub parent: *mut AsyncContext,
    pub resume_parent: usize,
}

/// The `Job` / `AsyncTask` heap object, laid out as Swift's up to `resume_context`.
///
/// Compiled Swift reads `resume_context` itself when it resumes a continuation.
#[repr(C)]
pub struct AsyncTaskObject {
    pub heap_object: HeapObject,
    scheduler_private: [usize; 2],
    pub flags: u32,
    pub identifier: u32,
    reserved: [usize; 2],
    /// What the next run calls, with `x22`, `x0`, and `x20` taken from the fields below.
    pub resume_function: usize,
    pub resume_context: usize,
    pub resume_argument: usize,
    pub resume_self: usize,
    initial_context: usize,
    closure_context: usize,
    pub future_result_type: *const Metadata,
    pub future_storage: *mut u8,
    pub future_error: usize,
    pub future_completed: AtomicBool,
    pub cancelled: AtomicBool,
    pub priority: AtomicUsize,
}

const _: () = assert!(std::mem::offset_of!(AsyncTaskObject, resume_context) == 64);

/// Two-register return pair of `swift_task_create` (`x0`, `x1`).
#[repr(C)]
struct TaskAndContext {
    task: *mut AsyncTaskObject,
    initial_context: *mut AsyncContext,
}

/// Full heap metadata for `AsyncTaskObject` allocations.
#[repr(C)]
struct TaskHeapMetadata {
    destroy: extern "C" fn(*mut HeapObject),
    value_witness: *const ValueWitnessTable,
    kind: usize,
}

static TASK_METADATA: OnceLock<usize> = OnceLock::new();
static TASK_ID_COUNTER: AtomicU32 = AtomicU32::new(1);

/// Registers task creation, priority, and task memory entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_task_create", task_create as usize);
    registry.function("swift_task_alloc", task_alloc as usize);
    registry.function("swift_task_dealloc", task_dealloc as usize);
    registry.function("swift_task_escalate", task_escalate as usize);
}

/// `closure_entry` is an async function pointer record: a relative function, then its context size.
extern "C" fn task_create(
    flags: usize,
    options: *const u8,
    future_result_type: *const Metadata,
    closure_entry: usize,
    closure_context: usize,
) -> TaskAndContext {
    if flags & CREATE_SYNCHRONOUS_OPERATION != 0 || closure_entry == 0 {
        crate::log!("STOP: unsupported kind of Swift task (flags {flags:#x})");
        report::finish(1);
    }
    let function = unsafe { resolve_relative_pointer(closure_entry) };
    let context_size = unsafe { *((closure_entry + 4) as *const u32) } as usize;
    let task_size = std::mem::size_of::<AsyncTaskObject>();
    let task = alloc_object(task_heap_metadata(), task_size, MINIMUM_ALIGNMENT_MASK) as *mut AsyncTaskObject;
    let context = guest_allocate_zeroed(context_size.max(MINIMUM_CONTEXT_SIZE), MINIMUM_ALIGNMENT_MASK);
    if task.is_null() || context.is_null() {
        crate::log!("STOP: out of memory creating a Swift task");
        report::finish(1);
    }
    let context = context as *mut AsyncContext;
    unsafe { (*context).resume_parent = ios_swift_task_complete as *const () as usize };
    let future_storage = allocate_result(future_result_type);
    let owned_closure = if flags & CREATE_FUNCTION_CONSUMED == 0 {
        closure_context
    } else {
        0
    };
    // Everything after the header is written before the task is visible to any other code.
    unsafe {
        std::ptr::write(&mut (*task).scheduler_private, [0; 2]);
        std::ptr::write(&mut (*task).reserved, [0; 2]);
        std::ptr::write(&mut (*task).flags, flags as u32);
        std::ptr::write(&mut (*task).identifier, TASK_ID_COUNTER.fetch_add(1, Ordering::Relaxed));
        std::ptr::write(&mut (*task).resume_function, function);
        std::ptr::write(&mut (*task).resume_context, context as usize);
        std::ptr::write(&mut (*task).resume_argument, future_storage as usize);
        std::ptr::write(&mut (*task).resume_self, closure_context);
        std::ptr::write(&mut (*task).initial_context, context as usize);
        std::ptr::write(&mut (*task).closure_context, owned_closure);
        std::ptr::write(&mut (*task).future_result_type, future_result_type);
        std::ptr::write(&mut (*task).future_storage, future_storage);
        std::ptr::write(&mut (*task).future_error, 0);
        std::ptr::write(&mut (*task).future_completed, AtomicBool::new(false));
        std::ptr::write(&mut (*task).cancelled, AtomicBool::new(false));
        std::ptr::write(&mut (*task).priority, AtomicUsize::new(flags & CREATE_PRIORITY_MASK));
    }
    // The running task's reference on itself.
    retain_single(task as *mut HeapObject);
    if flags & CREATE_ENQUEUE_JOB != 0 {
        task_enqueue(task, initial_executor(options));
    }
    TaskAndContext {
        task,
        initial_context: context,
    }
}

/// The last continuation of every task, reached through `ios_swift_task_complete`.
#[no_mangle]
extern "C" fn ios_swift_task_completed(error: usize) {
    let task = task_get_current();
    if task.is_null() {
        return;
    }
    clear_current_task();
    let closure_context = unsafe {
        (*task).future_error = error;
        std::mem::take(&mut (*task).closure_context)
    };
    release_single(closure_context as *mut HeapObject);
    wake_future_waiters(task);
    release_single(task as *mut HeapObject);
}

/// Task memory follows the task from thread to thread, so it is not kept per thread.
extern "C" fn task_alloc(size: usize) -> *mut u8 {
    let block = guest_allocate(size, MINIMUM_ALIGNMENT_MASK);
    if block.is_null() {
        crate::log!("STOP: out of memory in swift_task_alloc({size})");
        report::finish(1);
    }
    block
}

extern "C" fn task_dealloc(pointer: *mut u8) {
    guest_deallocate(pointer);
}

extern "C" fn task_escalate(task: *mut AsyncTaskObject, new_priority: usize) -> usize {
    if task.is_null() {
        return new_priority;
    }
    let previous = unsafe { (*task).priority.fetch_max(new_priority, Ordering::AcqRel) };
    previous.max(new_priority)
}

// ----- Private helpers -----

fn initial_executor(options: *const u8) -> ExecutorReference {
    let mut record = options as usize;
    while record != 0 {
        let kind = unsafe { *(record as *const usize) } & OPTION_KIND_MASK;
        if kind == OPTION_INITIAL_SERIAL_EXECUTOR {
            return unsafe { *((record + OPTION_PAYLOAD_OFFSET) as *const ExecutorReference) };
        }
        record = unsafe { *((record + OPTION_PARENT_OFFSET) as *const usize) };
    }
    GENERIC_EXECUTOR
}

fn allocate_result(result_type: *const Metadata) -> *mut u8 {
    if result_type.is_null() {
        return std::ptr::null_mut();
    }
    let witness = unsafe { value_witness_table(result_type) };
    let (size, align_mask) = if witness.is_null() {
        (POINTER_SIZE, MINIMUM_ALIGNMENT_MASK)
    } else {
        unsafe { ((*witness).size, ((*witness).flags & VWT_ALIGNMENT_MASK) as usize) }
    };
    guest_allocate_zeroed(size.max(POINTER_SIZE), align_mask.max(MINIMUM_ALIGNMENT_MASK))
}

fn task_heap_metadata() -> *const HeapMetadata {
    let address = *TASK_METADATA.get_or_init(|| {
        let full = leak(TaskHeapMetadata {
            destroy: destroy_task_object,
            value_witness: std::ptr::null(),
            kind: METADATA_KIND_HEAP_LOCAL_VARIABLE,
        });
        full + HEAP_OBJECT_HEADER_SIZE
    });
    address as *const HeapMetadata
}

extern "C" fn destroy_task_object(object: *mut HeapObject) {
    if object.is_null() {
        return;
    }
    let task = object as *mut AsyncTaskObject;
    forget_task(task as usize);
    unsafe {
        let completed = (*task).future_completed.load(Ordering::Acquire);
        let failed = (*task).future_error;
        if !(*task).future_storage.is_null() {
            // Only a task that finished without throwing left a value there.
            let witness = value_witness_table((*task).future_result_type);
            if completed && failed == 0 && !witness.is_null() {
                ((*witness).destroy)((*task).future_storage, (*task).future_result_type);
            }
            guest_deallocate((*task).future_storage);
        }
        error_release(failed);
        guest_deallocate((*task).initial_context as *mut u8);
    }
    dealloc_object(object, std::mem::size_of::<AsyncTaskObject>(), MINIMUM_ALIGNMENT_MASK);
}
