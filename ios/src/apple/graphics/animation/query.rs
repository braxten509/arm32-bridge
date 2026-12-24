//! Read-only presentation queries over running animations, contents animations, and `CATransition`s.
//!
//! Used by `graphics::pictures`, `graphics::layers`, `crate::apple::screens::views`, and `super::layer_bridge`.
//! Uses `super::{curves, objects, program, running, timing, values, DEFAULT_DURATION}`,
//! `super::super::layers`, `crate::apple::core_data::{collections, run_loop, string}`, and
//! `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: `TransitionLook` struct, presentation queries (`presented`, `presented_at`,
//! `programs`, `presented_value_at`), contents animation queries, layer/status inspection helpers,
//! and private `contents_animations` filter.

use std::sync::Arc;

use super::super::layers;
use super::curves::{curve_of, Curve};
use super::objects::{is_group, number, object};
use super::program::{present, Program, ProgramKind};
use super::running::running;
use super::timing::timing_of;
use super::values::{Shown, Value};
use super::DEFAULT_DURATION;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple_objects::runtime::Id;

/// A running `CATransition` summarized for the screen renderer (`pictures`).
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionLook {
    /// Transition kind (`"fade"`, `"moveIn"`, `"push"`, `"reveal"`, `"oglFlip"`, `"pageCurl"`, `"pageUnCurl"`).
    pub kind: String,
    /// Direction subtype (`"fromLeft"`, `"fromRight"`, `"fromTop"`, `"fromBottom"`, or `""`).
    pub subtype: String,
    /// Easing curve (linear when unset).
    pub curve: Curve,
    /// `(startProgress, endProgress)` range.
    pub progress: (f64, f64),
    /// Start timestamp in media time (seconds).
    pub begin: f64,
    /// Duration in seconds.
    pub duration: f64,
}

/// Evaluates what `layer` shows now over `model`, stacking animations in `beginTime` order.
pub fn presented(layer: Id, model: Shown) -> Shown {
    presented_at(layer, model, run_loop::animation_time())
}

/// Evaluates what `layer` shows at media time `now` over `model`.
pub fn presented_at(layer: Id, model: Shown, now: f64) -> Shown {
    let list = programs(layer);
    if list.is_empty() {
        return model;
    }
    present(&list, model, layers::local_time(layer, now), false)
}

/// Returns the compiled programs running on `layer`, sorted by `beginTime` (preserving add order on ties).
pub fn programs(layer: Id) -> Vec<Arc<Program>> {
    let mut list: Vec<Arc<Program>> = running()
        .iter()
        .filter(|entry| entry.layer == layer)
        .map(|entry| entry.program.clone())
        .collect();
    list.sort_by(|first, second| first.timing.begin.total_cmp(&second.timing.begin));
    list
}

/// Evaluates a single animated key path on `layer` at media time `now` over `model`.
pub fn presented_value_at(layer: Id, key: &str, model: Value, now: f64) -> Value {
    let list: Vec<Arc<Program>> = running()
        .iter()
        .filter(|entry| entry.layer == layer)
        .map(|entry| entry.program.clone())
        .collect();
    let local = layers::local_time(layer, now);
    let mut shown = model;
    for program in list {
        let ProgramKind::Property(property) = &program.kind else {
            continue;
        };
        if property.key != key {
            continue;
        }
        if let Some(progress) = program.timing.state(local).progress {
            if let Some(value) = property.value_over(
                program.eased_property(progress, property),
                program.timing.lap(local),
                shown,
            ) {
                shown = value;
            }
        }
    }
    shown
}

/// Reports whether `layer` currently has any `"contents"` animation attached.
pub fn animates_contents(layer: Id) -> bool {
    !contents_animations(layer).is_empty()
}

/// Returns the image object shown by `layer`'s `"contents"` animations at media time `now`, if any.
pub fn presented_contents_at(layer: Id, now: f64) -> Option<Id> {
    let mut list = contents_animations(layer);
    if list.is_empty() {
        return None;
    }
    list.sort_by(|&first, &second| number(first, "beginTime", 0.0).total_cmp(&number(second, "beginTime", 0.0)));
    let local = layers::local_time(layer, now);
    let mut shown = None;
    for animation in list {
        let timing = timing_of(animation, DEFAULT_DURATION);
        let Some(progress) = timing.state(local).progress else {
            continue;
        };
        let progress = curve_of(object(animation, "timingFunction")).map_or(progress, |curve| curve.at(progress));
        let values = object(animation, "values");
        let picture = if values != 0 {
            let pictures = collections::array_items(values);
            let count = pictures.len();
            let given = object(animation, "keyTimes");
            let given: Vec<f64> = if given == 0 {
                Vec::new()
            } else {
                collections::array_items(given)
                    .into_iter()
                    .map(layers::number_value)
                    .collect()
            };
            let times: Vec<f64> = if given.len() >= count {
                given
            } else {
                (0..count).map(|i| i as f64 / count as f64).collect()
            };
            times
                .iter()
                .take(count)
                .rposition(|&at| at <= progress)
                .and_then(|at| pictures.get(at).copied())
                .unwrap_or(0)
        } else {
            object(animation, if progress < 0.5 { "fromValue" } else { "toValue" })
        };
        if picture != 0 {
            shown = Some(picture);
        }
    }
    shown
}

/// Returns layers that have active (non-stopped) animations, used for diagnostics.
pub fn running_layers() -> Vec<Id> {
    running()
        .iter()
        .filter(|entry| !entry.stopped)
        .map(|entry| entry.layer)
        .collect()
}

/// Returns layers that hold any animation, including ended animations retained via fill mode.
pub fn animated_layers() -> Vec<Id> {
    running().iter().map(|entry| entry.layer).collect()
}

/// Returns the key paths of animations attached to `layer`, used for draw logs.
pub fn keys(layer: Id) -> Vec<String> {
    let list: Vec<Id> = running()
        .iter()
        .filter(|entry| entry.layer == layer)
        .map(|entry| entry.animation)
        .collect();
    list.into_iter()
        .map(|animation| match object(animation, "keyPath") {
            _ if is_group(animation) => "group".to_string(),
            0 => "-".to_string(),
            path => string::get(path),
        })
        .collect()
}

/// Reports whether `layer` currently has any animation attached.
pub fn animating(layer: Id) -> bool {
    running().iter().any(|entry| entry.layer == layer)
}

/// Lists all active `CATransition`s as `(layer, copied_animation, TransitionLook)`.
pub fn transitions() -> Vec<(Id, Id, TransitionLook)> {
    let list: Vec<(Id, Id)> = running()
        .iter()
        .filter(|entry| !entry.stopped)
        .map(|entry| (entry.layer, entry.animation))
        .collect();
    list.into_iter()
        .filter(|&(_, animation)| layers::is_kind(animation, "CATransition"))
        .map(|(layer, animation)| {
            let timing = timing_of(animation, DEFAULT_DURATION);
            let begin = layers::global_time(layer, timing.begin).unwrap_or(timing.begin);
            let end = layers::global_time(layer, timing.begin + timing.duration).unwrap_or(begin + timing.duration);
            let text = |key| match object(animation, key) {
                0 => String::new(),
                value => string::get(value),
            };
            let kind = match text("type") {
                kind if kind.is_empty() => "fade".to_string(),
                kind => kind,
            };
            let look = TransitionLook {
                kind,
                subtype: text("subtype"),
                curve: curve_of(object(animation, "timingFunction")).unwrap_or(Curve::LINEAR),
                progress: (
                    number(animation, "startProgress", 0.0),
                    number(animation, "endProgress", 1.0),
                ),
                begin,
                duration: (end - begin).max(0.0),
            };
            (layer, animation, look)
        })
        .collect()
}

/// Reports whether any non-stopped animation is currently running (`latest_end().is_some()` fast path).
pub fn any_running() -> bool {
    running().iter().any(|entry| !entry.stopped)
}

/// Returns the latest media-time end among active animations (`INFINITY` if any repeat forever).
pub fn latest_end() -> Option<f64> {
    let list: Vec<(Id, Id)> = running()
        .iter()
        .filter(|entry| !entry.stopped)
        .map(|entry| (entry.layer, entry.animation))
        .collect();
    list.into_iter()
        .map(|(layer, animation)| {
            let end = timing_of(animation, DEFAULT_DURATION).end();
            if end.is_finite() {
                layers::global_time(layer, end).unwrap_or(f64::INFINITY)
            } else {
                f64::INFINITY
            }
        })
        .reduce(f64::max)
}

fn contents_animations(layer: Id) -> Vec<Id> {
    let mut list: Vec<Id> = running()
        .iter()
        .filter(|entry| entry.layer == layer)
        .map(|entry| entry.animation)
        .collect();
    if !list.is_empty() {
        list.retain(|&animation| !is_group(animation) && string::get(object(animation, "keyPath")) == "contents");
    }
    list
}
