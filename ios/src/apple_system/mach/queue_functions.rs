//! Queue functions built on the scheduler: the `_f` forms, `dispatch_apply` and `dispatch_main`.
//!
//! A C function with its context is wrapped in a heap block, so queues, groups and sources treat it
//! like any block. Used by `super::{queues, queue_records, dispatch_blocks, channel_transfers}`. Uses
//! `super::{blocks, dispatch, object_contexts, queues, queue_context, queue_records}` and the main run loop.
//!
//! Main parts, in order: `FunctionBlock` and `Progress`, `register`, the function and closure
//! blocks, the C entry points and the parallel loop behind `dispatch_apply`.

use super::blocks::{block_release, BlockHeader, MALLOC_BLOCK_CLASS};
use super::dispatch::{self, WORKERS};
use super::kernel::deadline_nanos;
use super::{object_contexts, queue_context, queue_records, queues};
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Block flags: on the heap (freed with its last reference), holding one reference.
pub(crate) const HEAP_BLOCK_FLAGS: i32 = (1 << 24) | 2;
/// Most threads one `dispatch_apply` spreads over.
const MAXIMUM_APPLY_THREADS: usize = 8;

/// A heap block that calls a C function with a context.
#[repr(C)]
struct FunctionBlock {
    header: BlockHeader,
    context: usize,
    function: usize,
}

/// How far a parallel `dispatch_apply` has got.
struct Progress {
    next: AtomicUsize,
    finished: Mutex<usize>,
    all_finished: Condvar,
}

/// Registers the function forms of the queue calls and `dispatch_main`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_async_f", send_function as usize);
    registry.function("dispatch_async_swift_job", send_swift_job as usize);
    registry.function("dispatch_sync_f", wait_for_function as usize);
    registry.function("dispatch_async_and_wait_f", wait_for_function as usize);
    registry.function("dispatch_barrier_async_f", send_barrier_function as usize);
    registry.function("dispatch_barrier_sync_f", wait_for_barrier_function as usize);
    registry.function("dispatch_barrier_async_and_wait_f", wait_for_barrier_function as usize);
    registry.function("dispatch_after_f", send_function_after as usize);
    registry.function("dispatch_apply_f", apply_function as usize);
    registry.function("dispatch_main", dispatch_main as usize);
}

/// A new heap block, holding one reference, that calls `function(context)`.
pub(crate) fn function_block(context: usize, function: usize) -> usize {
    make_block(context, function, run_function_block)
}

/// A new heap block, holding one reference, that calls `function` with the context `object` has then.
pub(crate) fn object_function_block(object: usize, function: usize) -> usize {
    make_block(object, function, run_object_function_block)
}

fn make_block(context: usize, function: usize, invoke: extern "C" fn(usize)) -> usize {
    static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<FunctionBlock>(), 0, 0];
    let block = FunctionBlock {
        header: BlockHeader {
            isa: MALLOC_BLOCK_CLASS.load(Ordering::Relaxed),
            flags: HEAP_BLOCK_FLAGS,
            reserved: 0,
            invoke: invoke as usize,
            descriptor: &DESCRIPTOR,
        },
        context,
        function,
    };
    unsafe {
        let memory = libc::malloc(std::mem::size_of::<FunctionBlock>()) as *mut FunctionBlock;
        assert!(!memory.is_null(), "out of memory for a block");
        memory.write(block);
        memory as usize
    }
}

/// A heap block that runs `work`; it must be run exactly once.
pub(crate) fn closure_block(work: Box<dyn FnOnce() + Send>) -> usize {
    function_block(Box::into_raw(Box::new(work)) as usize, run_closure as usize)
}

pub(super) extern "C" fn send_function(queue: usize, context: usize, function: usize) {
    queues::send_copied(queue, function_block(context, function));
}

/// Sends a job of Swift's async library, which carries its own code; the class of service is
/// that of the queue.
extern "C" fn send_swift_job(queue: usize, job: usize, _quality: u32) {
    send_function(queue, job, run_swift_job as usize);
}

/// Calls the code a job's own type names, as `libdispatch` does with its own objects.
extern "C" fn run_swift_job(job: usize) {
    /// The start of the record that says what a job is (`DispatchClassMetadata` in Swift's ABI): it is
    /// laid out like an Objective-C class, whose five words come first.
    #[repr(C)]
    struct JobType {
        class: [usize; 5],
        table_kind: usize,
        invoke: extern "C" fn(job: usize, context: usize, flags: u32),
    }
    let kind = unsafe { &**(job as *const *const JobType) };
    (kind.invoke)(job, 0, 0);
}

extern "C" fn wait_for_function(queue: usize, context: usize, function: usize) {
    with_function_block(context, function, |block| queues::dispatch_sync(queue, block));
}

extern "C" fn send_barrier_function(queue: usize, context: usize, function: usize) {
    with_function_block(context, function, |block| queues::dispatch_barrier_async(queue, block));
}

extern "C" fn wait_for_barrier_function(queue: usize, context: usize, function: usize) {
    with_function_block(context, function, |block| queues::dispatch_barrier_sync(queue, block));
}

/// Hands `send` a function's block, which it copies if it keeps it.
fn with_function_block(context: usize, function: usize, send: impl FnOnce(usize)) {
    let block = function_block(context, function);
    send(block);
    block_release(block as *mut BlockHeader);
}

/// `dispatch_apply`: runs `block(index)` for every index, in parallel where the queue allows, and waits.
pub(super) extern "C" fn dispatch_apply(iterations: usize, queue: usize, block: usize) {
    if block == 0 {
        return;
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    apply(iterations, queue, block, invoke);
}

extern "C" fn apply_function(iterations: usize, queue: usize, context: usize, function: usize) {
    apply(iterations, queue, context, function);
}

extern "C" fn send_function_after(when: u64, queue: usize, context: usize, function: usize) {
    if let Some(target) = deadline_nanos(when) {
        dispatch::send_at(target, queue, function_block(context, function));
    }
}

/// Serves the main queue for ever; only the main thread may ask.
extern "C" fn dispatch_main() {
    if !crate::apple::core_data::run_loop::is_main_thread() {
        crate::log!("STOP: dispatch_main() must be called on the main thread");
        crate::loader::report::finish(1);
    }
    loop {
        crate::apple::core_data::run_loop::run_main_loop(None);
        // Only reached if the run loop is stopped: the main thread still never comes back.
        std::thread::park_timeout(std::time::Duration::from_millis(10));
    }
}

extern "C" fn run_function_block(block: usize) {
    let block = unsafe { &*(block as *const FunctionBlock) };
    let function: extern "C" fn(usize) = unsafe { std::mem::transmute(block.function) };
    function(block.context);
}

/// Like `run_function_block`, but `context` is the object whose context the function gets.
extern "C" fn run_object_function_block(block: usize) {
    let block = unsafe { &*(block as *const FunctionBlock) };
    let function: extern "C" fn(usize) = unsafe { std::mem::transmute(block.function) };
    function(object_contexts::get_context(block.context));
}

extern "C" fn run_closure(context: usize) {
    let work = unsafe { Box::from_raw(context as *mut Box<dyn FnOnce() + Send>) };
    work();
}

/// Calls `function(first, index)` for `index` in `0..iterations` on `queue`'s turn and waits.
///
/// `first` is the block itself for `dispatch_apply` and the context for `dispatch_apply_f`.
fn apply(iterations: usize, queue: usize, first: usize, function: usize) {
    if iterations == 0 || function == 0 {
        return;
    }
    let queue = if queue == 0 {
        // DISPATCH_APPLY_AUTO.
        queue_records::dispatch_get_global_queue(0, 0)
    } else {
        queue
    };
    let width = if queues::is_serial(queue) {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .min(MAXIMUM_APPLY_THREADS)
            .min(queues::width_of(queue).unwrap_or(usize::MAX))
    };
    let threads = width.min(iterations);
    // Already on that concurrent queue: waiting for another turn on it could last forever.
    if queues::is_concurrent(queue) && queue_context::frames().iter().any(|frame| frame.queue == queue) {
        return spread(iterations, threads, first, function);
    }
    let turn = closure_block(Box::new(move || spread(iterations, threads, first, function)));
    queues::dispatch_sync(queue, turn);
    block_release(turn as *mut BlockHeader);
}

/// Shares the indices out between this thread and `threads - 1` workers until all have been run.
fn spread(iterations: usize, threads: usize, first: usize, function: usize) {
    let progress = Arc::new(Progress {
        next: AtomicUsize::new(0),
        finished: Mutex::new(0),
        all_finished: Condvar::new(),
    });
    let frames = queue_context::frames();
    for _ in 1..threads {
        let progress = progress.clone();
        let frames = frames.clone();
        WORKERS.run(Box::new(move || {
            queue_context::with_frames(frames, || take_turns(&progress, iterations, first, function));
        }));
    }
    take_turns(&progress, iterations, first, function);
    let mut finished = progress.finished.lock().unwrap();
    while *finished < iterations {
        finished = progress.all_finished.wait(finished).unwrap();
    }
}

fn take_turns(progress: &Progress, iterations: usize, first: usize, function: usize) {
    loop {
        let index = progress.next.fetch_add(1, Ordering::SeqCst);
        // Past the end, `first` may already be gone: it is not touched.
        if index >= iterations {
            return;
        }
        let call: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(function) };
        call(first, index);
        let mut finished = progress.finished.lock().unwrap();
        *finished += 1;
        if *finished == iterations {
            progress.all_finished.notify_all();
        }
    }
}
