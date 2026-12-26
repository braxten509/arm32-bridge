//! Foundation `NSNotificationQueue`: posting notifications now or later.
//!
//! A later post waits for a run-loop turn, and duplicates still waiting are merged.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::run_loop`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `NSNotificationCenter`.
//!
//! "Post when idle" and "post as soon as possible" both post on the calling thread's next run-loop
//! turn. The run-loop modes argument is not honoured.
//!
//! Main parts, in order: posting styles and the waiting list, `register`, enqueueing and
//! dequeueing, and delivery.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSPostNow`.
const POST_NOW: usize = 3;
/// `NSNotificationCoalescingOnName` and `…OnSender`.
const COALESCE_ON_NAME: usize = 1;
const COALESCE_ON_SENDER: usize = 2;
const BOOL_MASK: usize = 0xFF;
const INSTANCE_SIZE: usize = 8;
const CENTER: &str = "queueCenter";

/// A notification waiting for its thread's run loop.
struct Waiting {
    token: u64,
    queue: Id,
    note: Id,
    sender: Id,
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// This thread's `+defaultQueue`.
    static DEFAULT_QUEUE: std::cell::Cell<Id> = const { std::cell::Cell::new(0) };
}

/// Registers `NSNotificationQueue`.
pub(super) fn register() {
    let class = define_class("NSNotificationQueue", "NSObject", INSTANCE_SIZE);
    class_methods(class, &[("defaultQueue", default_queue as usize)]);
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithNotificationCenter:", init_with_center as usize),
            ("enqueueNotification:postingStyle:", enqueue as usize),
            (
                "enqueueNotification:postingStyle:coalesceMask:forModes:",
                enqueue_with_mask as usize,
            ),
            ("dequeueNotificationsMatching:coalesceMask:", dequeue as usize),
        ],
    );
}

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn default_center() -> Id {
    runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[])
}

extern "C" fn init_with_center(this: Id, _: Sel, center: Id) -> Id {
    property_set_object(this, CENTER, center);
    this
}

extern "C" fn init(this: Id, selector: Sel) -> Id {
    init_with_center(this, selector, default_center())
}

extern "C" fn default_queue(class: Class, selector: Sel) -> Id {
    DEFAULT_QUEUE.with(|queue| {
        if queue.get() == 0 {
            queue.set(init(runtime::alloc_instance(class), selector));
        }
        queue.get()
    })
}

fn post(queue: Id, note: Id) {
    let center = property_get(queue, CENTER).unwrap_or(0) as Id;
    runtime::send(center, "postNotification:", &[note]);
}

fn same(first: Id, second: Id) -> bool {
    first == second || first != 0 && runtime::send(first, "isEqual:", &[second]) & BOOL_MASK != 0
}

/// Drops this queue's waiting notifications that match `note` in every way `mask` names.
extern "C" fn dequeue(this: Id, _: Sel, note: Id, mask: usize) {
    if note == 0 || mask & (COALESCE_ON_NAME | COALESCE_ON_SENDER) == 0 {
        return;
    }
    // Names and senders are the game's objects, so they are compared with the list unlocked.
    let candidates: Vec<(u64, Id)> = waiting()
        .iter()
        .filter(|entry| entry.queue == this)
        .map(|entry| (entry.token, entry.note))
        .collect();
    let name = runtime::send(note, "name", &[]);
    let sender = runtime::send(note, "object", &[]);
    for (token, candidate) in candidates {
        let name_matches = mask & COALESCE_ON_NAME == 0 || same(runtime::send(candidate, "name", &[]), name);
        let sender_matches = mask & COALESCE_ON_SENDER == 0 || runtime::send(candidate, "object", &[]) == sender;
        if name_matches && sender_matches {
            take(token);
        }
    }
}

/// Removes a waiting notification and gives up our reference to it.
fn take(token: u64) {
    let removed = {
        let mut list = waiting();
        list.iter()
            .position(|entry| entry.token == token)
            .map(|at| list.remove(at))
    };
    if let Some(entry) = removed {
        counted::release(entry.sender);
        counted::release(entry.note);
    }
}

extern "C" fn enqueue_with_mask(this: Id, selector: Sel, note: Id, style: usize, mask: usize, _modes: Id) {
    if note == 0 {
        return;
    }
    dequeue(this, selector, note, mask);
    if style == POST_NOW {
        return post(this, note);
    }
    counted::keep(note);
    // A waiting notification keeps its sender alive, as on Apple.
    let sender = runtime::send(note, "object", &[]);
    counted::keep(sender);
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    waiting().push(Waiting {
        token,
        queue: this,
        note,
        sender,
    });
    run_loop::post_to(
        run_loop::this_threads_loop(),
        Work::Native(Box::new(move || deliver(token))),
    );
}

/// Without a mask argument Apple merges on both name and sender.
extern "C" fn enqueue(this: Id, selector: Sel, note: Id, style: usize) {
    enqueue_with_mask(this, selector, note, style, COALESCE_ON_NAME | COALESCE_ON_SENDER, 0);
}

fn deliver(token: u64) {
    let found = waiting()
        .iter()
        .find(|entry| entry.token == token)
        .map(|entry| (entry.queue, entry.note));
    if let Some((queue, note)) = found {
        let sender = runtime::send(note, "object", &[]);
        [note, sender].into_iter().for_each(counted::keep);
        take(token);
        post(queue, note);
        [note, sender].into_iter().for_each(counted::release);
    }
}
