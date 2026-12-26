//! Queued touch samples and the coalesced history exposed during a touch callback.
//!
//! Used by delivery and UIEvent. Uses UITouch state and Foundation array helpers.
//! Joins pending moves, saves history for replay, and builds touch samples when requested.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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

type PendingMove = Arc<Mutex<Option<Vec<Sample>>>>;
static WAITING: Mutex<Option<HashMap<i32, PendingMove>>> = Mutex::new(None);

/// Moves only coalesce while they are queued. Any finger going down or up closes that batch.
pub(super) fn waiting_change(
    finger: i32,
    phase: Phase,
    current: Sample,
    mut history: Vec<Sample>,
    work: impl FnOnce(Sample, Vec<Sample>) + Send + 'static,
) -> Box<dyn FnOnce() + Send> {
    let mut table = WAITING.lock().unwrap();
    let waiting = table.get_or_insert_with(HashMap::new);
    if phase != Phase::Moved {
        waiting.clear();
        return Box::new(move || work(current, history));
    }
    let mut samples = waiting
        .remove(&finger)
        .and_then(|older| older.lock().unwrap().take())
        .unwrap_or_default();
    samples.append(&mut history);
    samples.push(current);
    let pending = Arc::new(Mutex::new(Some(samples)));
    waiting.insert(finger, pending.clone());
    Box::new(move || {
        let samples = {
            let mut table = WAITING.lock().unwrap();
            if let Some(waiting) = table.as_mut() {
                if waiting.get(&finger).is_some_and(|entry| Arc::ptr_eq(entry, &pending)) {
                    waiting.remove(&finger);
                }
            }
            pending.lock().unwrap().take()
        };
        if let Some(mut samples) = samples {
            if let Some(current) = samples.pop() {
                work(current, samples);
            }
        }
    })
}

#[derive(Clone)]
pub(super) struct History {
    event: Id,
    original: Id,
    previous: Point,
    samples: Arc<[Sample]>,
}

thread_local! {
    static HISTORY: RefCell<Option<History>> = const { RefCell::new(None) };
}

pub(super) fn history_for(object: Id, event: Id, samples: Vec<Sample>) -> Option<History> {
    (!samples.is_empty()).then(|| History {
        event,
        original: object,
        previous: point_of(object, "previousX", "previousY"),
        samples: samples.into(),
    })
}

pub(super) fn current_history() -> Option<History> {
    HISTORY.with(|history| history.borrow().clone())
}

struct RestoreHistory(Option<History>);

impl Drop for RestoreHistory {
    fn drop(&mut self) {
        HISTORY.with(|history| history.replace(self.0.take()));
    }
}

/// A nested touch or replay may temporarily replace the singleton events' current samples.
pub(super) fn with_history<T>(history: Option<History>, work: impl FnOnce() -> T) -> T {
    let _restore = RestoreHistory(HISTORY.with(|current| current.replace(history)));
    work()
}

pub(crate) fn coalesced_touches(event: Id, touch: Id) -> Id {
    let history = current_history().filter(|history| history.event == event && history.original == touch);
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
