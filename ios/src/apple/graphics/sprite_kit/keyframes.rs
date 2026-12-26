//! `SKKeyframeSequence`: values at points in time, and what lies between them.
//!
//! Used by `sprite_kit::register`; `super::emitters` reads a sequence as numbers for its particles. Uses
//! `super::bridge` for colors, `core_data::collections`, `shared::{described, object, properties, counted}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `Track`, `track_of`, `register`, and the class's methods.

use crate::apple::core_data::collections;
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `SKInterpolationMode`: straight, smooth, and none.
const SPLINE: isize = 2;
const STEP: isize = 3;
/// `SKRepeatModeLoop`.
const LOOP: isize = 2;
const VALUES: &str = "keyframeValues";
const TIMES: &str = "keyframeTimes";

/// A sequence of numbers or colors as plain numbers.
#[derive(Clone, Default)]
pub(super) struct Track {
    points: Vec<(f64, [f64; 4])>,
    mode: isize,
    loops: bool,
}

impl Track {
    /// The value at `time`: a color, or a number in all four places.
    pub(super) fn at(&self, time: f64) -> [f64; 4] {
        let (Some(first), Some(last)) = (self.points.first(), self.points.last()) else {
            return [0.0; 4];
        };
        let length = last.0 - first.0;
        let time = if self.loops && length > 0.0 {
            first.0 + (time - first.0).rem_euclid(length)
        } else {
            time
        };
        let after = self.points.iter().position(|(at, _)| *at > time);
        let (from, to) = match after {
            Some(0) => return first.1,
            Some(place) => (&self.points[place - 1], &self.points[place]),
            None => return last.1,
        };
        let part = (time - from.0) / (to.0 - from.0);
        let part = match (self.mode, after) {
            (STEP, _) => 0.0,
            (SPLINE, Some(place)) => return self.curved(place, part),
            _ => part,
        };
        [0, 1, 2, 3].map(|index| from.1[index] + (to.1[index] - from.1[index]) * part)
    }

    /// On a curve through all values, `part` of the way to the one at `place`. Beyond its ends the values come again
    /// the other way around.
    fn curved(&self, place: usize, part: f64) -> [f64; 4] {
        let value = |at: usize, index: usize| self.points[at].1[index];
        let before = if place >= 2 { place - 2 } else { place };
        let beyond = if place + 1 < self.points.len() {
            place + 1
        } else {
            place - 1
        };
        let (square, cube) = (part * part, part * part * part);
        [0, 1, 2, 3].map(|index| {
            let (first, from, to, last) = (
                value(before, index),
                value(place - 1, index),
                value(place, index),
                value(beyond, index),
            );
            0.5 * (2.0 * from
                + (to - first) * part
                + (2.0 * first - 5.0 * from + 4.0 * to - last) * square
                + (3.0 * from - first - 3.0 * to + last) * cube)
        })
    }
}

const CLASSES: &[Described] = &[Described {
    name: "SKKeyframeSequence",
    properties: &[
        ("interpolationMode", Whole(1)),
        ("repeatMode", Whole(1)),
        (VALUES, Copied),
        (TIMES, Copied),
    ],
    of_class: &[("sequence", Make(&[]))],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("SKKeyframeSequence"),
        &[
            ("initWithCapacity:", init_with_room as usize),
            ("initWithKeyframeValues:times:", init_with_values as usize),
            ("count", count as usize),
            ("addKeyframeValue:time:", add as usize),
            ("removeLastKeyframe", remove_last as usize),
            ("removeKeyframeAtIndex:", remove_at as usize),
            ("setKeyframeValue:forIndex:", set_value as usize),
            ("setKeyframeTime:forIndex:", set_time as usize),
            ("setKeyframeValue:time:forIndex:", set_both as usize),
            ("getKeyframeValueForIndex:", value_at as usize),
            ("getKeyframeTimeForIndex:", time_at as usize),
            ("sampleAtTime:", sample as usize),
        ],
    );
}

/// The sequence's values and their times.
fn frames(this: Id) -> Vec<(Id, f64)> {
    let list = |key| collections::array_items(property_get(this, key).unwrap_or(0) as Id);
    let times = list(TIMES).into_iter().map(number);
    list(VALUES).into_iter().zip(times).collect()
}

fn set_frames(this: Id, frames: &[(Id, f64)]) {
    let values: Vec<Id> = frames.iter().map(|frame| frame.0).collect();
    let times: Vec<Id> = frames.iter().map(|frame| number_object(frame.1)).collect();
    for (key, list) in [(VALUES, values), (TIMES, times)] {
        let list = collections::array_from(&list);
        property_set_object(this, key, list);
        counted::release(list);
    }
}

fn number(object: Id) -> f64 {
    let selector = runtime::sel("doubleValue");
    match runtime::imp_for(object, selector) {
        Some(implementation) if object != 0 => {
            let read: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            read(object, selector)
        }
        _ => 0.0,
    }
}

fn number_object(value: f64) -> Id {
    let class = runtime::class_named("NSNumber");
    let selector = runtime::sel("numberWithDouble:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(implementation) };
    make(class, selector, value)
}

fn is_number(object: Id) -> bool {
    runtime::is_kind_of(object, runtime::class_named("NSNumber"))
}

/// A sequence of numbers or colors; `None` for nil or an empty one.
pub(super) fn track_of(sequence: Id) -> Option<Track> {
    if sequence == 0 {
        return None;
    }
    let points: Vec<(f64, [f64; 4])> = frames(sequence)
        .into_iter()
        .map(|(value, time)| match is_number(value) {
            true => (time, [number(value); 4]),
            false => (time, drawing::rgba_if_color(value).unwrap_or([0.0; 4])),
        })
        .collect();
    let whole = |key| property_get(sequence, key).map_or(1, |value| value as isize);
    (!points.is_empty()).then(|| Track {
        points,
        mode: whole("interpolationMode"),
        loops: whole("repeatMode") == LOOP,
    })
}

extern "C" fn init_with_room(this: Id, _: Sel, _room: usize) -> Id {
    this
}

extern "C" fn init_with_values(this: Id, _: Sel, values: Id, times: Id) -> Id {
    let times = collections::array_items(times).into_iter().map(number);
    let times = times.chain(std::iter::repeat(0.0));
    change(this, |all| {
        *all = collections::array_items(values).into_iter().zip(times).collect()
    });
    this
}

extern "C" fn count(this: Id, _: Sel) -> usize {
    frames(this).len()
}

/// Changes the frames, which stay in the order they are given in.
fn change(this: Id, work: impl FnOnce(&mut Vec<(Id, f64)>)) {
    let mut all = frames(this);
    work(&mut all);
    set_frames(this, &all);
}

extern "C" fn add(this: Id, _: Sel, value: Id, time: f64) {
    if value != 0 {
        change(this, |all| all.push((value, time)));
    }
}

extern "C" fn remove_last(this: Id, _: Sel) {
    change(this, |all| {
        all.pop();
    });
}

extern "C" fn remove_at(this: Id, _: Sel, place: usize) {
    change(this, |all| {
        if place < all.len() {
            all.remove(place);
        }
    });
}

extern "C" fn set_value(this: Id, _: Sel, value: Id, place: usize) {
    change(this, |all| {
        if let Some(frame) = all.get_mut(place) {
            frame.0 = value;
        }
    });
}

extern "C" fn set_time(this: Id, _: Sel, time: f64, place: usize) {
    change(this, |all| {
        if let Some(frame) = all.get_mut(place) {
            frame.1 = time;
        }
    });
}

extern "C" fn set_both(this: Id, _: Sel, value: Id, time: f64, place: usize) {
    change(this, |all| {
        if let Some(frame) = all.get_mut(place) {
            *frame = (value, time);
        }
    });
}

extern "C" fn value_at(this: Id, _: Sel, place: usize) -> Id {
    frames(this).get(place).map_or(0, |frame| frame.0)
}

extern "C" fn time_at(this: Id, _: Sel, place: usize) -> f64 {
    frames(this).get(place).map_or(0.0, |frame| frame.1)
}

/// The value at a time: numbers and colors blend, of anything else the last one that began is given.
extern "C" fn sample(this: Id, _: Sel, time: f64) -> Id {
    let all = frames(this);
    let Some(&(first, _)) = all.first() else { return 0 };
    let is_color = drawing::rgba_if_color(first).is_some();
    match track_of(this) {
        Some(track) if is_number(first) => number_object(track.at(time)[0]),
        Some(track) if is_color => counted::autorelease(drawing::make_color(track.at(time))),
        _ => all
            .iter()
            .rev()
            .find(|frame| frame.1 <= time)
            .map_or(first, |frame| frame.0),
    }
}
