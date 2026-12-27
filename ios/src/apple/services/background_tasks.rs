//! What a game may still do after it is left: background tasks, how long they have, and their end.
//!
//! Used by `crate::apple::services::app` (leaving and coming back) and `screens::views` (the game's
//! `beginBackgroundTask…` and `endBackgroundTask:`). Uses `run_loop` for the deadline and `mach` blocks.
//!
//! Main parts, in order: `Tasks`, leaving and coming back, `time_remaining`, `begin`, `end`, `expire`.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::apple::core_data::run_loop;
use crate::apple_system::mach::{self, BlockHeader};

/// `UIBackgroundTaskInvalid`.
pub(crate) const INVALID: usize = 0;
const BUDGET_SECONDS: u64 = 25;
const NANOS_PER_SECOND: u64 = 1_000_000_000;

struct Tasks {
    next: usize,
    handlers: BTreeMap<usize, usize>,
    deadline: Option<u64>,
}

static TASKS: Mutex<Tasks> = Mutex::new(Tasks {
    next: 1,
    handlers: BTreeMap::new(),
    deadline: None,
});

fn now() -> u64 {
    mach::host_nanoseconds(libc::CLOCK_BOOTTIME)
}

pub(super) fn enter_background() {
    super::background_scheduler::entered_background();
    let deadline = now().saturating_add(BUDGET_SECONDS * NANOS_PER_SECOND);
    TASKS.lock().unwrap_or_else(|closed| closed.into_inner()).deadline = Some(deadline);
    run_loop::post_after(
        BUDGET_SECONDS as f64,
        Box::new(move || {
            let current = TASKS.lock().unwrap_or_else(|closed| closed.into_inner()).deadline;
            if current == Some(deadline) {
                expire();
            }
        }),
    );
}

pub(super) fn enter_foreground() {
    super::background_scheduler::entered_foreground();
    let deadline = TASKS
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .deadline
        .take();
    if deadline.is_some_and(|deadline| deadline <= now()) {
        expire();
    }
}

pub(crate) fn time_remaining() -> f64 {
    TASKS
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .deadline
        .map_or(f64::MAX, |deadline| {
            deadline.saturating_sub(now()) as f64 / NANOS_PER_SECOND as f64
        })
}

pub(crate) fn begin(handler: usize) -> usize {
    let copied = mach::block_copy(handler as *mut BlockHeader) as usize;
    let mut tasks = TASKS.lock().unwrap_or_else(|closed| closed.into_inner());
    if tasks.next >= u32::MAX as usize || tasks.deadline.is_some_and(|deadline| deadline <= now()) {
        drop(tasks);
        mach::block_release(copied as *mut BlockHeader);
        return INVALID;
    }
    let number = tasks.next;
    tasks.next += 1;
    tasks.handlers.insert(number, copied);
    number
}

pub(crate) fn end(number: usize) {
    let handler = TASKS
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .handlers
        .remove(&number);
    if let Some(handler) = handler {
        mach::block_release(handler as *mut BlockHeader);
    }
}

/// Pops one handler at a time because a callback may end other pending tasks.
pub(super) fn expire() {
    let last = {
        let mut tasks = TASKS.lock().unwrap_or_else(|closed| closed.into_inner());
        let last = tasks.next;
        if tasks.deadline.is_some() {
            tasks.deadline = Some(now());
        }
        last
    };
    loop {
        let handler = {
            let mut tasks = TASKS.lock().unwrap_or_else(|closed| closed.into_inner());
            let Some((&number, _)) = tasks.handlers.first_key_value() else {
                return;
            };
            if number >= last {
                return;
            }
            tasks.handlers.pop_first().map(|(_, handler)| handler)
        };
        if let Some(handler) = handler.filter(|handler| *handler != 0) {
            unsafe { mach::call_block(handler) };
            mach::block_release(handler as *mut BlockHeader);
        }
    }
}
