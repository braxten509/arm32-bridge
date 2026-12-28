//! `NSThread` creation, execution lifecycle, sleep helpers, and thread-local identity.
//!
//! Used by `super::{loop_core, perform, register, perform_tests}`. Uses `super::{loop_core,
//! runtime_send_f64}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::threads`.
//!
//! Main parts, in order: thread stack/sleep constants and thread-local slot, `register`,
//! `new_thread`/`spawn` helpers, and `NSThread` Objective-C class and instance method handlers.

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Duration;

use super::loop_core::{end_thread_loop, is_main_thread};
use super::{runtime_send_f64, STATE_OFFSET};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, call_block, BlockHeader};
use crate::apple_system::threads;
use crate::loader::translator_link::waiting;

// ----- NSThread: { isa, target, selector, argument, stack size } -----

const THREAD_INSTANCE_SIZE: usize = 40;
const THREAD_STACK_BYTES: usize = 16 << 20;
const MAX_SLEEP_SECONDS: f64 = 3600.0;
const DEFAULT_THREAD_PRIORITY: f64 = 0.5;
const QUALITY_OF_SERVICE_DEFAULT: isize = -1;

/// Opened each time an `NSThread` has finished, so a test can wait for that.
#[cfg(feature = "own_tests")]
pub(super) static THREAD_FINISHED: crate::apple::shared::test_gate::Gate = crate::apple::shared::test_gate::Gate::new();

thread_local! {
    pub(super) static CURRENT_THREAD: Cell<Id> = const { Cell::new(0) };
    /// What a started thread keeps until it ends: its target, its argument and its block.
    static KEPT: Cell<(Id, Id, usize)> = const { Cell::new((0, 0, 0)) };
}

/// Registers the `NSThread` class and its class/instance methods.
pub(super) fn register() {
    let thread = define_class("NSThread", "NSObject", THREAD_INSTANCE_SIZE);
    class_methods(
        thread,
        &[
            ("detachNewThreadSelector:toTarget:withObject:", thread_detach as usize),
            ("detachNewThreadWithBlock:", thread_detach_block as usize),
            ("currentThread", thread_current as usize),
            ("mainThread", thread_main as usize),
            ("isMainThread", thread_is_main_class as usize),
            ("sleepForTimeInterval:", thread_sleep as usize),
            ("sleepUntilDate:", thread_sleep_until as usize),
            ("setThreadPriority:", thread_set_priority as usize),
            ("threadPriority", thread_priority as usize),
            ("isMultiThreaded", thread_is_multithreaded as usize),
            ("callStackReturnAddresses", thread_call_stack as usize),
            ("callStackSymbols", thread_call_stack as usize),
            ("exit", thread_exit as usize),
        ],
    );
    methods(
        thread,
        &[
            ("initWithTarget:selector:object:", thread_init_with_target as usize),
            ("initWithBlock:", thread_init_with_block as usize),
            ("start", thread_start as usize),
            ("isMainThread", thread_is_main as usize),
            ("threadDictionary", thread_dictionary as usize),
            ("setName:", thread_set_name as usize),
            ("name", thread_name as usize),
            ("setStackSize:", thread_set_stack_size as usize),
            ("stackSize", thread_stack_size as usize),
            ("setThreadPriority:", thread_set_priority as usize),
            ("threadPriority", thread_priority as usize),
            ("qualityOfService", thread_quality_of_service as usize),
            ("setQualityOfService:", thread_set_quality_of_service as usize),
            ("cancel", thread_cancel as usize),
            ("isCancelled", thread_is_cancelled as usize),
            ("isExecuting", thread_is_executing as usize),
            ("isFinished", thread_is_finished as usize),
        ],
    );
}

pub(super) fn new_thread(target: Id, selector: Sel, argument: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSThread"));
    unsafe { *((object + STATE_OFFSET) as *mut [usize; 3]) = [target, selector, argument] };
    object
}

pub(super) fn spawn(thread: Id, target: Id, selector: Sel, argument: Id, why: &str) {
    let name = lock().sel_name(selector);
    // All kept while the thread runs, as on Apple.
    [thread, target, argument].into_iter().for_each(counted::keep);
    crate::log!(
        "thread started: -[{} {name}] ({why})",
        string::describe_class_of(target)
    );
    std::thread::Builder::new()
        .stack_size(THREAD_STACK_BYTES)
        .spawn(move || {
            threads::note_this_thread();
            CURRENT_THREAD.with(|cell| cell.set(thread));
            properties::property_set(thread, "executing", 1);
            KEPT.set((target, argument, 0));
            runtime::send(target, &name, &[argument]);
            end_started_thread(thread);
        })
        .expect("can't start a thread");
}

/// Lets go of what a started thread kept, once its work is over.
fn end_started_thread(thread: Id) {
    // What the work left in no pool of its own goes first, as on Apple.
    counted::pool_drain(0);
    let will_exit = string::make("NSThreadWillExitNotification");
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    runtime::send(center, "postNotificationName:object:", &[will_exit, thread]);
    let (target, argument, block) = KEPT.take();
    [argument, target]
        .into_iter()
        .filter(|&object| object != 0)
        .for_each(counted::release);
    if block != 0 {
        block_release(block as *mut BlockHeader);
    }
    end_thread_loop(thread);
    properties::property_set(thread, "executing", 0);
    properties::property_set(thread, "finished", 1);
    #[cfg(feature = "own_tests")]
    THREAD_FINISHED.open();
    counted::release(thread);
    // Final safe point for any deallocations queued while this thread ran.
    counted::dealloc_pending();
}

/// `+[NSThread exit]`: nothing after it runs. The main thread goes on, since the phone needs it.
extern "C" fn thread_exit(_: Class, _: Sel) {
    if is_main_thread() {
        return crate::log!("NSThread: the game asked to end its main thread; it goes on");
    }
    let thread = CURRENT_THREAD.get();
    if thread != 0 && properties::property_get(thread, "executing").unwrap_or(0) != 0 {
        end_started_thread(thread);
    }
    threads::leave_this_thread();
}

pub(super) extern "C" fn thread_current(_: Class, _: Sel) -> Id {
    let started = CURRENT_THREAD.with(|cell| cell.get());
    if started != 0 {
        return started;
    }
    if is_main_thread() {
        return thread_main(0, 0);
    }
    CURRENT_THREAD.with(|cell| {
        if cell.get() == 0 {
            // Lazily wrap a thread created directly via `pthread_create`.
            cell.set(new_thread(0, 0, 0));
        }
        cell.get()
    })
}

pub(super) extern "C" fn thread_main(_: Class, _: Sel) -> Id {
    static MAIN: OnceLock<Id> = OnceLock::new();
    *MAIN.get_or_init(|| new_thread(0, 0, 0))
}

fn sleep_seconds(seconds: f64) {
    if seconds > 0.0 {
        waiting(|| std::thread::sleep(Duration::from_secs_f64(seconds.min(MAX_SLEEP_SECONDS))));
    }
}

extern "C" fn thread_detach(_: Class, _: Sel, selector: Sel, target: Id, argument: Id) {
    spawn(
        new_thread(target, selector, argument),
        target,
        selector,
        argument,
        "detachNewThreadSelector",
    );
}

extern "C" fn thread_init_with_target(this: Id, _: Sel, target: Id, selector: Sel, argument: Id) -> Id {
    // Held until the thread starts, which then keeps them itself.
    [target, argument].into_iter().for_each(counted::keep);
    unsafe { *((this + STATE_OFFSET) as *mut [usize; 3]) = [target, selector, argument] };
    this
}

extern "C" fn thread_init_with_block(this: Id, _: Sel, block: usize) -> Id {
    if block != 0 {
        let copied = block_copy(block as *mut BlockHeader) as usize;
        properties::property_set(this, "block", copied as u64);
    }
    this
}

fn spawn_block(thread: Id, copied_block: usize, why: &str) {
    crate::log!("thread started: block ({why})");
    counted::keep(thread);
    std::thread::Builder::new()
        .stack_size(THREAD_STACK_BYTES)
        .spawn(move || {
            threads::note_this_thread();
            CURRENT_THREAD.with(|cell| cell.set(thread));
            properties::property_set(thread, "executing", 1);
            KEPT.set((0, 0, copied_block));
            unsafe { call_block(copied_block) };
            end_started_thread(thread);
        })
        .expect("can't start a thread");
}

extern "C" fn thread_detach_block(_: Class, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    spawn_block(new_thread(0, 0, 0), copied, "detachNewThreadWithBlock");
}

extern "C" fn thread_start(this: Id, _: Sel) {
    if let Some(block) = properties::property_get(this, "block") {
        if block != 0 {
            properties::property_set(this, "block", 0);
            spawn_block(this, block as usize, "NSThread initWithBlock start");
            return;
        }
    }
    let state = (this + STATE_OFFSET) as *mut [usize; 3];
    let [target, selector, argument] = unsafe { *state };
    if target != 0 {
        // The selector stays: it tells a thread that was started before.
        unsafe { *state = [0, selector, 0] };
        spawn(this, target, selector, argument, "NSThread start");
        [target, argument].into_iter().for_each(counted::release);
    } else if selector != 0 {
        crate::log!("NSThread start: {this:#x} has no target, or was started before");
    } else {
        spawn(this, this, runtime::sel("main"), 0, "NSThread subclass start");
    }
}

extern "C" fn thread_is_main_class(_: Class, _: Sel) -> bool {
    is_main_thread()
}

extern "C" fn thread_is_main(this: Id, _: Sel) -> bool {
    this == thread_main(0, 0)
}

extern "C" fn thread_sleep(_: Class, _: Sel, seconds: f64) {
    sleep_seconds(seconds);
}

extern "C" fn thread_sleep_until(_: Class, _: Sel, date: Id) {
    sleep_seconds(runtime_send_f64(date, "timeIntervalSinceNow"));
}

extern "C" fn thread_set_priority(_: Class, _: Sel, _priority: f64) -> bool {
    true
}

extern "C" fn thread_priority(_: Class, _: Sel) -> f64 {
    DEFAULT_THREAD_PRIORITY
}

extern "C" fn thread_is_multithreaded(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn thread_dictionary(this: Id, _: Sel) -> Id {
    if let Some(existing) = properties::property_get(this, "threadDictionary") {
        return existing as Id;
    }
    let dictionary = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
    properties::property_set(this, "threadDictionary", dictionary as u64);
    dictionary
}

extern "C" fn thread_set_name(this: Id, _: Sel, name: Id) {
    properties::property_set_held(this, "name", name);
}

extern "C" fn thread_name(this: Id, _: Sel) -> Id {
    properties::property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn thread_is_finished(this: Id, _: Sel) -> bool {
    properties::property_get(this, "finished").is_some()
}

extern "C" fn thread_is_executing(this: Id, _: Sel) -> bool {
    properties::property_get(this, "executing").unwrap_or(0) != 0
}

extern "C" fn thread_cancel(this: Id, _: Sel) {
    properties::property_set(this, "cancelled", 1);
}

extern "C" fn thread_is_cancelled(this: Id, _: Sel) -> bool {
    properties::property_get(this, "cancelled").unwrap_or(0) != 0
}

extern "C" fn thread_set_stack_size(this: Id, _: Sel, size: usize) {
    properties::property_set(this, "stackSize", size as u64);
}

extern "C" fn thread_stack_size(this: Id, _: Sel) -> usize {
    properties::property_get(this, "stackSize").unwrap_or(THREAD_STACK_BYTES as u64) as usize
}

extern "C" fn thread_quality_of_service(this: Id, _: Sel) -> isize {
    properties::property_get(this, "qualityOfService")
        .map(|value| value as isize)
        .unwrap_or(QUALITY_OF_SERVICE_DEFAULT)
}

extern "C" fn thread_set_quality_of_service(this: Id, _: Sel, quality: isize) {
    properties::property_set(this, "qualityOfService", quality as u64);
}

extern "C" fn thread_call_stack(_: Class, _: Sel) -> Id {
    collections::array_from(&[])
}
