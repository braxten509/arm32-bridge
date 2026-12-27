//! Buffer queue triggers: calls a game asks for when the queue's contents reach some condition.
//!
//! Used by `super::register` and `super::buffer_queue`. Uses `crate::apple_system::mach` for blocks.
//!
//! Main parts, in order: conditions, `Trigger`, noticing changes, `register`, installing, testing
//! and removing.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::buffer_queue::{self, extreme, total_duration, Look, Queue, CANNOT_MODIFY, PARAMETER_MISSING};
use crate::apple::media::core_video::{compare_times, CmTime};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const BAD_DURATION: i32 = -12765;
const BAD_CONDITION: i32 = -12767;
const BAD_TOKEN: i32 = -12768;

/// The `CMBufferQueueTriggerCondition` numbers.
const DURATION_BELOW: i32 = 1;
const DURATION_AT_MOST: i32 = 2;
const DURATION_ABOVE: i32 = 3;
const DURATION_AT_LEAST: i32 = 4;
const MIN_PRESENTATION_CHANGES: i32 = 5;
const MAX_PRESENTATION_CHANGES: i32 = 6;
const DATA_BECOMES_READY: i32 = 7;
const END_REACHED: i32 = 8;
const RESET: i32 = 9;
const COUNT_BELOW: i32 = 10;
const COUNT_ABOVE: i32 = 11;
const DURATION_AT_LEAST_AND_COUNT_ABOVE: i32 = 12;

#[derive(Clone, Copy)]
enum Action {
    /// Only for `CMBufferQueueTestTrigger`.
    Nothing,
    Function(extern "C" fn(usize, usize), usize),
    Block(usize),
}

pub(super) struct Trigger {
    token: usize,
    condition: i32,
    time: CmTime,
    count: isize,
    action: Action,
    /// Whether the condition held at the last look; triggers fire when it starts to.
    held: bool,
    /// The presentation time last seen, for the "changes" conditions.
    seen: CmTime,
}

impl Trigger {
    pub(super) fn release(self) {
        if let Action::Block(block) = self.action {
            block_release(block as *mut BlockHeader);
        }
    }
}

/// What the conditions are judged on.
struct Facts {
    count: isize,
    duration: CmTime,
    earliest: CmTime,
    latest: CmTime,
    head_ready: bool,
    at_end: bool,
}

/// Asks the game about the buffers, so the queue must not be locked meanwhile.
fn facts(queue: &Queue, look: &Look) -> Facts {
    let buffers = &look.buffers;
    let times = || buffers.iter().map(|&buffer| queue.reader.presentation_time(buffer));
    Facts {
        count: buffers.len() as isize,
        duration: total_duration(queue, buffers),
        earliest: extreme(times(), false),
        latest: extreme(times(), true),
        head_ready: buffers.first().is_some_and(|&head| queue.reader.is_ready(head)),
        at_end: look.ended && buffers.is_empty(),
    }
}

/// Whether a condition that describes a state holds; "changes" and reset never just hold.
fn holds(trigger: &Trigger, facts: &Facts) -> bool {
    let order = compare_times(&facts.duration, &trigger.time);
    match trigger.condition {
        DURATION_BELOW => order < 0,
        DURATION_AT_MOST => order <= 0,
        DURATION_ABOVE => order > 0,
        DURATION_AT_LEAST => order >= 0,
        DATA_BECOMES_READY => facts.head_ready,
        END_REACHED => facts.at_end,
        COUNT_BELOW => facts.count < trigger.count,
        COUNT_ABOVE => facts.count > trigger.count,
        DURATION_AT_LEAST_AND_COUNT_ABOVE => order >= 0 && facts.count > trigger.count,
        _ => false,
    }
}

/// Updates what `trigger` remembers and says whether it should fire.
fn judge(trigger: &mut Trigger, facts: &Facts, was_reset: bool) -> bool {
    match trigger.condition {
        MIN_PRESENTATION_CHANGES | MAX_PRESENTATION_CHANGES => {
            let now = if trigger.condition == MIN_PRESENTATION_CHANGES {
                facts.earliest
            } else {
                facts.latest
            };
            let changed = now.is_numeric() != trigger.seen.is_numeric()
                || (now.is_numeric() && compare_times(&now, &trigger.seen) != 0);
            trigger.seen = now;
            changed
        }
        RESET => was_reset,
        _ => {
            let held = holds(trigger, facts);
            let started = held && !trigger.held;
            trigger.held = held;
            started
        }
    }
}

thread_local! {
    /// The queues whose triggers this thread is running, innermost last.
    static FIRING: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
}

/// Whether this thread is inside one of `queue`'s trigger calls, where it may not be changed.
pub(super) fn is_firing(queue: Id) -> bool {
    FIRING.with(|firing| firing.borrow().contains(&queue))
}

/// Looks again at every trigger and runs those whose moment has come.
pub(super) fn changed(queue: Id, was_reset: bool) {
    let Some(this) = buffer_queue::queue_of(queue) else {
        return;
    };
    let due: Vec<(Action, usize)> = loop {
        if this.state().triggers.is_empty() {
            return;
        }
        let look = this.look();
        let facts = facts(this, &look);
        let mut state = this.state();
        if state.version != look.version {
            continue;
        }
        let due = state.triggers.iter_mut().filter_map(|trigger| {
            judge(trigger, &facts, was_reset).then(|| {
                if let Action::Block(block) = trigger.action {
                    // Held until it has run, as the trigger may be removed before.
                    block_copy(block as *mut BlockHeader);
                }
                (trigger.action, trigger.token)
            })
        });
        break due.collect();
    };
    for (action, token) in due {
        FIRING.with(|firing| firing.borrow_mut().push(queue));
        match action {
            Action::Nothing => (),
            Action::Function(function, refcon) => function(refcon, token),
            Action::Block(block) => {
                let header = block as *const BlockHeader;
                let run: extern "C" fn(usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
                run(block, token);
                block_release(block as *mut BlockHeader);
            }
        }
        FIRING.with(|firing| firing.borrow_mut().pop());
    }
}

/// Registers the trigger functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMBufferQueueInstallTrigger", install as usize),
        (
            "CMBufferQueueInstallTriggerWithIntegerThreshold",
            install_counting as usize,
        ),
        ("CMBufferQueueInstallTriggerHandler", install_handler as usize),
        ("CMBufferQueueInstallTriggerWithHandler", install_handler as usize),
        (
            "CMBufferQueueInstallTriggerHandlerWithIntegerThreshold",
            install_counting_handler as usize,
        ),
        ("CMBufferQueueRemoveTrigger", remove as usize),
        ("CMBufferQueueTestTrigger", test as usize),
    ] {
        registry.function(name, function);
    }
}

fn add(queue: Id, condition: i32, time: CmTime, count: isize, action: Action, out: *mut usize) -> i32 {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let Some(this) = buffer_queue::queue_of(queue) else {
        return PARAMETER_MISSING;
    };
    if is_firing(queue) {
        return CANNOT_MODIFY;
    }
    if !(DURATION_BELOW..=DURATION_AT_LEAST_AND_COUNT_ABOVE).contains(&condition) {
        return BAD_CONDITION;
    }
    let needs_time = condition <= DURATION_AT_LEAST;
    if needs_time && !time.is_numeric() {
        return BAD_DURATION;
    }
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut trigger = Trigger {
        token,
        condition,
        time: if time.is_numeric() { time } else { CmTime::new(0, 1) },
        count,
        action,
        held: false,
        seen: CmTime::INVALID,
    };
    loop {
        let look = this.look();
        let facts = facts(this, &look);
        let mut state = this.state();
        if state.version != look.version {
            continue;
        }
        // Only a change after installing counts.
        judge(&mut trigger, &facts, false);
        state.triggers.push(trigger);
        break;
    }
    if !out.is_null() {
        unsafe { *out = token };
    }
    0
}

/// A callback that was not given leaves a trigger that can only be tested.
fn function_action(callback: Option<extern "C" fn(usize, usize)>, refcon: usize) -> Action {
    callback.map_or(Action::Nothing, |callback| Action::Function(callback, refcon))
}

/// Copies the handler, and gives the copy back if the trigger is refused.
fn add_block(queue: Id, condition: i32, time: CmTime, count: isize, handler: usize, out: *mut usize) -> i32 {
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    let action = if copied == 0 {
        Action::Nothing
    } else {
        Action::Block(copied)
    };
    let status = add(queue, condition, time, count, action, out);
    if status != 0 {
        block_release(copied as *mut BlockHeader);
    }
    status
}

extern "C" fn install(
    queue: Id,
    callback: Option<extern "C" fn(usize, usize)>,
    refcon: usize,
    condition: i32,
    time: CmTime,
    out: *mut usize,
) -> i32 {
    add(queue, condition, time, 0, function_action(callback, refcon), out)
}

extern "C" fn install_counting(
    queue: Id,
    callback: Option<extern "C" fn(usize, usize)>,
    refcon: usize,
    condition: i32,
    count: isize,
    out: *mut usize,
) -> i32 {
    add(
        queue,
        condition,
        CmTime::INVALID,
        count,
        function_action(callback, refcon),
        out,
    )
}

extern "C" fn install_handler(queue: Id, condition: i32, time: CmTime, out: *mut usize, handler: usize) -> i32 {
    add_block(queue, condition, time, 0, handler, out)
}

extern "C" fn install_counting_handler(
    queue: Id,
    condition: i32,
    count: isize,
    out: *mut usize,
    handler: usize,
) -> i32 {
    add_block(queue, condition, CmTime::INVALID, count, handler, out)
}

extern "C" fn remove(queue: Id, token: usize) -> i32 {
    let Some(this) = buffer_queue::queue_of(queue) else {
        return PARAMETER_MISSING;
    };
    let gone = {
        let mut state = this.state();
        let place = state.triggers.iter().position(|trigger| trigger.token == token);
        place.map(|place| state.triggers.remove(place))
    };
    match gone {
        Some(trigger) => {
            trigger.release();
            0
        }
        None => BAD_TOKEN,
    }
}

extern "C" fn test(queue: Id, token: usize) -> u8 {
    let Some(this) = buffer_queue::queue_of(queue) else {
        return 0;
    };
    let facts = facts(this, &this.look());
    let state = this.state();
    let trigger = state.triggers.iter().find(|trigger| trigger.token == token);
    u8::from(trigger.is_some_and(|trigger| holds(trigger, &facts)))
}
