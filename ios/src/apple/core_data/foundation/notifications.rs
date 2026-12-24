//! `NSNotificationCenter` and `NSNotification` observer registration and synchronous delivery.
//!
//! Used by `super::{register, foundation_tests}`, `crate::apple::shared::counted`, `crate::apple::screens::typing`,
//! and Apple framework lifecycle events. Uses `super::defaults`, `crate::apple::core_data::{run_loop,
//! string}`, `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: layout constants and observer globals, `Observer` and `QueuedNote` types,
//! public `notification_registrations_naming`/`post` functions, `register`, and Objective-C handlers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::defaults::save_changed_defaults;
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const CENTER_INSTANCE_SIZE: usize = 8;
const NOTIFICATION_INSTANCE_SIZE: usize = 32;
const NAME_OFFSET: usize = 8;
const OBJECT_OFFSET: usize = 16;
const USER_INFO_OFFSET: usize = 24;
const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

static OBSERVERS: Mutex<Vec<Observer>> = Mutex::new(Vec::new());
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static CENTER: OnceLock<Id> = OnceLock::new();

#[derive(Clone)]
struct Observer {
    /// Unique registration token checked before each call so removals mid-post take effect.
    token: u64,
    target: Id,
    selector: Sel,
    name: Option<String>,
    sender: Id,
    block: usize,
    /// `NSOperationQueue` a block observer runs on (`0` runs on the posting thread).
    queue: Id,
}

/// Wrapper block passing a notification block and `NSNotification` into `NSBlockOperation`.
#[repr(C)]
struct QueuedNote {
    header: BlockHeader,
    block: usize,
    note: Id,
}

/// Counts active registrations naming `object` as observer or sender (for dealloc diagnostics).
pub fn notification_registrations_naming(object: Id) -> usize {
    OBSERVERS
        .lock()
        .unwrap()
        .iter()
        .filter(|observer| observer.target == object || observer.sender == object)
        .count()
}

/// Drops the registrations of an observer being destroyed, as iOS 9 and later do.
pub fn forget_notification_observer(target: Id) {
    remove_observers_where(|observer| observer.target == target);
}

/// Posts a notification named `name` with `sender` and `info` to all matching observers.
pub fn post(name: &str, sender: Id, info: Id) {
    let note = notification(string::make(name), sender, info);
    deliver(note);
}

/// Registers `NSNotificationCenter` and `NSNotification`.
pub(super) fn register() {
    let center = define_class("NSNotificationCenter", "NSObject", CENTER_INSTANCE_SIZE);
    class_methods(center, &[("defaultCenter", default_center as usize)]);
    methods(
        center,
        &[
            ("addObserver:selector:name:object:", add_observer as usize),
            (
                "addObserverForName:object:queue:usingBlock:",
                add_observer_block as usize,
            ),
            ("removeObserver:", remove_observer as usize),
            ("removeObserver:name:object:", remove_observer_named as usize),
            ("postNotification:", post_notification as usize),
            ("postNotificationName:object:", post_name_object as usize),
            ("postNotificationName:object:userInfo:", post_name_object_info as usize),
        ],
    );

    let note = define_class("NSNotification", "NSObject", NOTIFICATION_INSTANCE_SIZE);
    methods(
        note,
        &[
            ("name", note_name as usize),
            ("object", note_object as usize),
            ("userInfo", note_user_info as usize),
        ],
    );
    class_methods(
        note,
        &[
            ("notificationWithName:object:", note_with_name as usize),
            ("notificationWithName:object:userInfo:", note_with_name_info as usize),
        ],
    );
}

fn name_of(name: Id) -> Option<String> {
    if name == 0 {
        None
    } else {
        Some(string::get(name))
    }
}

fn register_observer(target: Id, selector: Sel, name: Id, sender: Id, block: usize, queue: Id) {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    OBSERVERS.lock().unwrap().push(Observer {
        token,
        target,
        selector,
        name: name_of(name),
        sender,
        block,
        queue,
    });
}

/// Removes matching observers and releases their copied blocks outside the observer lock.
fn remove_observers_where(gone: impl Fn(&Observer) -> bool) {
    let mut blocks = Vec::new();
    OBSERVERS.lock().unwrap().retain(|observer| {
        if gone(observer) {
            blocks.push(observer.block);
        }
        !gone(observer)
    });
    for block in blocks.into_iter().filter(|&block| block != 0) {
        block_release(block as *mut _);
    }
}

fn notification(name: Id, sender: Id, info: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSNotification"));
    unsafe {
        *((object + NAME_OFFSET) as *mut Id) = name;
        *((object + OBJECT_OFFSET) as *mut Id) = sender;
        *((object + USER_INFO_OFFSET) as *mut Id) = info;
    }
    object
}

fn deliver(note: Id) {
    let (name, sender) = unsafe {
        (
            string::get(*((note + NAME_OFFSET) as *const Id)),
            *((note + OBJECT_OFFSET) as *const Id),
        )
    };
    let matching: Vec<Observer> = OBSERVERS
        .lock()
        .unwrap()
        .iter()
        .filter(|observer| {
            observer
                .name
                .as_deref()
                .map(|observer_name| observer_name == name)
                .unwrap_or(true)
                && (observer.sender == 0 || observer.sender == sender)
        })
        .cloned()
        .collect();
    for observer in matching {
        // Re-check registration in case an earlier observer removed this entry; retain any block.
        let held = {
            let observers = OBSERVERS.lock().unwrap();
            if !observers.iter().any(|entry| entry.token == observer.token) {
                continue;
            }
            (observer.block != 0).then(|| block_copy(observer.block as *mut _) as usize)
        };
        if let Some(block) = held {
            call_block_observer(block, observer.queue, note);
            block_release(block as *mut _);
        } else if !counted::is_ending(observer.target) {
            let selector_name = lock().sel_name(observer.selector);
            runtime::send(observer.target, &selector_name, &[note]);
        }
    }
    // Flush dirty defaults after app background/termination handlers finish, matching CFPreferences.
    if matches!(
        name.as_str(),
        "UIApplicationDidEnterBackgroundNotification" | "UIApplicationWillTerminateNotification"
    ) {
        save_changed_defaults();
    }
}

extern "C" fn run_queued_note(this: usize) {
    let queued = unsafe { &*(this as *const QueuedNote) };
    invoke_note_block(queued.block, queued.note);
}

fn invoke_note_block(block: usize, note: Id) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, note);
}

/// Invokes a block observer directly or synchronously on its target `NSOperationQueue`.
///
/// Runs inline when no queue is set, when already executing on `queue`, or when targeting the main
/// queue from the main thread. Otherwise submits an `NSBlockOperation` to `queue` and waits until
/// it finishes (matching Apple's `-[__NSObserver _doit:]`, including waiting on suspended queues).
fn call_block_observer(block: usize, queue: Id, note: Id) {
    let queues = runtime::class_named("NSOperationQueue");
    let on_main_queue = || run_loop::is_main_thread() && runtime::send(queues, "mainQueue", &[]) == queue;
    if queue == 0 || runtime::send(queues, "currentQueue", &[]) == queue || on_main_queue() {
        invoke_note_block(block, note);
        return;
    }
    let header = BlockHeader {
        isa: 0,
        flags: GLOBAL_BLOCK_FLAG,
        reserved: 0,
        invoke: run_queued_note as usize,
        descriptor: std::ptr::null(),
    };
    let queued = Box::into_raw(Box::new(QueuedNote { header, block, note }));
    let operation = runtime::send(runtime::class_named("NSBlockOperation"), "new", &[]);
    runtime::send(operation, "addExecutionBlock:", &[queued as usize]);
    runtime::send(queue, "addOperation:", &[operation]);
    runtime::send(operation, "waitUntilFinished", &[]);
    drop(unsafe { Box::from_raw(queued) });
}

extern "C" fn default_center(_: Class, _: Sel) -> Id {
    *CENTER.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSNotificationCenter")))
}

extern "C" fn add_observer(_this: Id, _: Sel, target: Id, selector: Sel, name: Id, sender: Id) {
    register_observer(target, selector, name, sender, 0, 0);
}

extern "C" fn add_observer_block(_this: Id, _: Sel, name: Id, sender: Id, queue: Id, block: usize) -> Id {
    let block = block_copy(block as *mut _) as usize;
    let token = runtime::alloc_instance(runtime::class_named("NSObject"));
    register_observer(token, 0, name, sender, block, queue);
    token
}

extern "C" fn remove_observer(_this: Id, _: Sel, target: Id) {
    remove_observers_where(|observer| observer.target == target);
}

/// Removes `target`'s registrations matching `name` (`nil` = any) and `sender` (`nil` = any).
extern "C" fn remove_observer_named(_this: Id, _: Sel, target: Id, name: Id, sender: Id) {
    let name = name_of(name);
    remove_observers_where(|observer| {
        observer.target == target
            && (name.is_none() || observer.name == name)
            && (sender == 0 || observer.sender == sender)
    });
}

extern "C" fn post_notification(_this: Id, _: Sel, note: Id) {
    deliver(note);
}

extern "C" fn post_name_object(_this: Id, _: Sel, name: Id, sender: Id) {
    deliver(notification(name, sender, 0));
}

extern "C" fn post_name_object_info(_this: Id, _: Sel, name: Id, sender: Id, info: Id) {
    deliver(notification(name, sender, info));
}

extern "C" fn note_name(this: Id, _: Sel) -> Id {
    unsafe { *((this + NAME_OFFSET) as *const Id) }
}

extern "C" fn note_object(this: Id, _: Sel) -> Id {
    unsafe { *((this + OBJECT_OFFSET) as *const Id) }
}

extern "C" fn note_user_info(this: Id, _: Sel) -> Id {
    unsafe { *((this + USER_INFO_OFFSET) as *const Id) }
}

extern "C" fn note_with_name(_: Class, _: Sel, name: Id, sender: Id) -> Id {
    notification(name, sender, 0)
}

extern "C" fn note_with_name_info(_: Class, _: Sel, name: Id, sender: Id, info: Id) -> Id {
    notification(name, sender, info)
}
