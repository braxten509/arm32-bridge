//! Unit tests for `NSOperation`, `NSBlockOperation`, and `NSOperationQueue`.
//!
//! Run under `cargo test` for `crate::apple::core_data::operations`. Uses `super::{operation, queue}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::{report, run}`.
//!
//! Main parts, in order: test block fixtures, dependency and completion-block ownership tests,
//! custom subclass dealloc lifecycle tests, and serial-queue completion ordering tests.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::operation::{block_operation, operation_completion_block, operation_set_completion_block, PENDING, WATCHED};
use super::queue::{
    queue_add_barrier_block, queue_add_operation, queue_add_operations, queue_operation_count, queue_set_limit,
    queue_set_suspended, queue_wait_all,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::test_gate::{Gate, HANG_LIMIT};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::test_blocks::{counting, Counts};
use crate::apple_system::mach::BlockHeader;
use crate::loader::report::LineWatch;
use crate::loader::run;

const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

static SECOND_RAN: AtomicBool = AtomicBool::new(false);
static FINISHED_OPERATIONS: Mutex<Vec<Id>> = Mutex::new(Vec::new());
static COUNT_IN_START: Mutex<Vec<Option<usize>>> = Mutex::new(Vec::new());
static STARTED_AND_FINISHED: Gate = Gate::new();
static COMPLETION_RAN: Gate = Gate::new();
static BARRIER_ORDER: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static BARRIER_ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
struct TestBlock {
    header: BlockHeader,
    queue: Id,
}

fn make_test_block(invoke: extern "C" fn(usize), queue_object: Id) -> usize {
    let header = BlockHeader {
        isa: 0,
        flags: GLOBAL_BLOCK_FLAG,
        reserved: 0,
        invoke: invoke as usize,
        descriptor: std::ptr::null(),
    };
    Box::leak(Box::new(TestBlock {
        header,
        queue: queue_object,
    })) as *mut TestBlock as usize
}

extern "C" fn nothing(_block: usize) {}

extern "C" fn second(_block: usize) {
    SECOND_RAN.store(true, Ordering::SeqCst);
}

extern "C" fn record_before_barrier(_block: usize) {
    let mut order = BARRIER_ORDER.lock().unwrap();
    assert!(!order.contains(&"barrier"), "before-barrier ran after barrier");
    assert!(!order.contains(&"after"), "before-barrier ran after post-barrier");
    order.push("before");
}

extern "C" fn record_barrier(_block: usize) {
    let concurrent = BARRIER_ACTIVE.fetch_add(1, Ordering::SeqCst);
    assert_eq!(concurrent, 0, "barrier ran concurrently");
    let mut order = BARRIER_ORDER.lock().unwrap();
    assert_eq!(order.len(), 2, "barrier ran before all earlier operations finished");
    order.push("barrier");
    BARRIER_ACTIVE.fetch_sub(1, Ordering::SeqCst);
}

extern "C" fn record_after_barrier(_block: usize) {
    let mut order = BARRIER_ORDER.lock().unwrap();
    assert!(order.contains(&"barrier"), "post-barrier operation ran before barrier");
    order.push("after");
}

/// First operation's completion block adds a second operation to the same serial queue and waits.
extern "C" fn completion(block: usize) {
    let queue_object = unsafe { (*(block as *const TestBlock)).queue };
    let target = block_operation(runtime::class_named("NSBlockOperation"), make_test_block(second, 0));
    queue_add_operations(queue_object, 0, collections::array_from(&[target]), 1);
    COMPLETION_RAN.open();
}

extern "C" fn own_is_finished(this: Id, _: Sel) -> bool {
    FINISHED_OPERATIONS.lock().unwrap().contains(&this)
}

extern "C" fn finish_in_start(this: Id, _: Sel) {
    let key = string::make("isFinished");
    runtime::send(this, "willChangeValueForKey:", &[key]);
    FINISHED_OPERATIONS.lock().unwrap().push(this);
    runtime::send(this, "didChangeValueForKey:", &[key]);
    counted::dealloc_pending();
    COUNT_IN_START.lock().unwrap().push(counted::game_count(this));
    STARTED_AND_FINISHED.open();
}

extern "C" fn start_and_return(_this: Id, _: Sel) {}

fn game_operation(name: &str, start: extern "C" fn(Id, Sel)) -> Id {
    let class = define_class(name, "NSOperation", 8);
    methods(
        class,
        &[("start", start as usize), ("isFinished", own_is_finished as usize)],
    );
    counted::count_game_class(class);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::watch_game_object(target);
    target
}

/// Enqueues `target` and releases the caller's own reference before the queue starts it.
fn hand_to_queue(target: Id) {
    let queue_object = runtime::send(
        runtime::send(runtime::class_named("NSOperationQueue"), "alloc", &[]),
        "init",
        &[],
    );
    queue_set_suspended(queue_object, 0, 1);
    queue_add_operation(queue_object, 0, target);
    runtime::send(target, "release", &[]);
    queue_set_suspended(queue_object, 0, 0);
}

/// Operations retain their dependencies so a waited-on game operation cannot dealloc early.
#[own_test]
fn operation_holds_its_dependencies() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("GameCountedDependency", "NSOperation", 8);
    counted::count_game_class(class);
    let create = |class: Id| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let (target, dependency) = (create(runtime::class_named("NSOperation")), create(class));
    counted::watch_game_object(dependency);
    runtime::send(target, "addDependency:", &[dependency]);
    assert_eq!(counted::game_count(dependency), Some(2), "held by the operation");
    runtime::send(target, "removeDependency:", &[dependency]);
    assert_eq!(counted::game_count(dependency), Some(1), "let go of");
}

/// `-completionBlock` returns the block retained and autoreleased so concurrent replacement is safe.
#[own_test]
fn completion_block_getter_outlives_replacement() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static COUNTS: Counts = Counts {
        copies: AtomicUsize::new(0),
        disposes: AtomicUsize::new(0),
        disposed: crate::apple::shared::test_gate::Gate::new(),
    };
    let target = runtime::send(
        runtime::send(runtime::class_named("NSOperation"), "alloc", &[]),
        "init",
        &[],
    );
    operation_set_completion_block(target, 0, counting(&COUNTS));
    let mark = counted::pool_mark();
    let got = operation_completion_block(target, 0);
    operation_set_completion_block(target, 0, 0);
    assert_eq!(COUNTS.get(), (1, 0), "freed while the caller still had it");
    assert_ne!(got, 0);
    counted::pool_drain(mark);
    assert_eq!(COUNTS.get(), (1, 1), "let go of when the pool drained");
}

/// A queued operation outlives the `-start` in which it finishes itself, then deallocs afterward.
#[own_test]
fn queued_operation_outlives_its_own_finish() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let target = game_operation("GameFinishesInStart", finish_in_start);
    let mut log = LineWatch::now();
    hand_to_queue(target);
    STARTED_AND_FINISHED.wait();
    assert_eq!(
        COUNT_IN_START.lock().unwrap()[0],
        Some(1),
        "let go of inside its own -start"
    );
    assert!(
        log.wait_for(&format!("dealloc GameFinishesInStart {target:#x}"), HANG_LIMIT),
        "never let go of"
    );
    assert_eq!(counted::game_count(target), Some(0));
}

/// An operation finished later via `isFinished` without KVO deallocs on the poller thread.
#[own_test]
fn poller_finished_operation_deallocs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let target = game_operation("GameFinishesLater", start_and_return);
    hand_to_queue(target);
    WATCHED.wait_until(|| PENDING.lock().unwrap().iter().any(|&(item, _, _)| item == target));
    let mut log = LineWatch::now();
    FINISHED_OPERATIONS.lock().unwrap().push(target);
    assert!(
        log.wait_for(&format!("dealloc GameFinishesLater {target:#x}"), HANG_LIMIT),
        "never dealloced"
    );
}

#[own_test]
fn completion_runs_after_the_operation_leaves_its_serial_queue() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSOperationQueue");
    let queue_object = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    queue_set_limit(queue_object, 0, 1);
    let first = block_operation(runtime::class_named("NSBlockOperation"), make_test_block(nothing, 0));
    operation_set_completion_block(first, 0, make_test_block(completion, queue_object));
    queue_add_operation(queue_object, 0, first);
    // Hangs here if the completion block waits forever on its own queue.
    COMPLETION_RAN.wait();
    assert!(SECOND_RAN.load(Ordering::SeqCst));
    queue_wait_all(queue_object, 0);
    assert_eq!(queue_operation_count(queue_object, 0), 0);
}

/// Barrier blocks wait for earlier operations and hold back later operations until finished.
#[own_test]
fn barrier_runs_after_earlier_and_before_later_operations() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    BARRIER_ORDER.lock().unwrap().clear();
    BARRIER_ACTIVE.store(0, Ordering::SeqCst);
    let queue_class = runtime::class_named("NSOperationQueue");
    let block_class = runtime::class_named("NSBlockOperation");
    let queue_object = runtime::send(runtime::send(queue_class, "alloc", &[]), "init", &[]);
    queue_set_suspended(queue_object, 0, 1);
    for _ in 0..2 {
        let before = block_operation(block_class, make_test_block(record_before_barrier, 0));
        queue_add_operation(queue_object, 0, before);
        counted::release(before);
    }
    queue_add_barrier_block(queue_object, 0, make_test_block(record_barrier, 0));
    for _ in 0..2 {
        let after = block_operation(block_class, make_test_block(record_after_barrier, 0));
        queue_add_operation(queue_object, 0, after);
        counted::release(after);
    }
    assert_eq!(
        queue_operation_count(queue_object, 0),
        4,
        "barrier block is hidden from operationCount"
    );
    queue_set_suspended(queue_object, 0, 0);
    queue_wait_all(queue_object, 0);
    assert_eq!(queue_operation_count(queue_object, 0), 0);
    assert_eq!(
        *BARRIER_ORDER.lock().unwrap(),
        ["before", "before", "barrier", "after", "after"]
    );
}
