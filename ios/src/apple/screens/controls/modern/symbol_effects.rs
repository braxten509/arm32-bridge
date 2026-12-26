//! Movements of symbols as objects: `NSSymbolEffect` and its kinds, their options, and content transitions.
//!
//! Used by `super::register`, and by `super::symbol_motion`, which moves the pictures.
//! Uses `shared::properties`; a movement is its kind, a direction, and a few marks.
//!
//! Main parts, in order: kinds and marks, `register`, making and changing movements, options, saving.

use crate::apple::core_data::numbers::{decode_double, encode_double};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;

// The kinds, by the numbers Apple saves; drawing on and off came later and have ours.
pub(super) const VARIABLE_COLOR: u64 = 1;
pub(super) const PULSE: u64 = 2;
pub(super) const BOUNCE: u64 = 3;
pub(super) const SCALE: u64 = 4;
pub(super) const APPEAR: u64 = 5;
pub(super) const DISAPPEAR: u64 = 6;
pub(super) const REPLACE: u64 = 7;
pub(super) const AUTOMATIC: u64 = 8;
pub(super) const WIGGLE: u64 = 9;
pub(super) const ROTATE: u64 = 10;
pub(super) const MAGIC: u64 = 11;
pub(super) const BREATHE: u64 = 12;
pub(super) const DRAW_ON: u64 = 13;
pub(super) const DRAW_OFF: u64 = 14;

const KIND: &str = "_effectType";
const MAKER: &str = "maker";
const MARKS: &str = "marks";
const ANGLE: &str = "angle";
const FALLBACK: &str = "fallback";
const EFFECT: &str = "NSSymbolEffect";
const TRANSITION: &str = "NSSymbolContentTransition";
const OPTIONS: &str = "NSSymbolEffectOptions";
const BEHAVIOR: &str = "NSSymbolEffectOptionsRepeatBehavior";

/// Every kind: its class, the class above it, its number, and how it is made.
const KINDS: &[(&str, &str, u64, &[&str])] = &[
    ("NSSymbolPulseEffect", EFFECT, PULSE, &["effect"]),
    (
        "NSSymbolBounceEffect",
        EFFECT,
        BOUNCE,
        &["effect", "bounceUpEffect", "bounceDownEffect"],
    ),
    ("NSSymbolVariableColorEffect", EFFECT, VARIABLE_COLOR, &["effect"]),
    (
        "NSSymbolScaleEffect",
        EFFECT,
        SCALE,
        &["effect", "scaleUpEffect", "scaleDownEffect"],
    ),
    (
        "NSSymbolAppearEffect",
        EFFECT,
        APPEAR,
        &["effect", "appearUpEffect", "appearDownEffect"],
    ),
    (
        "NSSymbolDisappearEffect",
        EFFECT,
        DISAPPEAR,
        &["effect", "disappearUpEffect", "disappearDownEffect"],
    ),
    (
        "NSSymbolWiggleEffect",
        EFFECT,
        WIGGLE,
        &[
            "effect",
            "wiggleClockwiseEffect",
            "wiggleCounterClockwiseEffect",
            "wiggleLeftEffect",
            "wiggleRightEffect",
            "wiggleUpEffect",
            "wiggleDownEffect",
            "wiggleForwardEffect",
            "wiggleBackwardEffect",
        ],
    ),
    (
        "NSSymbolRotateEffect",
        EFFECT,
        ROTATE,
        &["effect", "rotateClockwiseEffect", "rotateCounterClockwiseEffect"],
    ),
    (
        "NSSymbolBreatheEffect",
        EFFECT,
        BREATHE,
        &["effect", "breathePulseEffect", "breathePlainEffect"],
    ),
    ("NSSymbolDrawOnEffect", EFFECT, DRAW_ON, &["effect"]),
    ("NSSymbolDrawOffEffect", EFFECT, DRAW_OFF, &["effect"]),
    (
        "NSSymbolReplaceContentTransition",
        TRANSITION,
        REPLACE,
        &[
            "transition",
            "replaceDownUpTransition",
            "replaceUpUpTransition",
            "replaceOffUpTransition",
        ],
    ),
    ("NSSymbolMagicReplaceContentTransition", TRANSITION, MAGIC, &[]),
    (
        "NSSymbolAutomaticContentTransition",
        TRANSITION,
        AUTOMATIC,
        &["transition"],
    ),
];

/// Marks a movement can carry: the call that sets one, its bit, and the bit it takes away.
const MARKERS: [(&str, u64, u64); 13] = [
    ("effectWithByLayer", 1, 2 | 4),
    ("transitionWithByLayer", 1, 2 | 4),
    ("effectWithWholeSymbol", 2, 1 | 4),
    ("transitionWithWholeSymbol", 2, 1 | 4),
    ("effectWithIndividually", 4, 1 | 2),
    ("effectWithIterative", 8, 16),
    ("effectWithCumulative", 16, 8),
    ("effectWithReversing", REVERSING, 64),
    ("effectWithNonReversing", 64, REVERSING),
    ("effectWithHideInactiveLayers", HIDING, 256),
    ("effectWithDimInactiveLayers", 256, HIDING),
    ("effectWithReversed", 512, 1024),
    ("effectWithNonReversed", 1024, 512),
];
pub(super) const REVERSING: u64 = 32;
pub(super) const HIDING: u64 = 128;

pub(super) fn register() {
    for (name, setup) in [
        (EFFECT, init_with_coder as usize),
        (TRANSITION, init_with_coder as usize),
        (OPTIONS, options_with_coder as usize),
        (BEHAVIOR, options_with_coder as usize),
    ] {
        let class = define_class(name, "NSObject", OBJECT_SIZE);
        class_methods(class, &[("supportsSecureCoding", yes as usize)]);
        methods(class, &[("initWithCoder:", setup), ("copyWithZone:", copy as usize)]);
    }
    for name in [EFFECT, TRANSITION] {
        methods(
            runtime::class_named(name),
            &[("encodeWithCoder:", encode_movement as usize)],
        );
    }
    for (name, parent, _, makers) in KINDS {
        let class = define_class(name, parent, OBJECT_SIZE);
        for maker in *makers {
            class_methods(class, &[(maker, make as usize)]);
        }
    }
    register_markers();
    class_methods(
        runtime::class_named("NSSymbolWiggleEffect"),
        &[("wiggleCustomAngleEffect:", make_with_angle as usize)],
    );
    class_methods(
        runtime::class_named("NSSymbolReplaceContentTransition"),
        &[("magicTransitionWithFallback:", make_magic as usize)],
    );
    register_options();
}

/// Which marks each kind can carry.
fn register_markers() {
    let layers = ["effectWithByLayer", "effectWithWholeSymbol"];
    let turned = ["effectWithReversed", "effectWithNonReversed"];
    for (name, parent, kind, _) in KINDS {
        let calls: Vec<&str> = match *kind {
            VARIABLE_COLOR => MARKERS[5..11].iter().map(|marker| marker.0).collect(),
            DRAW_ON => [&layers[..], &["effectWithIndividually"]].concat(),
            DRAW_OFF => [&layers[..], &["effectWithIndividually"], &turned[..]].concat(),
            REPLACE => vec!["transitionWithByLayer", "transitionWithWholeSymbol"],
            _ if *parent == EFFECT => layers.to_vec(),
            _ => Vec::new(),
        };
        for call in calls {
            methods(runtime::class_named(name), &[(call, marked as usize)]);
        }
    }
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

// ----- Movements -----

fn kind_of_class(class: Class) -> u64 {
    let name = lock().class_name(class);
    KINDS.iter().find(|kind| kind.0 == name).map_or(0, |kind| kind.2)
}

/// The number of a movement's kind; 0 for no movement.
pub(super) fn kind_of(movement: Id) -> u64 {
    if movement == 0 {
        return 0;
    }
    let class = lock().class_of(movement);
    kind_of_class(class)
}

/// The place, in its kind's list, of the call that made a movement; the first is the plain one.
pub(super) fn direction_of(movement: Id) -> u64 {
    property_get(movement, MAKER).unwrap_or(0)
}

pub(super) fn has_mark(movement: Id, mark: u64) -> bool {
    property_get(movement, MARKS).unwrap_or(0) & mark != 0
}

/// The direction of a wiggle in degrees, if the program gave its own.
pub(super) fn angle_of(movement: Id) -> Option<f64> {
    property_get(movement, ANGLE).map(f64::from_bits)
}

/// The transition used where two pictures share no parts.
pub(super) fn fallback_of(movement: Id) -> Id {
    property_get(movement, FALLBACK).unwrap_or(0) as Id
}

extern "C" fn make(class: Class, selector: Sel) -> Id {
    let kind = kind_of_class(class);
    let object = runtime::alloc_instance(class);
    let name = lock().sel_name(selector);
    let makers = KINDS
        .iter()
        .find(|entry| entry.2 == kind)
        .map_or(&[][..], |entry| entry.3);
    let place = makers.iter().position(|maker| *maker == name).unwrap_or(0);
    property_set(object, MAKER, place as u64);
    counted::autorelease(object)
}

extern "C" fn make_with_angle(class: Class, selector: Sel, degrees: f64) -> Id {
    let object = make(class, selector);
    property_set(object, ANGLE, degrees.to_bits());
    object
}

extern "C" fn make_magic(_: Class, _: Sel, fallback: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSSymbolMagicReplaceContentTransition"));
    property_set_object(object, FALLBACK, fallback);
    counted::autorelease(object)
}

/// Copies every property, held objects too.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = lock().class_of(this);
    let copy = runtime::alloc_instance(class);
    for key in [MAKER, MARKS, ANGLE, REPEATS, COUNT, DELAY, SPEED, CONTINUOUS] {
        if let Some(value) = property_get(this, key) {
            property_set(copy, key, value);
        }
    }
    property_set_object(copy, FALLBACK, fallback_of(this));
    copy
}

extern "C" fn marked(this: Id, selector: Sel) -> Id {
    let name = lock().sel_name(selector);
    let changed = counted::autorelease(copy(this, 0, 0));
    if let Some((_, mark, against)) = MARKERS.iter().find(|marker| marker.0 == name) {
        let marks = property_get(this, MARKS).unwrap_or(0);
        property_set(changed, MARKS, marks & !against | mark);
    }
    changed
}

// ----- Options -----

const REPEATS: &str = "_repeatBehavior";
const COUNT: &str = "_repeatCount";
const DELAY: &str = "_repeatDelay";
const SPEED: &str = "_speed";
const CONTINUOUS: &str = "_prefersContinuous";
/// How often: as the movement likes, for ever, or a number of times.
pub(super) const FOR_EVER: u64 = 1;
pub(super) const COUNTED: u64 = 2;

/// What options say, in numbers.
pub(super) struct Pace {
    pub(super) repeats: u64,
    pub(super) count: f64,
    pub(super) delay: f64,
    pub(super) speed: f64,
}

/// The pace options ask for; without options, or with a speed of nothing, the usual one.
pub(super) fn pace_of(options: Id) -> Pace {
    let whole = |key| match options {
        0 => None,
        options => property_get(options, key),
    };
    let real = |key| whole(key).map(f64::from_bits);
    Pace {
        repeats: whole(REPEATS).unwrap_or(0),
        count: whole(COUNT).map_or(1.0, |count| (count as i64).max(1) as f64),
        delay: real(DELAY).unwrap_or(0.0).max(0.0),
        speed: real(SPEED).filter(|speed| *speed > 0.0).unwrap_or(1.0),
    }
}

fn register_options() {
    let behavior = runtime::class_named(BEHAVIOR);
    class_methods(
        behavior,
        &[
            ("behaviorPeriodic", periodic as usize),
            ("behaviorPeriodicWithCount:", periodic_with_count as usize),
            ("behaviorPeriodicWithDelay:", periodic_with_delay as usize),
            ("behaviorPeriodicWithCount:delay:", periodic_with_both as usize),
            ("behaviorContinuous", continuous as usize),
        ],
    );
    let options = runtime::class_named(OPTIONS);
    let calls = [
        ("optionsWithRepeating", repeating as usize),
        ("optionsWithNonRepeating", not_repeating as usize),
        ("optionsWithRepeatCount:", repeating_count as usize),
        ("optionsWithSpeed:", with_speed as usize),
        ("optionsWithRepeatBehavior:", with_behavior as usize),
    ];
    class_methods(options, &[("options", plain_options as usize)]);
    class_methods(options, &calls);
    methods(options, &calls);
    for class in [behavior, options] {
        methods(class, &[("encodeWithCoder:", encode_options as usize)]);
    }
}

fn behavior(repeats: u64, count: i64, delay: Option<f64>, is_continuous: bool) -> Id {
    let made = counted::autorelease(runtime::alloc_instance(runtime::class_named(BEHAVIOR)));
    set_repeats(made, repeats, count);
    property_set(made, CONTINUOUS, u64::from(is_continuous));
    if let Some(delay) = delay {
        property_set(made, DELAY, delay.to_bits());
    }
    made
}

fn set_repeats(object: Id, repeats: u64, count: i64) {
    property_set(object, REPEATS, repeats);
    property_set(object, COUNT, count as u64);
}

extern "C" fn periodic(_: Class, _: Sel) -> Id {
    behavior(FOR_EVER, 1, None, false)
}

extern "C" fn periodic_with_count(_: Class, _: Sel, count: i64) -> Id {
    behavior(COUNTED, count, None, false)
}

extern "C" fn periodic_with_delay(_: Class, _: Sel, delay: f64) -> Id {
    behavior(FOR_EVER, 1, Some(delay), false)
}

extern "C" fn periodic_with_both(_: Class, _: Sel, count: i64, delay: f64) -> Id {
    behavior(COUNTED, count, Some(delay), false)
}

extern "C" fn continuous(_: Class, _: Sel) -> Id {
    behavior(FOR_EVER, 1, None, true)
}

extern "C" fn plain_options(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

/// New options: plain ones when the class is asked, or a copy of the options that are asked.
fn changed(from: Id) -> Id {
    if from == runtime::class_named(OPTIONS) {
        plain_options(from, 0)
    } else {
        counted::autorelease(copy(from, 0, 0))
    }
}

extern "C" fn repeating(this: Id, _: Sel) -> Id {
    let options = changed(this);
    set_repeats(options, FOR_EVER, 1);
    options
}

extern "C" fn not_repeating(this: Id, _: Sel) -> Id {
    let options = changed(this);
    set_repeats(options, COUNTED, 1);
    options
}

extern "C" fn repeating_count(this: Id, _: Sel, count: i64) -> Id {
    let options = changed(this);
    set_repeats(options, COUNTED, count);
    options
}

extern "C" fn with_speed(this: Id, _: Sel, speed: f64) -> Id {
    let options = changed(this);
    property_set(options, SPEED, speed.to_bits());
    options
}

extern "C" fn with_behavior(this: Id, _: Sel, behavior: Id) -> Id {
    let options = changed(this);
    if behavior != 0 {
        for key in [REPEATS, COUNT, DELAY, CONTINUOUS] {
            if let Some(value) = property_get(behavior, key) {
                property_set(options, key, value);
            }
        }
    }
    options
}

// ----- Saving -----

/// Apple keeps only the kind of a movement.
extern "C" fn encode_movement(this: Id, _: Sel, coder: Id) {
    let arguments = [kind_of(this) as usize, string::hand_out(KIND)];
    runtime::send(coder, "encodeInteger:forKey:", &arguments);
}

extern "C" fn init_with_coder(this: Id, _: Sel, _coder: Id) -> Id {
    this
}

extern "C" fn encode_options(this: Id, _: Sel, coder: Id) {
    let whole = |key, usual| property_get(this, key).unwrap_or(usual) as usize;
    let is_continuous = [whole(CONTINUOUS, 0), string::hand_out(CONTINUOUS)];
    runtime::send(coder, "encodeBool:forKey:", &is_continuous);
    for (key, usual) in [(REPEATS, 0), (COUNT, 1)] {
        let arguments = [whole(key, usual), string::hand_out(key)];
        runtime::send(coder, "encodeInteger:forKey:", &arguments);
    }
    let real = |key| property_get(this, key).map_or(0, |bits| number(f64::from_bits(bits)));
    let delay = [real(DELAY), string::hand_out(DELAY)];
    runtime::send(coder, "encodeObject:forKey:", &delay);
    if runtime::is_kind_of(this, runtime::class_named(OPTIONS)) {
        let speed = property_get(this, SPEED).map_or(1.0, f64::from_bits);
        encode_double(coder, speed, SPEED);
    }
}

fn number(value: f64) -> Id {
    counted::autorelease(collections::number_float(value))
}

extern "C" fn options_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    for key in [REPEATS, COUNT, CONTINUOUS] {
        let value = runtime::send(coder, "decodeIntegerForKey:", &[string::hand_out(key)]);
        property_set(this, key, value as u64);
    }
    let arguments = [runtime::class_named("NSNumber"), string::hand_out(DELAY)];
    let delay = runtime::send(coder, "decodeObjectOfClass:forKey:", &arguments);
    if delay != 0 {
        property_set(this, DELAY, collections::number_as_f64(delay).to_bits());
    }
    if runtime::is_kind_of(this, runtime::class_named(OPTIONS)) {
        property_set(this, SPEED, decode_double(coder, SPEED).to_bits());
    }
    this
}
