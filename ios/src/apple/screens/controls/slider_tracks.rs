//! `UISliderTrackConfiguration` and `UISliderTick`: a slider's marks, its neutral point and where it may stop.
//!
//! Used by `super::sliders`, which places the thumb and the track. Uses `super::{control_parts, helpers,
//! fonts}`, `core_data::collections`, `shared::{described, object, properties}` and `apple_objects::runtime`.
//!
//! Positions, the neutral point and the enabled range are shares of the track from 0 to 1. The private
//! `_setTrackConfiguration:` takes the same as a dictionary, which is how SwiftUI hands them over.
//!
//! Main parts, in order: the classes, the dictionary, where a finger may go, and drawing the marks.

use super::control_parts::{kept_part, paint, round};
use super::fonts::{font, SYSTEM_FONT};
use super::helpers::{get_id, set_frame};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TRACK: &str = "UISliderTrackConfiguration";
const TICK: &str = "UISliderTick";
const CONFIGURATION: &str = "trackConfiguration";
/// `UISliderStyleThumbless`.
const THUMBLESS: u64 = 1;
/// The room titles and pictures of marks take under the track.
pub(super) const MARK_ROOM: f64 = 18.0;
/// Most marks that have views of their own.
const MOST_MARKS: usize = 24;
const DOT_SIDE: f64 = 4.0;
const MARK_COLOR: Shade = ([0.6, 0.6, 0.62, 1.0], [0.45, 0.45, 0.47, 1.0]);
const DOTS: [&str; MOST_MARKS] = [
    "tick00", "tick01", "tick02", "tick03", "tick04", "tick05", "tick06", "tick07", "tick08", "tick09", "tick10",
    "tick11", "tick12", "tick13", "tick14", "tick15", "tick16", "tick17", "tick18", "tick19", "tick20", "tick21",
    "tick22", "tick23",
];
const NOTES: [&str; MOST_MARKS] = [
    "note00", "note01", "note02", "note03", "note04", "note05", "note06", "note07", "note08", "note09", "note10",
    "note11", "note12", "note13", "note14", "note15", "note16", "note17", "note18", "note19", "note20", "note21",
    "note22", "note23",
];

const CLASSES: &[Described] = &[
    Described {
        name: TICK,
        properties: &[("position", Single(0.0)), ("title", Copied), ("image", Strong)],
        of_class: &[("tickWithPosition:title:image:", Make(&["position", "title", "image"]))],
        ..BARE
    },
    Described {
        name: TRACK,
        properties: &[
            ("allowsTickValuesOnly", Flag(false)),
            ("neutralValue", Single(0.0)),
            ("minimumEnabledValue", Single(0.0)),
            ("maximumEnabledValue", Single(1.0)),
            ("ticks", Copied),
            // Ours: whether a neutral point was given at all.
            ("hasNeutralValue", Whole(0)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let track = runtime::class_named(TRACK);
    class_methods(
        track,
        &[
            ("configurationWithTicks:", with_ticks as usize),
            ("configurationWithNumberOfTicks:", with_count as usize),
        ],
    );
    methods(track, &[("setNeutralValue:", set_neutral as usize)]);
    methods(
        runtime::class_named("UISlider"),
        &[
            (CONFIGURATION, configuration as usize),
            ("setTrackConfiguration:", set_configuration as usize),
            ("_setTrackConfiguration:", set_from_dictionary as usize),
            ("sliderStyle", slider_style as usize),
            ("setSliderStyle:", set_slider_style as usize),
        ],
    );
}

// ----- The classes -----

fn new_configuration() -> Id {
    let class = runtime::class_named(TRACK);
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn with_ticks(_: Class, _: Sel, ticks: Id) -> Id {
    let made = new_configuration();
    runtime::send(made, "setTicks:", &[ticks]);
    counted::autorelease(made)
}

fn tick(position: f32) -> Id {
    let class = runtime::class_named(TICK);
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set(made, "position", f64::from(position).to_bits());
    made
}

/// Marks spread evenly from one end of the track to the other.
extern "C" fn with_count(class: Class, selector: Sel, count: isize) -> Id {
    let count = count.clamp(0, MOST_MARKS as isize) as usize;
    let steps = count.saturating_sub(1).max(1) as f32;
    let ticks: Vec<Id> = (0..count).map(|place| tick(place as f32 / steps)).collect();
    let list = collections::array_from(&ticks);
    ticks.into_iter().for_each(counted::release);
    let made = with_ticks(class, selector, list);
    counted::release(list);
    made
}

extern "C" fn set_neutral(this: Id, _: Sel, value: f32) {
    property_set(this, "neutralValue", f64::from(value).to_bits());
    property_set(this, "hasNeutralValue", 1);
}

// ----- The slider's -----

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    get_id(this, CONFIGURATION)
}

extern "C" fn set_configuration(this: Id, _: Sel, configuration: Id) {
    let own = match configuration {
        0 => 0,
        configuration => runtime::send(configuration, "copy", &[]),
    };
    property_set_object(this, CONFIGURATION, own);
    counted::release(own);
    for (dot, note) in DOTS.into_iter().zip(NOTES) {
        for key in [dot, note] {
            let view = get_id(this, key);
            if view != 0 {
                runtime::send(view, "setHidden:", &[1]);
            }
        }
    }
    super::own_size_changed(this);
    runtime::send(this, "setNeedsLayout", &[]);
    // The value may no longer be one the slider can stop at.
    let value: f32 = crate::apple::shared::asking::ask(this, "value");
    crate::apple::graphics::layers::send_struct(this, "setValue:", value);
}

extern "C" fn slider_style(this: Id, _: Sel) -> isize {
    property_get(this, "sliderStyle").unwrap_or(0) as isize
}

extern "C" fn set_slider_style(this: Id, _: Sel, style: isize) {
    property_set(this, "sliderStyle", style as u64);
    runtime::send(this, "setNeedsLayout", &[]);
}

pub(super) fn is_thumbless(slider: Id) -> bool {
    property_get(slider, "sliderStyle") == Some(THUMBLESS)
}

// ----- The dictionary -----

fn number(dictionary: Id, key: &str) -> Option<f32> {
    let value = collections::dictionary_named(dictionary, key);
    (value != 0 && collections::is_number(value)).then(|| collections::number_as_f64(value) as f32)
}

extern "C" fn set_from_dictionary(this: Id, selector: Sel, dictionary: Id) {
    if dictionary == 0 {
        set_configuration(this, selector, 0);
        return;
    }
    let made = new_configuration();
    if let Some(only) = number(dictionary, "ticksOnly") {
        property_set(made, "allowsTickValuesOnly", u64::from(only != 0.0));
    }
    if let Some(neutral) = number(dictionary, "neutral") {
        set_neutral(made, selector, neutral);
    }
    for (key, property) in [("lowest", "minimumEnabledValue"), ("highest", "maximumEnabledValue")] {
        if let Some(value) = number(dictionary, key) {
            property_set(made, property, f64::from(value).to_bits());
        }
    }
    let ticks: Vec<Id> = collections::array_items(collections::dictionary_named(dictionary, "ticks"))
        .into_iter()
        .take(MOST_MARKS)
        .map(|entry| {
            let made = tick(number(entry, "position").unwrap_or(0.0));
            for key in ["title", "image"] {
                let value = collections::dictionary_named(entry, key);
                if value != 0 {
                    property_set_object(made, key, value);
                }
            }
            made
        })
        .collect();
    let list = collections::array_from(&ticks);
    ticks.into_iter().for_each(counted::release);
    runtime::send(made, "setTicks:", &[list]);
    counted::release(list);
    set_configuration(this, selector, made);
    counted::release(made);
}

// ----- Where a finger may go -----

fn share(object: Id, key: &'static str, usual: f64) -> f64 {
    property_get(object, key).map_or(usual, f64::from_bits).clamp(0.0, 1.0)
}

fn ticks_of(slider: Id) -> Vec<Id> {
    let configuration = get_id(slider, CONFIGURATION);
    if configuration == 0 {
        return Vec::new();
    }
    collections::array_items(get_id(configuration, "ticks"))
}

/// Where the thumb comes to rest when it is asked to be at `part` of the track.
pub(super) fn settled(slider: Id, part: f64) -> f64 {
    let configuration = get_id(slider, CONFIGURATION);
    if configuration == 0 {
        return part;
    }
    let lowest = share(configuration, "minimumEnabledValue", 0.0);
    let highest = share(configuration, "maximumEnabledValue", 1.0).max(lowest);
    let part = part.clamp(lowest, highest);
    if property_get(configuration, "allowsTickValuesOnly") != Some(1) {
        return part;
    }
    ticks_of(slider)
        .into_iter()
        .map(|tick| share(tick, "position", 0.0))
        .filter(|&position| position >= lowest && position <= highest)
        .min_by(|one, other| (one - part).abs().total_cmp(&(other - part).abs()))
        .unwrap_or(part)
}

/// Where the filled part of the track starts, if not at its beginning.
pub(super) fn neutral(slider: Id) -> Option<f64> {
    let configuration = get_id(slider, CONFIGURATION);
    let given = configuration != 0 && property_get(configuration, "hasNeutralValue") == Some(1);
    given.then(|| share(configuration, "neutralValue", 0.0))
}

/// The room under the track that the words and pictures of the marks need.
pub(super) fn room_below(slider: Id) -> f64 {
    let noted = ticks_of(slider)
        .into_iter()
        .any(|tick| get_id(tick, "title") != 0 || get_id(tick, "image") != 0);
    if noted {
        MARK_ROOM
    } else {
        0.0
    }
}

// ----- Drawing the marks -----

/// Puts the marks and the neutral point along the track; `middle_at` answers where the thumb's middle is
/// for a share of the track.
pub(super) fn lay_marks(slider: Id, track: Rect, middle_at: &dyn Fn(f64) -> f64) {
    let color = shade(MARK_COLOR);
    let below = track.origin.y + track.size.height + 4.0;
    for (place, tick) in ticks_of(slider).into_iter().take(MOST_MARKS).enumerate() {
        let middle = middle_at(share(tick, "position", 0.0));
        let dot = kept_part(slider, DOTS[place], slider, "UIView");
        paint(dot, color);
        round(dot, DOT_SIDE / 2.0);
        runtime::send(dot, "setHidden:", &[0]);
        set_frame(dot, Rect::new(middle - DOT_SIDE / 2.0, below, DOT_SIDE, DOT_SIDE));
        let (title, picture) = (get_id(tick, "title"), get_id(tick, "image"));
        if title == 0 && picture == 0 {
            continue;
        }
        let class = if title != 0 { "UILabel" } else { "UIImageView" };
        let note = kept_part(slider, NOTES[place], slider, class);
        runtime::send(note, "setHidden:", &[0]);
        let top = below + DOT_SIDE + 1.0;
        if runtime::is_kind_of(note, runtime::class_named("UILabel")) {
            let text = if title == 0 { string::hand_out("") } else { title };
            runtime::send(note, "setText:", &[text]);
            runtime::send(note, "setFont:", &[font(SYSTEM_FONT, 11.0)]);
            runtime::send(note, "setTextAlignment:", &[1]);
            let gray = runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]);
            runtime::send(note, "setTextColor:", &[gray]);
            set_frame(note, Rect::new(middle - 30.0, top, 60.0, 13.0));
        } else {
            runtime::send(note, "setImage:", &[picture]);
            set_frame(note, Rect::new(middle - 7.0, top, 14.0, 14.0));
        }
    }
    let point = get_id(slider, "neutralMark");
    let Some(neutral) = neutral(slider) else {
        if point != 0 {
            runtime::send(point, "setHidden:", &[1]);
        }
        return;
    };
    let point = kept_part(slider, "neutralMark", slider, "UIView");
    paint(point, color);
    round(point, 1.0);
    runtime::send(point, "setHidden:", &[0]);
    let middle = track.origin.y + track.size.height / 2.0;
    set_frame(point, Rect::new(middle_at(neutral) - 1.0, middle - 6.0, 2.0, 12.0));
}
