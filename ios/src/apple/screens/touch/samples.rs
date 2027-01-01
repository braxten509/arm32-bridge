//! Queued touch samples and the coalesced history exposed during a touch callback.
//!
//! Used by delivery and UIEvent. Uses UITouch state and Foundation array helpers.
//! Joins pending moves, saves history for replay, and builds touch samples when requested.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};

use super::objects::{point_of, set_point, Phase};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

#[derive(Clone, Copy)]
pub struct Sample {
    pub point: Point,
    pub stamp: f64,
}

/// One finger's way since it was last told of.
pub(super) struct Move {
    pub(super) finger: i32,
    pub(super) sample: Sample,
    pub(super) history: Vec<Sample>,
}

/// One finger's non-move change (began, ended, or cancelled) belonging to a single event.
pub(super) struct Edge {
    pub(super) finger: i32,
    pub(super) phase: Phase,
    pub(super) sample: Sample,
    pub(super) history: Vec<Sample>,
}

/// Moves that wait for their turn in the run loop, all fingers' together.
pub(super) struct Batch(Mutex<Option<Vec<Move>>>);

struct Queue {
    /// Fingers of one move change that is still being told.
    gathering: Vec<Move>,
    /// Fingers of one non-move change (such as `ACTION_CANCEL`) that is still being told.
    edges: Vec<Edge>,
    /// The batch that later moves may still join.
    open: Option<Arc<Batch>>,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    gathering: Vec::new(),
    edges: Vec::new(),
    open: None,
});

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stops later moves from joining the batch that already waits, as a finger going down or up does, so that what
/// moved before is told first. Used by `delivery::cancel_all` on the phone and by the own tests.
#[cfg(any(target_os = "android", feature = "own_tests"))]
pub(super) fn close_batch() {
    queue().open = None;
}

/// Gathers non-move finger changes belonging to the same Android `MotionEvent` until `is_last`.
pub(super) fn join_edges(edge: Edge, is_last: bool) -> Option<Vec<Edge>> {
    let mut queue = queue();
    queue.open = None;
    queue.edges.push(edge);
    if !is_last {
        return None;
    }
    Some(std::mem::take(&mut queue.edges))
}

/// Puts a finger's move with those that wait. Answers a new batch, which the caller has to queue, once the
/// last finger of a change is here and no batch is waiting.
pub(super) fn join_batch(moved: Move, is_last: bool) -> Option<Arc<Batch>> {
    let mut queue = queue();
    queue.gathering.push(moved);
    if !is_last {
        return None;
    }
    let change = std::mem::take(&mut queue.gathering);
    if let Some(open) = &queue.open {
        let mut waiting = open.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(waiting) = waiting.as_mut() {
            change.into_iter().for_each(|moved| add(waiting, moved));
            return None;
        }
    }
    let batch = Arc::new(Batch(Mutex::new(Some(change))));
    queue.open = Some(batch.clone());
    Some(batch)
}

/// Joins a move to an earlier one of the same finger, whose places become its history.
fn add(waiting: &mut Vec<Move>, moved: Move) {
    match waiting.iter_mut().find(|earlier| earlier.finger == moved.finger) {
        Some(earlier) => {
            earlier.history.push(earlier.sample);
            earlier.history.extend(moved.history);
            earlier.sample = moved.sample;
        }
        None => waiting.push(moved),
    }
}

impl Batch {
    /// Its moves, once its turn has come; later ones no longer join it.
    pub(super) fn take(&self) -> Vec<Move> {
        let mut queue = queue();
        if queue
            .open
            .as_ref()
            .is_some_and(|open| std::ptr::eq(Arc::as_ptr(open), self))
        {
            queue.open = None;
        }
        let mut moves = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        moves.take().unwrap_or_default()
    }
}

#[derive(Clone)]
pub(super) struct History {
    event: Id,
    original: Id,
    previous: Point,
    samples: Arc<[Sample]>,
}

thread_local! {
    /// One for each finger of the message that is being told.
    static HISTORY: RefCell<Vec<History>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn history_for(object: Id, event: Id, samples: Vec<Sample>) -> Option<History> {
    (!samples.is_empty()).then(|| History {
        event,
        original: object,
        previous: point_of(object, "previousX", "previousY"),
        samples: samples.into(),
    })
}

pub(super) fn current_history() -> Vec<History> {
    HISTORY.with(|history| history.borrow().clone())
}

struct RestoreHistory(Vec<History>);

impl Drop for RestoreHistory {
    fn drop(&mut self) {
        HISTORY.with(|history| history.replace(std::mem::take(&mut self.0)));
    }
}

/// A nested touch or replay may temporarily replace the singleton events' current samples.
pub(super) fn with_history<T>(history: Vec<History>, work: impl FnOnce() -> T) -> T {
    let _restore = RestoreHistory(HISTORY.with(|current| current.replace(history)));
    work()
}

pub(crate) fn coalesced_touches(event: Id, touch: Id) -> Id {
    let is_wanted = |history: &History| history.event == event && history.original == touch;
    let history = current_history().into_iter().find(is_wanted);
    let mut touches = Vec::new();
    if let Some(history) = history {
        let mut previous = history.previous;
        let class = runtime::class_named("UITouch");
        for sample in history.samples.iter() {
            let object = runtime::alloc_instance(class);
            set_point(object, "previousX", previous);
            set_point(object, "x", sample.point);
            property_set(object, "timestamp", sample.stamp.to_bits());
            property_set(object, "phase", Phase::Moved as u64);
            for key in ["view", "window", "tapCount"] {
                property_set(object, key, property_get(touch, key).unwrap_or(0));
            }
            touches.push(counted::autorelease(object));
            previous = sample.point;
        }
    }
    if touch != 0 {
        touches.push(touch);
    }
    counted::autorelease(collections::array_from(&touches))
}
