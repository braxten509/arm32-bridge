//! Foundation `NSProgress`: counts of done work, arranged in trees, with cancel and pause.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object}` (retention and key-value observing),
//! `crate::apple_objects::runtime`, `crate::apple_system::mach` (running handler blocks), and
//! `crate::loader::symbols`.
//!
//! A table holds every progress object's state; the game's code (observers, handlers) is only
//! ever called with that table unlocked.
//!
//! Main parts, in order: the state table and current-progress stack, `register`, creation and the
//! tree, counts and fractions, cancel/pause/resume, and descriptions and user info.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, did_change, kvo_notify, methods, will_change};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, dispatch_async, dispatch_get_global_queue, BlockHeader};
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::symbols::{leak, Registry};

const INSTANCE_SIZE: usize = 8;
const FRACTION: &str = "fractionCompleted";
const FINISHED: &str = "finished";
const DESCRIPTION: &str = "localizedDescription";
const COMPLETED: &str = "completedUnitCount";
const PERCENT: f64 = 100.0;
/// The `userInfo` keys behind the file and speed properties.
const INFO_KEYS: [&str; 6] = [
    "NSProgressEstimatedTimeRemainingKey",
    "NSProgressThroughputKey",
    "NSProgressFileOperationKindKey",
    "NSProgressFileURLKey",
    "NSProgressFileTotalCountKey",
    "NSProgressFileCompletedCountKey",
];
/// The other exported key constants.
const OTHER_CONSTANTS: [&str; 4] = [
    "NSProgressFileOperationKindDownloading",
    "NSProgressFileOperationKindDecompressingAfterDownloading",
    "NSProgressFileOperationKindReceiving",
    "NSProgressFileOperationKindCopying",
];

#[derive(Default)]
struct State {
    total: i64,
    completed: i64,
    parent: Id,
    /// The units of the parent's total this progress stands for.
    share: i64,
    children: Vec<Id>,
    cancellable: bool,
    pausable: bool,
    cancelled: bool,
    paused: bool,
    cancellation_handler: usize,
    pausing_handler: usize,
    resuming_handler: usize,
    user_info: Vec<(Id, Id)>,
    description: Id,
    additional_description: Id,
    kind: Id,
}

/// One `-becomeCurrentWithPendingUnitCount:` still in force on a thread.
struct Current {
    progress: Id,
    pending: i64,
    claimed: bool,
}

static PROGRESSES: Mutex<Option<HashMap<Id, State>>> = Mutex::new(None);

/// Each thread's current progress objects, the innermost last.
static CURRENT: Lasting<RefCell<Vec<Current>>> = Lasting::new();

/// Registers `NSProgress` and its key constants.
pub(super) fn register(registry: &mut Registry) {
    for name in INFO_KEYS.into_iter().chain(OTHER_CONSTANTS) {
        registry.data(name, leak(string::make(name)));
    }
    let class = define_class("NSProgress", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("progressWithTotalUnitCount:", with_total as usize),
            ("discreteProgressWithTotalUnitCount:", discrete as usize),
            (
                "progressWithTotalUnitCount:parent:pendingUnitCount:",
                with_parent as usize,
            ),
            ("currentProgress", current_progress as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithParent:userInfo:", init_with_parent as usize),
            ("becomeCurrentWithPendingUnitCount:", become_current as usize),
            ("resignCurrent", resign_current as usize),
            ("addChild:withPendingUnitCount:", add_child as usize),
            ("totalUnitCount", total_count as usize),
            ("setTotalUnitCount:", set_total_count as usize),
            ("completedUnitCount", completed_count as usize),
            ("setCompletedUnitCount:", set_completed_count as usize),
            ("fractionCompleted", fraction_completed as usize),
            ("isIndeterminate", is_indeterminate as usize),
            ("isFinished", is_finished as usize),
            ("isCancellable", is_cancellable as usize),
            ("setCancellable:", set_cancellable as usize),
            ("isPausable", is_pausable as usize),
            ("setPausable:", set_pausable as usize),
            ("isCancelled", is_cancelled as usize),
            ("isPaused", is_paused as usize),
            ("cancel", cancel as usize),
            ("pause", pause as usize),
            ("resume", resume as usize),
            ("cancellationHandler", cancellation_handler as usize),
            ("setCancellationHandler:", set_cancellation_handler as usize),
            ("pausingHandler", pausing_handler as usize),
            ("setPausingHandler:", set_pausing_handler as usize),
            ("resumingHandler", resuming_handler as usize),
            ("setResumingHandler:", set_resuming_handler as usize),
            ("localizedDescription", localized_description as usize),
            ("setLocalizedDescription:", set_description as usize),
            ("localizedAdditionalDescription", additional_description as usize),
            (
                "setLocalizedAdditionalDescription:",
                set_additional_description as usize,
            ),
            ("kind", kind as usize),
            ("setKind:", set_kind as usize),
            ("userInfo", user_info as usize),
            ("setUserInfoObject:forKey:", set_user_info as usize),
            ("estimatedTimeRemaining", estimated_time as usize),
            ("setEstimatedTimeRemaining:", set_estimated_time as usize),
            ("throughput", throughput as usize),
            ("setThroughput:", set_throughput as usize),
            ("fileOperationKind", operation_kind as usize),
            ("setFileOperationKind:", set_operation_kind as usize),
            ("fileURL", file_url as usize),
            ("setFileURL:", set_file_url as usize),
            ("fileTotalCount", file_total as usize),
            ("setFileTotalCount:", set_file_total as usize),
            ("fileCompletedCount", file_completed as usize),
            ("setFileCompletedCount:", set_file_completed as usize),
        ],
    );
}

fn table() -> MutexGuard<'static, Option<HashMap<Id, State>>> {
    PROGRESSES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `action` on the state of `this`, made on first use. `action` must not call the game.
fn with<R>(this: Id, action: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = table();
    let state = guard
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_insert_with(|| State {
            cancellable: true,
            ..State::default()
        });
    action(state)
}

// ----- Creation and the tree -----

fn create(class: Class, total: i64) -> Id {
    let made = runtime::alloc_instance(class);
    with(made, |state| state.total = total);
    made
}

/// Makes `child` stand for `share` units of `parent`.
fn attach(parent: Id, child: Id, share: i64) {
    counted::keep(child);
    with(child, |state| {
        state.parent = parent;
        state.share = share;
    });
    changing(parent, || with(parent, |state| state.children.push(child)));
    let (cancelled, paused) = with(parent, |state| (state.cancelled, state.paused));
    if cancelled {
        cancel_tree(child);
    }
    if paused {
        pause_tree(child);
    }
    settle(child);
}

/// Attaches `child` to this thread's current progress, if one still waits for a child.
fn join_current(child: Id) {
    let claimed = CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        let entry = current.last_mut().filter(|entry| !entry.claimed)?;
        entry.claimed = true;
        Some((entry.progress, entry.pending))
    });
    if let Some((parent, pending)) = claimed {
        attach(parent, child, pending);
    }
}

extern "C" fn with_total(class: Class, _: Sel, total: i64) -> Id {
    let made = create(class, total);
    join_current(made);
    made
}

extern "C" fn discrete(class: Class, _: Sel, total: i64) -> Id {
    create(class, total)
}

extern "C" fn with_parent(class: Class, _: Sel, total: i64, parent: Id, pending: i64) -> Id {
    let made = create(class, total);
    if parent != 0 {
        attach(parent, made, pending);
    }
    made
}

extern "C" fn current_progress(_: Class, _: Sel) -> Id {
    CURRENT.with(|current| current.borrow().last().map_or(0, |entry| entry.progress))
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    with(this, |_| ());
    this
}

extern "C" fn init_with_parent(this: Id, _: Sel, parent: Id, info: Id) -> Id {
    let pairs = if info == 0 {
        Vec::new()
    } else {
        collections::dictionary_pairs(info)
    };
    for &(key, value) in &pairs {
        counted::keep(key);
        counted::keep(value);
    }
    with(this, |state| state.user_info = pairs);
    // The only parent this initializer may be given is the current progress.
    if parent != 0 && parent == current_progress(0, 0) {
        join_current(this);
    }
    this
}

extern "C" fn become_current(this: Id, _: Sel, pending: i64) {
    CURRENT.with(|current| {
        current.borrow_mut().push(Current {
            progress: this,
            pending,
            claimed: false,
        });
    });
}

/// Without a child made meanwhile, the pending units count as done.
extern "C" fn resign_current(this: Id, _: Sel) {
    let entry = CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        let position = current.iter().rposition(|entry| entry.progress == this)?;
        Some(current.remove(position))
    });
    if let Some(entry) = entry.filter(|entry| !entry.claimed) {
        add_completed(this, entry.pending);
    }
}

extern "C" fn add_child(this: Id, _: Sel, child: Id, pending: i64) {
    if child != 0 {
        attach(this, child, pending);
    }
}

// ----- Counts and fractions -----

/// Runs `change`, telling observers of the fraction of `this` and every progress above it.
fn changing(this: Id, change: impl FnOnce()) {
    let mut chain = vec![this];
    loop {
        let parent = with(*chain.last().unwrap_or(&this), |state| state.parent);
        if parent == 0 || chain.contains(&parent) {
            break;
        }
        chain.push(parent);
    }
    let before: Vec<bool> = chain.iter().map(|&progress| finished(progress)).collect();
    for &progress in &chain {
        will_change(progress, DESCRIPTION);
        will_change(progress, FRACTION);
    }
    change();
    for (&progress, was_finished) in chain.iter().zip(before).rev() {
        let is_finished = finished(progress);
        if is_finished != was_finished {
            let [old, new] = [was_finished, is_finished].map(collections::number_bool);
            kvo_notify(progress, FINISHED, old, new);
        }
        did_change(progress, FRACTION);
        did_change(progress, DESCRIPTION);
    }
}

fn add_completed(this: Id, units: i64) {
    will_change(this, COMPLETED);
    changing(this, || {
        with(this, |state| state.completed = state.completed.saturating_add(units))
    });
    did_change(this, COMPLETED);
    settle(this);
}

/// Hands a finished child's share to its parent and drops the link.
fn settle(this: Id) {
    let (parent, share) = with(this, |state| (state.parent, state.share));
    if parent == 0 || !finished(this) {
        return;
    }
    will_change(parent, COMPLETED);
    let mut took = false;
    changing(parent, || {
        took = with(this, |state| {
            if state.parent == parent {
                state.parent = 0;
                true
            } else {
                false
            }
        });
        if took {
            with(parent, |state| {
                state.children.retain(|&child| child != this);
                state.completed = state.completed.saturating_add(share);
            });
        }
    });
    did_change(parent, COMPLETED);
    if took {
        counted::release(this);
        settle(parent);
    }
}

fn counts(this: Id) -> (i64, i64) {
    with(this, |state| (state.total, state.completed))
}

fn indeterminate(total: i64, completed: i64) -> bool {
    total < 0 || completed < 0 || (total == 0 && completed == 0)
}

fn finished(this: Id) -> bool {
    let (total, completed) = counts(this);
    !indeterminate(total, completed) && completed >= total
}

/// Its own done units plus each child's share of its fraction, over its total.
fn fraction(this: Id) -> f64 {
    let (total, completed, children) = with(this, |state| (state.total, state.completed, state.children.clone()));
    if indeterminate(total, completed) {
        return 0.0;
    }
    if total == 0 {
        return 1.0;
    }
    let from_children: f64 = children
        .into_iter()
        .map(|child| fraction(child) * with(child, |state| state.share) as f64)
        .sum();
    (completed as f64 + from_children) / total as f64
}

extern "C" fn total_count(this: Id, _: Sel) -> i64 {
    counts(this).0
}

extern "C" fn set_total_count(this: Id, _: Sel, total: i64) {
    changing(this, || with(this, |state| state.total = total));
    settle(this);
}

extern "C" fn completed_count(this: Id, _: Sel) -> i64 {
    counts(this).1
}

/// Observers of `completedUnitCount` are told by the message dispatch around this setter.
extern "C" fn set_completed_count(this: Id, _: Sel, completed: i64) {
    changing(this, || with(this, |state| state.completed = completed));
    settle(this);
}

extern "C" fn fraction_completed(this: Id, _: Sel) -> f64 {
    fraction(this)
}

extern "C" fn is_indeterminate(this: Id, _: Sel) -> bool {
    let (total, completed) = counts(this);
    indeterminate(total, completed)
}

extern "C" fn is_finished(this: Id, _: Sel) -> bool {
    finished(this)
}

// ----- Cancel, pause, resume -----

macro_rules! flag {
    ($get:ident, $field:ident) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            with(this, |state| state.$field)
        }
    };
}

flag!(is_cancellable, cancellable);
flag!(is_pausable, pausable);
flag!(is_cancelled, cancelled);
flag!(is_paused, paused);

extern "C" fn set_cancellable(this: Id, _: Sel, value: u8) {
    with(this, |state| state.cancellable = value != 0);
}

extern "C" fn set_pausable(this: Id, _: Sel, value: u8) {
    with(this, |state| state.pausable = value != 0);
}

/// Runs a handler on a background queue (the dispatch keeps its own copy).
fn run_later(handler: usize) {
    if handler != 0 {
        dispatch_async(dispatch_get_global_queue(0, 0), handler);
        block_release(handler as *mut BlockHeader);
    }
}

/// A second reference to a kept handler, taken under the table lock so a setter can't free it.
fn borrowed(handler: usize) -> usize {
    if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    }
}

extern "C" fn cancel(this: Id, _: Sel) {
    cancel_tree(this);
}

fn cancel_tree(this: Id) {
    if with(this, |state| state.cancelled) {
        return;
    }
    will_change(this, "cancelled");
    let (handler, children) = with(this, |state| {
        state.cancelled = true;
        (borrowed(state.cancellation_handler), state.children.clone())
    });
    did_change(this, "cancelled");
    run_later(handler);
    for child in children {
        cancel_tree(child);
    }
}

extern "C" fn pause(this: Id, _: Sel) {
    pause_tree(this);
}

fn pause_tree(this: Id) {
    if with(this, |state| state.paused) {
        return;
    }
    will_change(this, "paused");
    let (handler, children) = with(this, |state| {
        state.paused = true;
        (borrowed(state.pausing_handler), state.children.clone())
    });
    did_change(this, "paused");
    run_later(handler);
    for child in children {
        pause_tree(child);
    }
}

extern "C" fn resume(this: Id, _: Sel) {
    resume_tree(this);
}

fn resume_tree(this: Id) {
    if !with(this, |state| state.paused) {
        return;
    }
    will_change(this, "paused");
    let (handler, children) = with(this, |state| {
        state.paused = false;
        (borrowed(state.resuming_handler), state.children.clone())
    });
    did_change(this, "paused");
    run_later(handler);
    for child in children {
        resume_tree(child);
    }
}

/// Keeps a copy of the new block in the chosen slot; runs it at once if the event already happened.
fn set_handler(this: Id, block: usize, slot: fn(&mut State) -> &mut usize, happened: fn(&State) -> bool) {
    let copy = borrowed(block);
    let (previous, now) = with(this, |state| {
        let now = if happened(state) { borrowed(copy) } else { 0 };
        (std::mem::replace(slot(state), copy), now)
    });
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
    run_later(now);
}

extern "C" fn cancellation_handler(this: Id, _: Sel) -> usize {
    with(this, |state| state.cancellation_handler)
}

extern "C" fn set_cancellation_handler(this: Id, _: Sel, block: usize) {
    set_handler(
        this,
        block,
        |state| &mut state.cancellation_handler,
        |state| state.cancelled,
    );
}

extern "C" fn pausing_handler(this: Id, _: Sel) -> usize {
    with(this, |state| state.pausing_handler)
}

extern "C" fn set_pausing_handler(this: Id, _: Sel, block: usize) {
    set_handler(this, block, |state| &mut state.pausing_handler, |state| state.paused);
}

extern "C" fn resuming_handler(this: Id, _: Sel) -> usize {
    with(this, |state| state.resuming_handler)
}

extern "C" fn set_resuming_handler(this: Id, _: Sel, block: usize) {
    set_handler(this, block, |state| &mut state.resuming_handler, |_| false);
}

// ----- Descriptions and user info -----

/// Replaces a kept object, releasing the old one outside the lock.
fn replace_kept(this: Id, value: Id, slot: fn(&mut State) -> &mut Id) {
    counted::keep(value);
    let previous = with(this, |state| std::mem::replace(slot(state), value));
    counted::release(previous);
}

extern "C" fn localized_description(this: Id, _: Sel) -> Id {
    match with(this, |state| state.description) {
        0 => {
            let percent = (fraction(this) * PERCENT).round() as i64;
            string::make(&format!("{percent}% completed"))
        }
        text => text,
    }
}

extern "C" fn set_description(this: Id, _: Sel, text: Id) {
    replace_kept(this, text, |state| &mut state.description);
}

extern "C" fn additional_description(this: Id, _: Sel) -> Id {
    match with(this, |state| state.additional_description) {
        0 => {
            let (total, completed) = counts(this);
            string::make(&format!("{completed} of {total}"))
        }
        text => text,
    }
}

extern "C" fn set_additional_description(this: Id, _: Sel, text: Id) {
    replace_kept(this, text, |state| &mut state.additional_description);
}

extern "C" fn kind(this: Id, _: Sel) -> Id {
    with(this, |state| state.kind)
}

extern "C" fn set_kind(this: Id, _: Sel, value: Id) {
    replace_kept(this, value, |state| &mut state.kind);
}

extern "C" fn user_info(this: Id, _: Sel) -> Id {
    let pairs = with(this, |state| state.user_info.clone());
    runtime::send(collections::dictionary_from(&pairs), "autorelease", &[])
}

/// A nil value removes the key.
extern "C" fn set_user_info(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return;
    }
    let name = string::get(key);
    // Keys are compared by their text, read before locking.
    let stale: Vec<Id> = with(this, |state| state.user_info.clone())
        .into_iter()
        .filter(|&(existing, _)| string::get(existing) == name)
        .map(|(existing, _)| existing)
        .collect();
    if value != 0 {
        counted::keep(key);
        counted::keep(value);
    }
    let dropped = with(this, |state| {
        let mut dropped = Vec::new();
        state.user_info.retain(|&(existing, old)| {
            let keep = !stale.contains(&existing);
            if !keep {
                dropped.extend([existing, old]);
            }
            keep
        });
        if value != 0 {
            state.user_info.push((key, value));
        }
        dropped
    });
    dropped.into_iter().for_each(counted::release);
}

fn info(this: Id, key: &str) -> Id {
    with(this, |state| state.user_info.clone())
        .into_iter()
        .find(|&(existing, _)| string::get(existing) == key)
        .map_or(0, |(_, value)| value)
}

macro_rules! info_property {
    ($get:ident, $set:ident, $key:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            info(this, INFO_KEYS[$key])
        }
        extern "C" fn $set(this: Id, selector: Sel, value: Id) {
            set_user_info(this, selector, value, string::make(INFO_KEYS[$key]));
        }
    };
}

info_property!(estimated_time, set_estimated_time, 0);
info_property!(throughput, set_throughput, 1);
info_property!(operation_kind, set_operation_kind, 2);
info_property!(file_url, set_file_url, 3);
info_property!(file_total, set_file_total, 4);
info_property!(file_completed, set_file_completed, 5);
