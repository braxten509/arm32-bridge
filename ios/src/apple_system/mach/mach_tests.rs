//! Unit tests for Mach ports, Apple Blocks, Grand Central Dispatch queues, and worker pooling.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::{blocks, dispatch, kernel, queues,
//! test_blocks}`, `crate::apple_system::groups`, `crate::apple::shared::counted`, and `crate::loader::symbols`.
//!
//! Main parts, in order: shared test block types and state, unit tests covering block lifetime,
//! `dispatch_after`, autorelease pool draining, global queues, semaphores, Mach ports, inline
//! `dispatch_sync`, worker thread reuse, and target-queue serialization and suspension.

use super::blocks::BLOCK_IS_GLOBAL;
use super::dispatch::{
    dispatch_after, dispatch_semaphore_create, dispatch_semaphore_signal, dispatch_semaphore_wait, dispatch_time,
};
use super::kernel::{mach_host_self, mach_thread_self, KERN_SUCCESS};
use super::queues::{
    dispatch_get_current_queue, dispatch_set_target_queue, dispatch_sync, held_job_count, suspended_queue_count,
    waiting_job_count,
};
use super::test_blocks::{counting, running, Counts, SUSPENDING};
use super::*;
use crate::apple::shared::test_gate::{open_when_blocking, Gate};
use crate::apple_system::groups;
use crate::loader::symbols::{leak, Registry};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread::ThreadId;

const TEST_CLASS_ISA: usize = 0x7000_0000;
const MACH_TASK_PORT: u32 = 0x103;
const KERN_INVALID_RIGHT_CODE: i32 = 17;

/// A global block carrying an identifier and the queue it expects `dispatch_get_current_queue` to report.
#[repr(C)]
struct TestBlock {
    header: BlockHeader,
    identifier: usize,
    queue: usize,
}

static INSIDE: AtomicUsize = AtomicUsize::new(0);
static MOST_INSIDE: AtomicUsize = AtomicUsize::new(0);
static FINISHED: AtomicUsize = AtomicUsize::new(0);
static WRONG_QUEUE: AtomicUsize = AtomicUsize::new(0);
static ORDER: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static SYNC_RUNS: Mutex<Vec<(usize, ThreadId, bool)>> = Mutex::new(Vec::new());
static SYNC_GATE: LazyLock<Arc<Gate>> = LazyLock::new(Default::default);

/// Every copy made by dispatch calls is released after running, and heap block counts balance.
#[own_test]
fn dispatched_blocks_are_disposed_after_they_ran() {
    let counts: &'static Counts = Box::leak(Box::default());
    let queue = dispatch_queue_create(0, 0);
    let group = groups::dispatch_group_create();
    dispatch_async(queue, counting(counts));
    groups::dispatch_group_async(group, queue, counting(counts));
    groups::dispatch_group_notify(group, queue, counting(counts));
    dispatch_after(0, queue, counting(counts));
    dispatch_sync(queue, running(|| {}));
    // The group's notify block was sent when the group emptied: behind the first wait.
    dispatch_sync(queue, running(|| {}));
    assert_eq!(
        counts.get(),
        (4, 4),
        "(copies, disposals) after the queue ran its blocks"
    );
    let heap = block_copy(counting(counts) as *mut BlockHeader);
    assert_eq!(block_copy(heap), heap);
    block_release(heap);
    assert_eq!(counts.get(), (5, 4), "a reference is still held");
    block_release(heap);
    assert_eq!(counts.get(), (5, 5));
}

/// `dispatch_after` with an already-passed deadline submits at once so later blocks stay behind it.
#[own_test]
fn dispatch_after_now_keeps_order_with_later_blocks() {
    let queue = dispatch_queue_create(0, 0);
    static STARTED: Gate = Gate::new();
    static GO: Gate = Gate::new();
    static RAN: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    dispatch_async(
        queue,
        running(|| {
            STARTED.open();
            GO.wait();
        }),
    );
    // The gate block has left the queue's waiting list: it holds the worker.
    STARTED.wait();
    dispatch_after(0, queue, running(|| RAN.lock().unwrap().push("after")));
    let queued = waiting_job_count(queue);
    dispatch_async(queue, running(|| RAN.lock().unwrap().push("async")));
    GO.open();
    dispatch_sync(queue, running(|| {}));
    assert_eq!(queued, 1, "the due block was queued by dispatch_after itself");
    assert_eq!(*RAN.lock().unwrap(), ["after", "async"]);
}

/// One autorelease pool covers everything a worker runs before going idle, matching libdispatch.
#[own_test]
fn worker_drains_its_pool_when_idle() {
    crate::apple::shared::counted::count_class(TEST_CLASS_ISA);
    let object = leak([TEST_CLASS_ISA, 0]);
    static FREED: Gate = Gate::new();
    crate::apple::shared::counted::track(object, |_| FREED.open());
    static SEEN_ALIVE: AtomicBool = AtomicBool::new(false);
    let _suspending = SUSPENDING.lock().unwrap_or_else(PoisonError::into_inner);
    let queue = dispatch_queue_create(0, 0);
    assert!(suspend_queue(queue));
    dispatch_async(
        queue,
        running(move || {
            crate::apple::shared::counted::autorelease(object);
        }),
    );
    dispatch_async(
        queue,
        running(move || SEEN_ALIVE.store(crate::apple::shared::counted::count(object).is_some(), Ordering::SeqCst)),
    );
    assert!(resume_queue(queue));
    dispatch_sync(queue, running(|| {}));
    assert!(
        SEEN_ALIVE.load(Ordering::SeqCst),
        "the next block on the same worker saw the object freed"
    );
    FREED.wait();
    assert_eq!(
        crate::apple::shared::counted::count(object),
        None,
        "the pool was drained once the worker ran dry"
    );
}

/// Each priority has a distinct plain and overcommit global queue; invalid inputs return NULL.
#[own_test]
fn each_priority_has_its_own_global_queue() {
    let queues: Vec<usize> = [2, 0, -2, -32768]
        .iter()
        .flat_map(|&priority| {
            [
                dispatch_get_global_queue(priority, 0),
                dispatch_get_global_queue(priority, 2),
            ]
        })
        .collect();
    let mut distinct = queues.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 8);
    assert!(!queues.contains(&0));
    assert_eq!(dispatch_get_global_queue(2, 0), queues[0], "the same queue every time");
    assert_eq!(
        (dispatch_get_global_queue(5, 0), dispatch_get_global_queue(0, 1)),
        (0, 0)
    );
    let high = queues[0];
    static CURRENT: AtomicUsize = AtomicUsize::new(0);
    let group = groups::dispatch_group_create();
    groups::dispatch_group_async(
        group,
        high,
        running(|| CURRENT.store(dispatch_get_current_queue(), Ordering::SeqCst)),
    );
    assert_eq!(groups::dispatch_group_wait(group, !0), 0);
    assert_eq!(CURRENT.load(Ordering::SeqCst), high);
}

/// Semaphore timeouts return `TIMED_OUT` (49) and signals that wake a waiter return non-zero.
#[own_test]
fn semaphore_answers_match_apples() {
    let semaphore = dispatch_semaphore_create(0);
    // A time that has already come when the wait looks at it.
    assert_eq!(dispatch_semaphore_wait(semaphore, dispatch_time(0, 0)), TIMED_OUT);
    assert_eq!(dispatch_semaphore_signal(semaphore), 0, "nobody waited");
    assert_eq!(dispatch_semaphore_wait(semaphore, 0), 0);
    let waiting = Arc::new(Gate::new());
    let waiter = std::thread::spawn({
        let waiting = waiting.clone();
        move || {
            open_when_blocking(&waiting);
            dispatch_semaphore_wait(semaphore, !0)
        }
    });
    waiting.wait();
    assert_eq!(dispatch_semaphore_signal(semaphore), 1, "the signal woke a waiter");
    assert_eq!(waiter.join().unwrap(), 0);
}

/// Deallocating or dropping send rights on task, host, and thread ports succeeds as on Apple.
#[own_test]
fn thread_and_task_ports_can_be_let_go() {
    let port_function = |name: &str| {
        let mut registry = Registry::default();
        crate::apple_system::register(&mut registry);
        registry.get(name).unwrap().0
    };
    let deallocate: extern "C" fn(u32, u32) -> i32 =
        unsafe { std::mem::transmute(port_function("mach_port_deallocate")) };
    let modify_references: extern "C" fn(u32, u32, u32, i32) -> i32 =
        unsafe { std::mem::transmute(port_function("mach_port_mod_refs")) };
    for port in [mach_thread_self(), mach_host_self(), MACH_TASK_PORT, 0, u32::MAX] {
        assert_eq!(
            deallocate(MACH_TASK_PORT, port),
            KERN_SUCCESS,
            "mach_port_deallocate({port:#x}) failed"
        );
    }
    assert_eq!(
        modify_references(MACH_TASK_PORT, mach_thread_self(), 0, -1),
        KERN_SUCCESS,
        "dropping a send right failed"
    );
    assert_eq!(
        modify_references(MACH_TASK_PORT, mach_thread_self(), 1, -1),
        KERN_INVALID_RIGHT_CODE,
        "a receive right that was never made was dropped"
    );
}

/// `dispatch_sync` runs inline on an idle serial queue, and waits its turn on a busy one.
#[own_test]
fn sync_onto_an_idle_serial_queue_runs_on_the_callers_thread() {
    let queue = dispatch_queue_create(0, 0);
    let noting = |identifier: usize| {
        let header = BlockHeader {
            isa: 0,
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke: note_sync_run as usize,
            descriptor: std::ptr::null(),
        };
        Box::leak(Box::new(TestBlock {
            header,
            identifier,
            queue,
        })) as *mut TestBlock as usize
    };
    let caller_thread = std::thread::current().id();
    dispatch_sync(queue, noting(0));
    assert_eq!(
        SYNC_RUNS.lock().unwrap().clone(),
        [(0, caller_thread, true)],
        "ran here, as the queue"
    );
    dispatch_async(queue, noting(1));
    // Block 1 is let go only once this thread waits its turn behind it.
    open_when_blocking(&SYNC_GATE);
    dispatch_sync(queue, noting(2));
    let runs = SYNC_RUNS.lock().unwrap().clone();
    assert_eq!(
        runs.iter().map(|entry| (entry.0, entry.2)).collect::<Vec<_>>(),
        [(0, true), (1, true), (2, true)],
        "the busy queue's block went first"
    );
}

#[own_test]
fn background_jobs_reuse_an_idle_thread() {
    // SpellCraft froze ~1 s on each screen change when every queued job spawned a new thread.
    static POOL: Workers = Workers::new();
    let threads: &'static Mutex<Vec<ThreadId>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    for round in 1..=6 {
        POOL.run(Box::new(move || {
            threads.lock().unwrap().push(std::thread::current().id())
        }));
        // The thread finishes its job and waits for the next one.
        POOL.wait_until_idle(|| threads.lock().unwrap().len() == round);
    }
    let mut thread_ids = threads.lock().unwrap().clone();
    assert_eq!(thread_ids.len(), 6);
    thread_ids.dedup();
    assert_eq!(
        (thread_ids.len(), POOL.started()),
        (1, 1),
        "jobs one after another share one thread"
    );
}

#[own_test]
fn queues_sharing_serial_target_take_turns() {
    let _suspending = SUSPENDING.lock().unwrap_or_else(PoisonError::into_inner);
    let target = dispatch_queue_create(0, 0);
    let first = dispatch_queue_create(0, 0);
    let second = dispatch_queue_create(0, 1);
    dispatch_set_target_queue(first, target);
    dispatch_set_target_queue(second, target);
    // The target is held busy, so every block sent to the three must be waiting on it.
    static STARTED: Gate = Gate::new();
    static GO: Gate = Gate::new();
    dispatch_async(
        target,
        running(|| {
            STARTED.open();
            GO.wait();
        }),
    );
    STARTED.wait();
    for i in 0..30 {
        let queue = [first, second, target][i % 3];
        dispatch_async(queue, make_test_block(i, queue));
    }
    assert_eq!(waiting_job_count(target), 30, "blocks didn't go to the target's line");
    GO.open();
    // A synchronous block waits its turn behind the others.
    dispatch_sync(first, make_test_block(100, first));
    assert_eq!(FINISHED.load(Ordering::SeqCst), 31);
    assert_eq!(MOST_INSIDE.load(Ordering::SeqCst), 1, "blocks overlapped");
    assert_eq!(
        WRONG_QUEUE.load(Ordering::SeqCst),
        0,
        "dispatch_get_current_queue named the wrong queue"
    );
    let order = ORDER.lock().unwrap().clone();
    let mut expected: Vec<usize> = (0..30).collect();
    expected.push(100);
    assert_eq!(order, expected, "blocks ran out of order");

    // A serial queue whose target is a suspended concurrent queue holds its blocks and runs them in order after resume.
    let concurrent = dispatch_queue_create(0, 1);
    let serial = dispatch_queue_create(0, 0);
    dispatch_set_target_queue(serial, concurrent);
    assert!(suspend_queue(concurrent));
    ORDER.lock().unwrap().clear();
    for i in 200..205 {
        dispatch_async(serial, make_test_block(i, serial));
    }
    assert_eq!(held_job_count(concurrent), 5, "the blocks weren't held back");
    assert!(
        ORDER.lock().unwrap().is_empty(),
        "a block ran through a suspended concurrent queue"
    );
    assert!(resume_queue(concurrent));
    dispatch_sync(serial, make_test_block(205, serial));
    assert_eq!(
        *ORDER.lock().unwrap(),
        (200..206).collect::<Vec<_>>(),
        "held blocks ran out of order"
    );
    assert_eq!(suspended_queue_count(), 0);
}

extern "C" fn record(block: usize) {
    let block = unsafe { &*(block as *const TestBlock) };
    let now = INSIDE.fetch_add(1, Ordering::SeqCst) + 1;
    MOST_INSIDE.fetch_max(now, Ordering::SeqCst);
    if dispatch_get_current_queue() != block.queue {
        WRONG_QUEUE.fetch_add(1, Ordering::SeqCst);
    }
    ORDER.lock().unwrap().push(block.identifier);
    INSIDE.fetch_sub(1, Ordering::SeqCst);
    FINISHED.fetch_add(1, Ordering::SeqCst);
}

fn make_test_block(identifier: usize, queue: usize) -> usize {
    let header = BlockHeader {
        isa: 0,
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: record as usize,
        descriptor: std::ptr::null(),
    };
    Box::leak(Box::new(TestBlock {
        header,
        identifier,
        queue,
    })) as *mut TestBlock as usize
}

extern "C" fn note_sync_run(block: usize) {
    let block = unsafe { &*(block as *const TestBlock) };
    // Block 1 holds the queue until the test lets it go.
    if block.identifier == 1 {
        SYNC_GATE.wait();
    }
    let right_queue = dispatch_get_current_queue() == block.queue;
    SYNC_RUNS
        .lock()
        .unwrap()
        .push((block.identifier, std::thread::current().id(), right_queue));
}

/// Guest-heap blocks allocated via `heap::malloc` (as NativeScript does) dispose cleanly without `libc::free` abort.
#[own_test]
fn guest_heap_block_releases_via_guest_allocator() {
    static DISPOSED: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn dummy_invoke(_block: *mut BlockHeader) {}
    extern "C" fn dummy_dispose(_block: *mut BlockHeader) {
        DISPOSED.fetch_add(1, Ordering::SeqCst);
    }
    let descriptor: [usize; 4] = [0, std::mem::size_of::<BlockHeader>(), 0, dummy_dispose as usize];
    let before = DISPOSED.load(Ordering::SeqCst);
    let raw = crate::apple_system::heap::malloc(std::mem::size_of::<BlockHeader>()) as *mut BlockHeader;
    assert!(!raw.is_null());
    unsafe {
        raw.write(BlockHeader {
            isa: 0,
            flags: HEAP_BLOCK_FLAGS | BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: dummy_invoke as usize,
            descriptor: &descriptor,
        });
    }
    assert_eq!(block_retain_count(raw), 1);
    assert!(block_retain_weakly(raw));
    assert_eq!(block_retain_count(raw), 2);
    block_drop(raw);
    assert_eq!(DISPOSED.load(Ordering::SeqCst), before);
    block_drop(raw);
    assert_eq!(DISPOSED.load(Ordering::SeqCst), before + 1);
}
