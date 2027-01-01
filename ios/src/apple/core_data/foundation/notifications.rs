//! `NSNotificationCenter` and `NSNotification` observer registration and synchronous delivery.
//!
//! Used by `super::{register, foundation_tests}`, `crate::apple::shared::counted`, `crate::apple::screens::typing`,
//! and Apple framework lifecycle events. Uses `super::defaults`, `crate::apple::core_data::{run_loop,
//! string}`, `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: layout constants and observer globals, `Observer`, `Observers` and `QueuedNote` types,
//! public `notification_registrations_naming`/`post` functions, `register`, and Objective-C handlers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::defaults::save_changed_defaults_final;
use super::key_value_store::save_changed_key_value_store;
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const CENTER_INSTANCE_SIZE: usize = 8;
const NOTIFICATION_INSTANCE_SIZE: usize = 40;
const NAME_OFFSET: usize = 8;
const OBJECT_OFFSET: usize = 16;
const USER_INFO_OFFSET: usize = 24;
/// Whether the notification holds a reference to its sender.
const SENDER_KEPT_OFFSET: usize = 32;
const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

static OBSERVERS: Mutex<Observers> = Mutex::new(Observers::new());
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static CENTER: OnceLock<Id> = OnceLock::new();

#[derive(Clone)]
struct Observer {
    /// Unique registration token checked before each call so removals mid-post take effect.
    token: u64,
    /// The center it was added to: a game may make centers of its own beside the default one.
    center: Id,
    target: Id,
    selector: Sel,
    name: Option<String>,
    sender: Id,
    block: usize,
    /// `NSOperationQueue` a block observer runs on (`0` runs on the posting thread).
    queue: Id,
}

/// All registrations by their token, so in the order they were made, and the ways to find one.
struct Observers {
    all: BTreeMap<u64, Observer>,
    /// `None` holds those that hear every name.
    by_name: BTreeMap<Option<String>, BTreeSet<u64>>,
    by_target: BTreeMap<Id, BTreeSet<u64>>,
}

impl Observers {
    const fn new() -> Self {
        Observers {
            all: BTreeMap::new(),
            by_name: BTreeMap::new(),
            by_target: BTreeMap::new(),
        }
    }

    fn add(&mut self, observer: Observer) {
        let token = observer.token;
        self.by_name.entry(observer.name.clone()).or_default().insert(token);
        self.by_target.entry(observer.target).or_default().insert(token);
        self.all.insert(token, observer);
    }

    /// Those that hear `name` from `sender` at a center, the oldest first.
    fn hearing(&self, center: Id, name: String, sender: Id) -> Vec<Observer> {
        let named = [Some(name), None].map(|name| self.by_name.get(&name));
        let tokens: BTreeSet<u64> = named.into_iter().flatten().flatten().copied().collect();
        let observers = tokens.iter().filter_map(|token| self.all.get(token));
        observers
            .filter(|observer| observer.center == center && (observer.sender == 0 || observer.sender == sender))
            .cloned()
            .collect()
    }

    /// Takes out those of a target that are `gone`.
    fn remove(&mut self, target: Id, gone: impl Fn(&Observer) -> bool) -> Vec<Observer> {
        let Some(tokens) = self.by_target.get_mut(&target) else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        tokens.retain(|token| {
            let is_gone = self.all.get(token).is_none_or(&gone);
            if is_gone {
                removed.extend(self.all.remove(token));
            }
            !is_gone
        });
        if tokens.is_empty() {
            self.by_target.remove(&target);
        }
        for observer in &removed {
            if let Some(tokens) = self.by_name.get_mut(&observer.name) {
                tokens.remove(&observer.token);
                if tokens.is_empty() {
                    self.by_name.remove(&observer.name);
                }
            }
        }
        removed
    }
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
        .all
        .values()
        .filter(|observer| observer.target == object || observer.sender == object)
        .count()
}

/// Drops the registrations of an observer being destroyed, as iOS 9 and later do.
pub fn forget_notification_observer(target: Id) {
    remove_observers_where(target, |_| true);
}

/// Reports whether any observer on the default center listens for `name` from `sender` or any object.
pub fn has_observer(name: &str, sender: Id) -> bool {
    let Some(&center) = CENTER.get() else {
        return false;
    };
    OBSERVERS.lock().unwrap().all.values().any(|observer| {
        observer.center == center
            && observer.name.as_deref() == Some(name)
            && (observer.sender == 0 || observer.sender == sender)
    })
}

/// Posts a notification named `name` with `sender` and `info` to all matching observers.
pub fn post(name: &str, sender: Id, info: Id) {
    deliver_new(default_center(0, 0), notification(string::make(name), sender, info));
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
    counted::count_class(note);
    methods(
        note,
        &[
            ("name", note_name as usize),
            ("object", note_object as usize),
            ("userInfo", note_user_info as usize),
            ("initWithName:object:userInfo:", note_init as usize),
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

fn register_observer(center: Id, target: Id, selector: Sel, name: Id, sender: Id, block: usize, queue: Id) {
    [target, sender].into_iter().for_each(note_named);
    if queue != 0 {
        counted::retain(queue);
    }
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    OBSERVERS.lock().unwrap().add(Observer {
        token,
        center,
        target,
        selector,
        name: name_of(name),
        sender,
        block,
        queue,
    });
}

/// Removes a target's matching registrations and releases their copied blocks outside the observer lock.
fn remove_observers_where(target: Id, gone: impl Fn(&Observer) -> bool) {
    let removed = OBSERVERS.lock().unwrap().remove(target, gone);
    for observer in removed.into_iter().filter(|observer| observer.block != 0) {
        block_release(observer.block as *mut _);
        counted::release(observer.target);
        if observer.queue != 0 {
            counted::release(observer.queue);
        }
    }
}

/// A new notification with one reference.
fn notification(name: Id, sender: Id, info: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSNotification"));
    fill_notification(object, name, sender, info)
}

fn fill_notification(object: Id, name: Id, sender: Id, info: Id) -> Id {
    counted::track_and_free(object, end_notification);
    [name, info].into_iter().for_each(|held| _ = counted::retain(held));
    // One that is ending (many post a goodbye from their `-dealloc`) is past keeping.
    let sender_kept = match counted::try_retain_live(sender) {
        Some(alive) => alive,
        None => {
            counted::retain(sender);
            true
        }
    };
    unsafe {
        *((object + NAME_OFFSET) as *mut Id) = name;
        *((object + OBJECT_OFFSET) as *mut Id) = sender;
        *((object + USER_INFO_OFFSET) as *mut Id) = info;
        *((object + SENDER_KEPT_OFFSET) as *mut bool) = sender_kept;
    }
    object
}

/// Lets go of what a notification held.
fn end_notification(note: Id) {
    let [name, sender, info] =
        [NAME_OFFSET, OBJECT_OFFSET, USER_INFO_OFFSET].map(|offset| unsafe { *((note + offset) as *const Id) });
    let sender_kept = unsafe { *((note + SENDER_KEPT_OFFSET) as *const bool) };
    [name, info].into_iter().for_each(counted::release);
    if sender_kept {
        counted::release(sender);
    }
}

/// Posts a new notification and gives it up again.
fn deliver_new(center: Id, note: Id) {
    deliver(center, note);
    counted::release(note);
}

fn deliver(center: Id, note: Id) {
    // Asked for, as a class of the game's own may keep them its own way.
    let name = string::get(runtime::send(note, "name", &[]));
    let sender = runtime::send(note, "object", &[]);
    let matching = OBSERVERS.lock().unwrap().hearing(center, name.clone(), sender);
    for observer in matching {
        // Re-check registration in case an earlier observer removed this entry; retain any block.
        let held = {
            let observers = OBSERVERS.lock().unwrap();
            if !observers.all.contains_key(&observer.token) {
                continue;
            }
            (observer.block != 0).then(|| {
                if observer.queue != 0 {
                    counted::retain(observer.queue);
                }
                block_copy(observer.block as *mut _) as usize
            })
        };
        if let Some(block) = held {
            call_block_observer(block, observer.queue, note);
            block_release(block as *mut _);
            if observer.queue != 0 {
                counted::release(observer.queue);
            }
        } else if !counted::is_ending(observer.target) {
            let selector_name = lock().sel_name(observer.selector);
            runtime::send(observer.target, &selector_name, &[note]);
        }
    }
    // Flush dirty defaults and iCloud key-value data after app background/termination handlers finish.
    if matches!(
        name.as_str(),
        "UIApplicationDidEnterBackgroundNotification" | "UIApplicationWillTerminateNotification"
    ) {
        save_changed_defaults_final();
        save_changed_key_value_store();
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
        isa: crate::apple_system::mach::global_block_class(),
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

extern "C" fn add_observer(this: Id, _: Sel, target: Id, selector: Sel, name: Id, sender: Id) {
    register_observer(this, target, selector, name, sender, 0, 0);
}

extern "C" fn add_observer_block(this: Id, _: Sel, name: Id, sender: Id, queue: Id, block: usize) -> Id {
    let block = block_copy(block as *mut _) as usize;
    let token = runtime::alloc_instance(runtime::class_named("NSObject"));
    counted::retain(token);
    register_observer(this, token, 0, name, sender, block, queue);
    counted::autorelease(token)
}

extern "C" fn remove_observer(this: Id, _: Sel, target: Id) {
    remove_observers_where(target, |observer| observer.center == this);
}

/// Removes `target`'s registrations matching `name` (`nil` = any) and `sender` (`nil` = any).
extern "C" fn remove_observer_named(this: Id, _: Sel, target: Id, name: Id, sender: Id) {
    let name = name_of(name);
    remove_observers_where(target, |observer| {
        observer.center == this
            && (name.is_none() || observer.name == name)
            && (sender == 0 || observer.sender == sender)
    });
}

extern "C" fn post_notification(this: Id, _: Sel, note: Id) {
    deliver(this, note);
}

extern "C" fn post_name_object(this: Id, _: Sel, name: Id, sender: Id) {
    deliver_new(this, notification(name, sender, 0));
}

extern "C" fn post_name_object_info(this: Id, _: Sel, name: Id, sender: Id, info: Id) {
    deliver_new(this, notification(name, sender, info));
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

extern "C" fn note_init(this: Id, _: Sel, name: Id, sender: Id, info: Id) -> Id {
    fill_notification(this, name, sender, info)
}

extern "C" fn note_with_name(_: Class, _: Sel, name: Id, sender: Id) -> Id {
    counted::autorelease(notification(name, sender, 0))
}

extern "C" fn note_with_name_info(_: Class, _: Sel, name: Id, sender: Id, info: Id) -> Id {
    counted::autorelease(notification(name, sender, info))
}
