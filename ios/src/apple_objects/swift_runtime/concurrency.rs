//! Swift Concurrency executors, job scheduling, and the job runner.
//!
//! Used by `super::register`, `super::tasks`, `super::continuations`, and `super::actors` to run
//! `libswift_Concurrency` jobs on Game Bridge's GCD queues and hop between executors.
//!
//! Uses `super::{actors, exclusivity, heap_object, tasks, trampolines}`,
//! `crate::apple_system::mach`, `crate::apple::core_data::run_loop`, and
//! `crate::loader::symbols::{lookup, Registry}`.
//!
//! Main parts, in order: executor constants and types, per-thread current task and executor,
//! registration, scheduling and running entry points, and private dispatch callbacks.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::apple::core_data::run_loop;
use crate::apple_system::mach;
use crate::loader::images;
use crate::loader::symbols::{lookup, Registry};
use crate::loader::Loaded;

use super::actors::{default_actor_enqueue, enqueue_on_serial_queue, DefaultActor};
use super::exclusivity::swap_active_accesses;
use super::heap_object::{release_single, retain_single};
use super::metadata::get_object_type;
use super::tasks::{
    pop_task_executor_preference, preferred_task_executor, push_task_executor_preference, AsyncTaskObject,
};
use super::trampolines::{ios_swift_call_executor_enqueue, ios_swift_invoke_async, ios_swift_task_switch};
use super::{is_plausible_pointer, resolve_relative_pointer, HeapObject, POINTER_SIZE};

/// Sentinel identity and implementation words identifying the main actor executor.
const MAIN_EXECUTOR_IDENTITY: usize = 1;
const MAIN_EXECUTOR_IMPLEMENTATION: usize = 1;
/// `dispatch_get_global_queue` default priority constant.
const DISPATCH_PRIORITY_DEFAULT: i64 = 0;
/// Low tag bits on an `ExecutorRef` witness-table pointer (`ComplexEquality`, `Immediate`).
const EXECUTOR_FLAG_MASK: usize = 0x7;
/// `ContextDescriptorFlags` kind mask and `ContextDescriptorKind::Protocol` value.
const CONTEXT_DESCRIPTOR_KIND_MASK: u32 = 0x1F;
const CONTEXT_DESCRIPTOR_KIND_PROTOCOL: u32 = 3;
/// Fixed header size of Swift's `TargetProtocolDescriptor` (6 x 32-bit fields).
const PROTOCOL_DESCRIPTOR_HEADER_SIZE: usize = 24;
/// Offset of the relative protocol name inside a Swift `TargetProtocolDescriptor`.
const PROTOCOL_NAME_OFFSET: usize = 8;
/// Offset of `NumRequirementsInSignature` inside `TargetProtocolDescriptor`.
const PROTOCOL_SIGNATURE_COUNT_OFFSET: usize = 12;
/// Offset of `NumRequirements` inside `TargetProtocolDescriptor`.
const PROTOCOL_REQUIREMENT_COUNT_OFFSET: usize = 16;
/// Byte size of one `TargetGenericRequirementDescriptor` (3 x 32-bit fields).
const GENERIC_REQUIREMENT_SIZE: usize = 12;
/// Byte size of one `TargetProtocolRequirement` (flags + default implementation).
const PROTOCOL_REQUIREMENT_SIZE: usize = 8;
/// `ProtocolRequirementFlags::Kind` mask and `BaseProtocol` / `Method` values.
const REQUIREMENT_KIND_MASK: u32 = 0x0F;
const REQUIREMENT_KIND_BASE_PROTOCOL: u32 = 0;
const REQUIREMENT_KIND_METHOD: u32 = 1;
/// Upper bound on requirement counts read from a protocol descriptor.
const MAX_PROTOCOL_REQUIREMENTS: usize = 64;
/// Upper bound on bytes scanned for a protocol's C-string name inside an image.
const MAX_PROTOCOL_NAME_BYTES: usize = 128;
/// Inheritance hops allowed from `SerialExecutor`/`TaskExecutor` to `Executor`.
const MAX_EXECUTOR_WITNESS_HOPS: usize = 2;
/// Low bit on a Swift indirectable relative pointer indicating an indirect pointer load.
const RELATIVE_INDIRECT_BIT: i32 = 1;
/// Mach-O segment protection bit `VM_PROT_EXECUTE`.
const VM_PROT_EXECUTE: u32 = 0x4;
/// Mach-O section flags indicating executable instructions (`PURE_INSTRUCTIONS | SOME_INSTRUCTIONS`).
const SECTION_INSTRUCTION_FLAGS: u32 = 0x8000_0400;
/// Alignment mask for 32-bit descriptors and AArch64 instructions.
const WORD32_ALIGN_MASK: usize = 3;

/// Swift 5 `ExecutorRef` passed and returned in two registers `(identity: x0, implementation: x1)`.
///
/// Zero identity is the generic (global) executor; a zero implementation is a default actor.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ExecutorReference {
    pub identity: usize,
    pub implementation: usize,
}

pub(super) const GENERIC_EXECUTOR: ExecutorReference = ExecutorReference {
    identity: 0,
    implementation: 0,
};
const MAIN_EXECUTOR: ExecutorReference = ExecutorReference {
    identity: MAIN_EXECUTOR_IDENTITY,
    implementation: MAIN_EXECUTOR_IMPLEMENTATION,
};

static CUSTOM_EXECUTOR_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static CURRENT_TASK: Cell<*mut AsyncTaskObject> = const { Cell::new(std::ptr::null_mut()) };
    static CURRENT_EXECUTOR: Cell<ExecutorReference> = const { Cell::new(GENERIC_EXECUTOR) };
}

/// Registers executor, scheduling, and job entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_task_getCurrent", task_get_current as usize);
    registry.function("swift_task_switch", ios_swift_task_switch as usize);
    registry.function("swift_task_enqueue", task_enqueue_on as usize);
    registry.function("swift_task_enqueueGlobal", task_enqueue_global as usize);
    registry.function(
        "swift_task_enqueueGlobalWithDelay",
        task_enqueue_global_with_delay as usize,
    );
    registry.function("swift_task_enqueueMainExecutor", task_enqueue_main_executor as usize);
    registry.function("swift_task_getMainExecutor", task_get_main_executor as usize);
    registry.function("swift_task_getCurrentExecutor", task_get_current_executor as usize);
    registry.function(
        "swift_task_getPreferredTaskExecutor",
        task_get_preferred_task_executor as usize,
    );
    registry.function(
        "swift_task_pushTaskExecutorPreference",
        task_push_task_executor_preference as usize,
    );
    registry.function(
        "swift_task_popTaskExecutorPreference",
        task_pop_task_executor_preference as usize,
    );
    registry.function("swift_job_run", job_run as usize);
}

/// Returns the `AsyncTask` currently running on this thread, or null.
pub(super) extern "C" fn task_get_current() -> *mut AsyncTaskObject {
    CURRENT_TASK.get()
}

/// Forgets the running task, once it has finished.
pub(super) fn clear_current_task() {
    CURRENT_TASK.set(std::ptr::null_mut());
}

/// Returns the `ExecutorReference` currently executing on this thread.
pub(super) extern "C" fn task_get_current_executor() -> ExecutorReference {
    let current = CURRENT_EXECUTOR.get();
    if current == GENERIC_EXECUTOR && run_loop::is_main_thread() {
        MAIN_EXECUTOR
    } else {
        current
    }
}

/// Schedules a Swift `Job` on `executor`, honoring any task executor preference for generic work.
pub(super) fn task_enqueue(job: *mut AsyncTaskObject, executor: ExecutorReference) {
    if job.is_null() {
        return;
    }
    if executor == GENERIC_EXECUTOR {
        let preferred = preferred_task_executor(job);
        if preferred.identity != 0 {
            enqueue_specific_executor(job, preferred);
        } else {
            enqueue_on_global_queue(job);
        }
    } else {
        enqueue_specific_executor(job, executor);
    }
}

fn enqueue_specific_executor(job: *mut AsyncTaskObject, executor: ExecutorReference) {
    if executor == MAIN_EXECUTOR {
        task_enqueue_main_executor(job);
    } else if executor.identity == 0 {
        enqueue_on_global_queue(job);
    } else if executor.implementation == 0 {
        default_actor_enqueue(job, executor.identity as *mut DefaultActor);
    } else {
        enqueue_custom_executor(job, executor);
    }
}

/// Executes a Swift `Job` on the current thread with the current task and executor bound.
pub(super) extern "C" fn job_run(job: *mut AsyncTaskObject, identity: usize, implementation: usize) {
    if job.is_null() {
        return;
    }
    let previous_task = CURRENT_TASK.replace(job);
    let previous_executor = CURRENT_EXECUTOR.replace(ExecutorReference {
        identity,
        implementation,
    });
    let previous_accesses = swap_active_accesses(0);
    // Read before running: once it suspends, another thread may set these again.
    let (function, argument, context, self_value) = unsafe {
        let task = &mut *job;
        (
            task.resume_function,
            std::mem::take(&mut task.resume_argument),
            task.resume_context,
            std::mem::take(&mut task.resume_self),
        )
    };
    if function != 0 {
        unsafe { ios_swift_invoke_async(function, argument, context, self_value) };
    }
    swap_active_accesses(previous_accesses);
    CURRENT_TASK.set(previous_task);
    CURRENT_EXECUTOR.set(previous_executor);
}

// ----- Private C-ABI entry points and helpers -----

/// The body of `swift_task_switch`: returns the function to continue with now, or 0 once the
/// task has been handed to another executor.
#[no_mangle]
extern "C" fn ios_swift_task_switch_impl(
    resume_function: usize,
    identity: usize,
    implementation: usize,
    context: usize,
) -> usize {
    let target = ExecutorReference {
        identity,
        implementation,
    };
    let task = task_get_current();
    if task.is_null() {
        return resume_function;
    }
    let effective = if target == GENERIC_EXECUTOR {
        let preferred = preferred_task_executor(task);
        if preferred.identity != 0 {
            preferred
        } else {
            GENERIC_EXECUTOR
        }
    } else {
        target
    };
    if effective == task_get_current_executor() {
        return resume_function;
    }
    unsafe {
        (*task).resume_function = resume_function;
        (*task).resume_context = context;
    }
    task_enqueue(task, effective);
    0
}

extern "C" fn task_enqueue_on(job: *mut AsyncTaskObject, identity: usize, implementation: usize) {
    task_enqueue(
        job,
        ExecutorReference {
            identity,
            implementation,
        },
    );
}

extern "C" fn task_enqueue_global(job: *mut AsyncTaskObject) {
    if job.is_null() {
        return;
    }
    let preferred = preferred_task_executor(job);
    if preferred.identity != 0 {
        enqueue_specific_executor(job, preferred);
    } else {
        enqueue_on_global_queue(job);
    }
}

fn enqueue_on_global_queue(job: *mut AsyncTaskObject) {
    retain_single(job as *mut HeapObject);
    let queue = mach::dispatch_get_global_queue(DISPATCH_PRIORITY_DEFAULT, 0);
    let block = mach::function_block(job as usize, run_global_job_callback as usize);
    mach::send_copied(queue, block);
}

extern "C" fn task_enqueue_global_with_delay(delay_nanoseconds: u64, job: *mut AsyncTaskObject) {
    if job.is_null() {
        return;
    }
    let timers = (lookup("dispatch_time"), lookup("dispatch_after_f"));
    let (Some((time_address, _)), Some((after_address, _))) = timers else {
        return task_enqueue_global(job);
    };
    retain_single(job as *mut HeapObject);
    let queue = mach::dispatch_get_global_queue(DISPATCH_PRIORITY_DEFAULT, 0);
    let compute_time: extern "C" fn(u64, i64) -> u64 = unsafe { std::mem::transmute(time_address) };
    let schedule_after: extern "C" fn(u64, usize, usize, usize) = unsafe { std::mem::transmute(after_address) };
    let when = compute_time(0, i64::try_from(delay_nanoseconds).unwrap_or(i64::MAX));
    schedule_after(when, queue, job as usize, run_delayed_global_job_callback as usize);
}

extern "C" fn task_enqueue_main_executor(job: *mut AsyncTaskObject) {
    if job.is_null() {
        return;
    }
    retain_single(job as *mut HeapObject);
    let queue = main_dispatch_queue();
    let block = mach::function_block(job as usize, run_main_job_callback as usize);
    mach::send_copied(queue, block);
}

extern "C" fn task_get_main_executor() -> ExecutorReference {
    MAIN_EXECUTOR
}

extern "C" fn task_get_preferred_task_executor() -> ExecutorReference {
    preferred_task_executor(task_get_current())
}

extern "C" fn task_push_task_executor_preference(identity: usize, implementation: usize) -> *mut u8 {
    push_task_executor_preference(
        task_get_current(),
        ExecutorReference {
            identity,
            implementation,
        },
    )
}

extern "C" fn task_pop_task_executor_preference(record: *mut u8) {
    pop_task_executor_preference(record);
}

extern "C" fn run_global_job_callback(job_address: usize) {
    let job = job_address as *mut AsyncTaskObject;
    job_run(job, 0, 0);
    release_single(job as *mut HeapObject);
}

extern "C" fn run_delayed_global_job_callback(job_address: usize) {
    let job = job_address as *mut AsyncTaskObject;
    let preferred = preferred_task_executor(job);
    if preferred.identity != 0 {
        enqueue_specific_executor(job, preferred);
    } else {
        job_run(job, 0, 0);
    }
    release_single(job as *mut HeapObject);
}

extern "C" fn run_main_job_callback(job_address: usize) {
    let job = job_address as *mut AsyncTaskObject;
    job_run(job, MAIN_EXECUTOR_IDENTITY, MAIN_EXECUTOR_IMPLEMENTATION);
    release_single(job as *mut HeapObject);
}

fn enqueue_custom_executor(job: *mut AsyncTaskObject, executor: ExecutorReference) {
    if is_plausible_pointer(executor.identity) {
        if let Some((enqueue_function, executor_witness_table)) = resolve_executor_enqueue(executor.implementation) {
            let self_metadata = get_object_type(executor.identity) as usize;
            if is_plausible_pointer(self_metadata) {
                unsafe {
                    ios_swift_call_executor_enqueue(
                        enqueue_function,
                        job as usize,
                        self_metadata,
                        executor_witness_table,
                        executor.identity,
                    );
                }
                return;
            }
        }
    }
    if !CUSTOM_EXECUTOR_FALLBACK_LOGGED.swap(true, Ordering::Relaxed) {
        crate::log!("Swift custom executor witness table could not be resolved; using a per-executor serial queue");
    }
    enqueue_on_serial_queue(job, executor);
}

/// Resolves `(enqueue_function, executor_witness_table)` from `ExecutorRef.implementation`.
///
/// Reads each conformance's `TargetProtocolDescriptor` requirement list to follow `SerialExecutor`
/// or `TaskExecutor` through its `BaseProtocol` slot to `Executor`, then reads `Executor`'s first
/// `Method` requirement (`enqueue(_:)`) and verifies it lies in an executable image mapping.
fn resolve_executor_enqueue(implementation: usize) -> Option<(usize, usize)> {
    let mut witness_table = implementation & !EXECUTOR_FLAG_MASK;
    for _ in 0..MAX_EXECUTOR_WITNESS_HOPS {
        if !is_plausible_pointer(witness_table) {
            return None;
        }
        let conformance = unsafe { *(witness_table as *const usize) };
        let (name, requirement_flags) = read_protocol_descriptor(conformance)?;
        match name.as_str() {
            "Executor" => {
                let slot = requirement_flags
                    .iter()
                    .position(|&flags| flags & REQUIREMENT_KIND_MASK == REQUIREMENT_KIND_METHOD)?;
                let entry = unsafe { *((witness_table + (1 + slot) * POINTER_SIZE) as *const usize) };
                return is_executable_address(entry).then_some((entry, witness_table));
            }
            "SerialExecutor" | "TaskExecutor" => {
                let slot = requirement_flags
                    .iter()
                    .position(|&flags| flags & REQUIREMENT_KIND_MASK == REQUIREMENT_KIND_BASE_PROTOCOL)?;
                let base_witness_table = unsafe { *((witness_table + (1 + slot) * POINTER_SIZE) as *const usize) };
                witness_table = base_witness_table;
            }
            _ => return None,
        }
    }
    None
}

/// Reads the protocol name and requirement flags list from a conformance descriptor in a loaded image.
fn read_protocol_descriptor(conformance: usize) -> Option<(String, Vec<u32>)> {
    if conformance & WORD32_ALIGN_MASK != 0 {
        return None;
    }
    let protocol_descriptor = resolve_image_indirectable(conformance)?;
    if protocol_descriptor & WORD32_ALIGN_MASK != 0 {
        return None;
    }
    let file = images::image_containing(protocol_descriptor)?;
    if !in_image_range(file, protocol_descriptor, PROTOCOL_DESCRIPTOR_HEADER_SIZE) {
        return None;
    }
    let descriptor_flags = unsafe { *(protocol_descriptor as *const u32) };
    if descriptor_flags & CONTEXT_DESCRIPTOR_KIND_MASK != CONTEXT_DESCRIPTOR_KIND_PROTOCOL {
        return None;
    }
    let name_address = unsafe { resolve_relative_pointer(protocol_descriptor + PROTOCOL_NAME_OFFSET) };
    let name = read_image_cstring(name_address)?;
    let signature_count = unsafe { *((protocol_descriptor + PROTOCOL_SIGNATURE_COUNT_OFFSET) as *const u32) } as usize;
    let requirement_count =
        unsafe { *((protocol_descriptor + PROTOCOL_REQUIREMENT_COUNT_OFFSET) as *const u32) } as usize;
    if signature_count > MAX_PROTOCOL_REQUIREMENTS || requirement_count > MAX_PROTOCOL_REQUIREMENTS {
        return None;
    }
    let requirements_start = protocol_descriptor
        .checked_add(PROTOCOL_DESCRIPTOR_HEADER_SIZE)?
        .checked_add(signature_count.checked_mul(GENERIC_REQUIREMENT_SIZE)?)?;
    let requirements_bytes = requirement_count.checked_mul(PROTOCOL_REQUIREMENT_SIZE)?;
    if !in_image_range(file, requirements_start, requirements_bytes) {
        return None;
    }
    let mut flags = Vec::with_capacity(requirement_count);
    for index in 0..requirement_count {
        let entry = requirements_start + index * PROTOCOL_REQUIREMENT_SIZE;
        flags.push(unsafe { *(entry as *const u32) });
    }
    Some((name, flags))
}

fn resolve_image_indirectable(address: usize) -> Option<usize> {
    let file = images::image_containing(address)?;
    if !in_image_range(file, address, std::mem::size_of::<i32>()) {
        return None;
    }
    let offset = unsafe { *(address as *const i32) };
    if offset == 0 {
        return None;
    }
    let target = address.wrapping_add((offset & !RELATIVE_INDIRECT_BIT) as isize as usize);
    if offset & RELATIVE_INDIRECT_BIT != 0 {
        if target & (POINTER_SIZE - 1) != 0 {
            return None;
        }
        let target_file = images::image_containing(target)?;
        if !in_image_range(target_file, target, POINTER_SIZE) {
            return None;
        }
        let resolved = unsafe { *(target as *const usize) };
        (resolved != 0).then_some(resolved)
    } else {
        Some(target)
    }
}

/// Reads a NUL-terminated UTF-8 protocol name at any byte alignment inside a loaded image.
fn read_image_cstring(address: usize) -> Option<String> {
    let file = images::image_containing(address)?;
    let available = file.end.checked_sub(address)?.min(MAX_PROTOCOL_NAME_BYTES);
    let bytes = unsafe { std::slice::from_raw_parts(address as *const u8, available) };
    let length = bytes.iter().position(|&byte| byte == 0)?;
    if length == 0 {
        return None;
    }
    std::str::from_utf8(&bytes[..length]).ok().map(str::to_owned)
}

fn in_image_range(file: &Loaded, address: usize, bytes: usize) -> bool {
    address >= file.start && address.checked_add(bytes).is_some_and(|end| end <= file.end)
}

/// Reports whether `address` is a 4-byte-aligned code address in an executable mapping of a loaded image.
fn is_executable_address(address: usize) -> bool {
    if address & WORD32_ALIGN_MASK != 0 {
        return false;
    }
    let Some(file) = images::image_containing(address) else {
        return false;
    };
    file.image.segments.iter().any(|segment| {
        if segment.initial_protection & VM_PROT_EXECUTE == 0 {
            return false;
        }
        let segment_start = segment.vm_address.wrapping_add(file.slide) as usize;
        let segment_end = segment_start.saturating_add(segment.vm_size as usize);
        if address < segment_start || address >= segment_end {
            return false;
        }
        segment.sections.is_empty()
            || segment.sections.iter().any(|section| {
                section.flags & SECTION_INSTRUCTION_FLAGS != 0 && {
                    let start = section.address.wrapping_add(file.slide) as usize;
                    let end = start.saturating_add(section.size as usize);
                    address >= start && address < end
                }
            })
    })
}

fn main_dispatch_queue() -> usize {
    // Apple's `__dispatch_main_q`: the lookup drops the first underscore.
    lookup("__dispatch_main_q")
        .map(|(address, _)| address)
        .unwrap_or_else(|| mach::dispatch_get_global_queue(DISPATCH_PRIORITY_DEFAULT, 0))
}
