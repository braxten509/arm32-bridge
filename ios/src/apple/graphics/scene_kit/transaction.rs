//! `SCNTransaction` nested implicit-animation stack and completion block dispatch.
//!
//! Used by `super::register` so games wrapping SceneKit property mutations in
//! `+[SCNTransaction begin]` / `+[SCNTransaction commit]` get consistent duration, timing
//! function, disable-actions flag, recursive lock/unlock, and completion block invocation.
//! `super::scene_view` uses it to run a completion handler later, `super::node_animations` to let changes glide.
//!
//! Uses `crate::apple::core_data::run_loop`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: default duration, per-thread stack and lock state, `TransactionFrame`
//! and `LockState`, `register`, `run_block_later`, and `SCNTransaction` class methods.

use std::cell::RefCell;
use std::sync::{Condvar, Mutex};
use std::thread::{self, ThreadId};

use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation::{curve_of, Curve};
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, call_block, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;
const DEFAULT_TRANSACTION_DURATION: f64 = 0.25;

thread_local! {
    /// Open transactions of this thread, innermost last (Apple keeps one stack per thread).
    static TRANSACTION_STACK: RefCell<Vec<TransactionFrame>> = const { RefCell::new(Vec::new()) };
}

static LOCK_STATE: Mutex<LockState> = Mutex::new(LockState { owner: None, depth: 0 });
static LOCK_WAKEUP: Condvar = Condvar::new();

struct LockState {
    owner: Option<ThreadId>,
    depth: usize,
}

#[derive(Clone, Copy)]
struct TransactionFrame {
    duration: f64,
    timing_function: Id,
    disable_actions: bool,
    completion_block: usize,
    /// Opened by the game with `begin`, and not by a setting changed outside of one.
    begun: bool,
}

impl Default for TransactionFrame {
    fn default() -> Self {
        Self {
            duration: DEFAULT_TRANSACTION_DURATION,
            timing_function: 0,
            disable_actions: false,
            completion_block: 0,
            begun: true,
        }
    }
}

/// Registers `SCNTransaction` and its class-level stack methods.
pub(super) fn register() {
    let transaction_class = define_class("SCNTransaction", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        transaction_class,
        &[
            ("begin", transaction_begin as usize),
            ("commit", transaction_commit as usize),
            ("flush", transaction_flush as usize),
            ("lock", transaction_lock as usize),
            ("unlock", transaction_unlock as usize),
            ("animationDuration", transaction_duration as usize),
            ("setAnimationDuration:", transaction_set_duration as usize),
            ("animationTimingFunction", transaction_timing_function as usize),
            ("setAnimationTimingFunction:", transaction_set_timing_function as usize),
            ("disableActions", transaction_disable_actions as usize),
            ("setDisableActions:", transaction_set_disable_actions as usize),
            ("completionBlock", transaction_completion_block as usize),
            ("setCompletionBlock:", transaction_set_completion_block as usize),
        ],
    );
}

/// Runs a zero-argument block on the main run loop after `seconds`, keeping a copy until then.
pub fn run_block_later(block: usize, seconds: f64) {
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if copied != 0 {
        run_copied_block_later(copied, seconds);
    }
}

fn run_copied_block_later(copied: usize, seconds: f64) {
    run_loop::post_after(
        seconds,
        Box::new(move || {
            unsafe { call_block(copied) };
            block_release(copied as *mut BlockHeader);
        }),
    );
}

/// Reads the innermost open transaction of this thread.
fn innermost<ResultType>(read: impl FnOnce(&TransactionFrame) -> ResultType) -> Option<ResultType> {
    TRANSACTION_STACK.with(|stack| stack.borrow().last().map(read))
}

/// Changes the innermost transaction, opening an implicit one first when none is open.
fn change_innermost(change: impl FnOnce(&mut TransactionFrame)) {
    TRANSACTION_STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        if stack.is_empty() {
            // Without `begin`, changes happen at once unless the game sets a duration.
            stack.push(TransactionFrame {
                duration: 0.0,
                begun: false,
                ..TransactionFrame::default()
            });
        }
        if let Some(frame) = stack.last_mut() {
            change(frame);
        }
    });
}

/// How long a property changed right now takes to get there and along which curve; `None` when it happens at once.
pub(super) fn glide() -> Option<(f64, Option<Curve>)> {
    let (duration, curve) = innermost(|frame| {
        let moves = !frame.disable_actions && frame.duration > 0.0;
        moves.then_some((frame.duration, frame.timing_function))
    })??;
    Some((duration, curve_of(curve).or_else(|| Curve::named("easeInEaseOut"))))
}

/// Ends what was set outside of `begin` and `commit`: it holds until the next frame.
pub(super) fn end_turn() {
    let over: Vec<TransactionFrame> = TRANSACTION_STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        let over = stack.iter().filter(|frame| !frame.begun).copied().collect();
        stack.retain(|frame| frame.begun);
        over
    });
    over.iter().for_each(run_completion);
}

extern "C" fn transaction_begin(_: Class, _: Sel) {
    TRANSACTION_STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        // A nested transaction starts with its parent's timing, but its own completion block.
        let outer = stack
            .last()
            .filter(|frame| frame.begun || frame.duration > 0.0)
            .copied();
        let frame = TransactionFrame {
            completion_block: 0,
            begun: true,
            ..outer.unwrap_or_default()
        };
        stack.push(frame);
    });
}

extern "C" fn transaction_commit(_: Class, _: Sel) {
    let Some(frame) = TRANSACTION_STACK.with(|stack| stack.borrow_mut().pop()) else {
        return;
    };
    run_completion(&frame);
}

fn run_completion(frame: &TransactionFrame) {
    if frame.completion_block != 0 {
        // Apple calls it once the animations are over, never from inside `commit`.
        let wait = if frame.disable_actions { 0.0 } else { frame.duration };
        run_copied_block_later(frame.completion_block, wait);
    }
}

extern "C" fn transaction_flush(_: Class, _: Sel) {
    end_turn();
}

extern "C" fn transaction_lock(_: Class, _: Sel) {
    let current = thread::current().id();
    let mut state = LOCK_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while state.owner.is_some() && state.owner != Some(current) {
        state = LOCK_WAKEUP.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    state.owner = Some(current);
    state.depth += 1;
}

extern "C" fn transaction_unlock(_: Class, _: Sel) {
    let current = thread::current().id();
    let mut state = LOCK_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.owner == Some(current) && state.depth > 0 {
        state.depth -= 1;
        if state.depth == 0 {
            state.owner = None;
            LOCK_WAKEUP.notify_one();
        }
    }
}

extern "C" fn transaction_duration(_: Class, _: Sel) -> f64 {
    innermost(|frame| frame.duration).unwrap_or(DEFAULT_TRANSACTION_DURATION)
}

extern "C" fn transaction_set_duration(_: Class, _: Sel, value: f64) {
    change_innermost(|frame| frame.duration = value.max(0.0));
}

extern "C" fn transaction_timing_function(_: Class, _: Sel) -> Id {
    innermost(|frame| frame.timing_function).unwrap_or(0)
}

extern "C" fn transaction_set_timing_function(_: Class, _: Sel, value: Id) {
    change_innermost(|frame| frame.timing_function = value);
}

extern "C" fn transaction_disable_actions(_: Class, _: Sel) -> bool {
    innermost(|frame| frame.disable_actions).unwrap_or(false)
}

extern "C" fn transaction_set_disable_actions(_: Class, _: Sel, value: u8) {
    change_innermost(|frame| frame.disable_actions = value != 0);
}

extern "C" fn transaction_completion_block(_: Class, _: Sel) -> usize {
    innermost(|frame| frame.completion_block).unwrap_or(0)
}

extern "C" fn transaction_set_completion_block(_: Class, _: Sel, block: usize) {
    // With no open transaction there is no commit to wait for: run it after the default time.
    if TRANSACTION_STACK.with(|stack| stack.borrow().is_empty()) {
        run_block_later(block, DEFAULT_TRANSACTION_DURATION);
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    let mut replaced = 0;
    change_innermost(|frame| replaced = std::mem::replace(&mut frame.completion_block, copied));
    // Outside the stack's borrow: releasing may run clean-up that uses transactions.
    block_release(replaced as *mut BlockHeader);
}
