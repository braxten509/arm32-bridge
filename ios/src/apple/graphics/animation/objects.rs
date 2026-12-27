//! `CAAnimation` and its property, keyframe, group, and transition subclasses.
//!
//! Covers `CAAnimation`, `CAPropertyAnimation`, `CABasicAnimation`, `CAKeyframeAnimation`,
//! `CAAnimationGroup`, and `CATransition`. Used by `super::register`, `super::{program, query,
//! running, timing}`, and tests. Uses sibling `super::super::layers`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Animation properties store numbers as `f64` bits via `number`/`set_number` and retain/copy objects
//! via `hold` so copying an animation duplicates every configured key cleanly.
//!
//! Main parts, in order: key tables and instance-size constant, property storage helpers and macros,
//! `register`, and Objective-C accessors, copying, `CAAction`, and KVC methods.

use super::super::layers::{self, Kind};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs::return_false_for_object;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// Keys holding objects that are retained and copied along with an animation.
const OBJECT_KEYS: &[&str] = &[
    "fillMode",
    "timingFunction",
    "keyPath",
    "fromValue",
    "toValue",
    "byValue",
    "values",
    "keyTimes",
    "timingFunctions",
    "calculationMode",
    "path",
    "animations",
    "type",
    "subtype",
    "rotationMode",
    "animationEvents",
    "animationDidStart",
    "animationDidStop",
];

/// Keys holding floating-point bit patterns (`f64::to_bits`) in the property store.
const NUMBER_KEYS: &[&str] = &[
    "duration",
    "beginTime",
    "speed",
    "timeOffset",
    "repeatCount",
    "repeatDuration",
    "autoreverses",
    "removedOnCompletion",
    "additive",
    "cumulative",
    "startProgress",
    "endProgress",
    "mass",
    "stiffness",
    "damping",
    "initialVelocity",
    "allowsOverdamping",
    "usesSceneTimeBase",
    "fadeInDuration",
    "fadeOutDuration",
    "startDelay",
    "appliedOnCompletion",
];

const ANIMATION_KEYS: &[(&str, Kind)] = &[
    ("duration", Kind::Double),
    ("beginTime", Kind::Double),
    ("speed", Kind::Float),
    ("timeOffset", Kind::Double),
    ("repeatCount", Kind::Float),
    ("repeatDuration", Kind::Double),
    ("autoreverses", Kind::Bool),
    ("removedOnCompletion", Kind::Bool),
    ("additive", Kind::Bool),
    ("cumulative", Kind::Bool),
    ("fillMode", Kind::Object),
    ("timingFunction", Kind::Object),
    ("delegate", Kind::Object),
    ("keyPath", Kind::Object),
    ("fromValue", Kind::Object),
    ("toValue", Kind::Object),
    ("byValue", Kind::Object),
    ("values", Kind::Object),
    ("keyTimes", Kind::Object),
    ("timingFunctions", Kind::Object),
    ("calculationMode", Kind::Object),
    ("animations", Kind::Object),
    ("type", Kind::Object),
    ("subtype", Kind::Object),
    ("mass", Kind::Double),
    ("stiffness", Kind::Double),
    ("damping", Kind::Double),
    ("initialVelocity", Kind::Double),
    ("allowsOverdamping", Kind::Bool),
    ("settlingDuration", Kind::Double),
    ("startProgress", Kind::Float),
    ("endProgress", Kind::Float),
];

macro_rules! double_property {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        pub(super) extern "C" fn $get(this: Id, _: Sel) -> f64 {
            number(this, $key, $default)
        }
        pub(super) extern "C" fn $set(this: Id, _: Sel, value: f64) {
            set_number(this, $key, value);
        }
    };
}

macro_rules! float_property {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        pub(super) extern "C" fn $get(this: Id, _: Sel) -> f32 {
            number(this, $key, $default) as f32
        }
        pub(super) extern "C" fn $set(this: Id, _: Sel, value: f32) {
            set_number(this, $key, value as f64);
        }
    };
}

macro_rules! bool_property {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        pub(super) extern "C" fn $get(this: Id, _: Sel) -> bool {
            number(this, $key, $default as u8 as f64) != 0.0
        }
        pub(super) extern "C" fn $set(this: Id, _: Sel, value: u8) {
            set_number(this, $key, (value != 0) as u8 as f64);
        }
    };
}

macro_rules! object_property {
    ($get:ident, $set:ident, $key:literal) => {
        pub(super) extern "C" fn $get(this: Id, _: Sel) -> Id {
            object(this, $key)
        }
        pub(super) extern "C" fn $set(this: Id, _: Sel, value: Id) {
            hold(this, $key, value);
        }
    };
}

/// Defines `CAAnimation` and all Core Animation subclasses in the Objective-C runtime.
pub(super) fn register() {
    let animation = define_class("CAAnimation", "NSObject", INSTANCE_SIZE);
    class_methods(
        animation,
        &[
            ("animation", anim_class_animation as usize),
            ("defaultValueForKey:", default_value_for_key as usize),
            ("needsDisplayForKey:", return_false_for_object as usize),
            ("shouldArchiveValueForKey:", anim_should_archive as usize),
        ],
    );
    methods(
        animation,
        &[
            ("delegate", anim_delegate as usize),
            ("setDelegate:", anim_set_delegate as usize),
            ("duration", anim_duration as usize),
            ("setDuration:", anim_set_duration as usize),
            ("beginTime", anim_begin as usize),
            ("setBeginTime:", anim_set_begin as usize),
            ("speed", anim_speed as usize),
            ("setSpeed:", anim_set_speed as usize),
            ("timeOffset", anim_offset as usize),
            ("setTimeOffset:", anim_set_offset as usize),
            ("repeatCount", anim_repeat_count as usize),
            ("setRepeatCount:", anim_set_repeat_count as usize),
            ("repeatDuration", anim_repeat_duration as usize),
            ("setRepeatDuration:", anim_set_repeat_duration as usize),
            ("autoreverses", anim_autoreverses as usize),
            ("setAutoreverses:", anim_set_autoreverses as usize),
            ("fillMode", anim_fill_mode as usize),
            ("setFillMode:", anim_set_fill_mode as usize),
            ("isRemovedOnCompletion", anim_removed as usize),
            ("setRemovedOnCompletion:", anim_set_removed as usize),
            ("timingFunction", anim_timing as usize),
            ("setTimingFunction:", anim_set_timing as usize),
            ("copyWithZone:", anim_copy as usize),
            ("runActionForKey:object:arguments:", anim_run_action as usize),
            ("valueForKey:", anim_value_for_key as usize),
            ("setValue:forKey:", anim_set_value_for_key as usize),
        ],
    );

    let property = define_class("CAPropertyAnimation", "CAAnimation", INSTANCE_SIZE);
    class_methods(property, &[("animationWithKeyPath:", anim_with_key_path as usize)]);
    methods(
        property,
        &[
            ("keyPath", anim_key_path as usize),
            ("setKeyPath:", anim_set_key_path as usize),
            ("isAdditive", anim_additive as usize),
            ("setAdditive:", anim_set_additive as usize),
            ("isCumulative", anim_cumulative as usize),
            ("setCumulative:", anim_set_cumulative as usize),
        ],
    );

    let basic = define_class("CABasicAnimation", "CAPropertyAnimation", INSTANCE_SIZE);
    methods(
        basic,
        &[
            ("fromValue", anim_from as usize),
            ("setFromValue:", anim_set_from as usize),
            ("toValue", anim_to as usize),
            ("setToValue:", anim_set_to as usize),
            ("byValue", anim_by as usize),
            ("setByValue:", anim_set_by as usize),
        ],
    );

    let keyframe = define_class("CAKeyframeAnimation", "CAPropertyAnimation", INSTANCE_SIZE);
    methods(
        keyframe,
        &[
            ("values", anim_values as usize),
            ("setValues:", anim_set_values as usize),
            ("keyTimes", anim_key_times as usize),
            ("setKeyTimes:", anim_set_key_times as usize),
            ("timingFunctions", anim_timings as usize),
            ("setTimingFunctions:", anim_set_timings as usize),
            ("calculationMode", anim_calculation_mode as usize),
            ("setCalculationMode:", anim_set_calculation_mode as usize),
            ("path", anim_path as usize),
            ("setPath:", anim_set_path as usize),
            ("rotationMode", anim_rotation_mode as usize),
            ("setRotationMode:", anim_set_rotation_mode as usize),
        ],
    );

    let group = define_class("CAAnimationGroup", "CAAnimation", INSTANCE_SIZE);
    methods(
        group,
        &[
            ("animations", anim_animations as usize),
            ("setAnimations:", anim_set_animations as usize),
        ],
    );

    let transition = define_class("CATransition", "CAAnimation", INSTANCE_SIZE);
    methods(
        transition,
        &[
            ("type", transition_type as usize),
            ("setType:", transition_set_type as usize),
            ("subtype", anim_subtype as usize),
            ("setSubtype:", anim_set_subtype as usize),
            ("startProgress", anim_start_progress as usize),
            ("setStartProgress:", anim_set_start_progress as usize),
            ("endProgress", anim_end_progress as usize),
            ("setEndProgress:", anim_set_end_progress as usize),
        ],
    );
}

pub(crate) fn number(target: Id, key: &'static str, default: f64) -> f64 {
    property_get(target, key).map(f64::from_bits).unwrap_or(default)
}

pub(crate) fn set_number(target: Id, key: &'static str, value: f64) {
    property_set(target, key, value.to_bits());
}

pub(crate) fn object(animation: Id, key: &'static str) -> Id {
    property_get(animation, key).unwrap_or(0) as Id
}

/// Stores an object property on `animation`, copying strings and arrays to match Core Animation.
pub(crate) fn hold(animation: Id, key: &'static str, value: Id) {
    let copied = matches!(
        key,
        "fillMode"
            | "keyPath"
            | "calculationMode"
            | "type"
            | "subtype"
            | "rotationMode"
            | "values"
            | "keyTimes"
            | "timingFunctions"
            | "animations"
    );
    let stored = if value != 0 && copied {
        runtime::send(value, "copy", &[])
    } else {
        value
    };
    property_set_object(animation, key, stored);
    if value != 0 && copied {
        counted::release_new_copy(value, stored);
    }
}

pub(super) fn is_group(animation: Id) -> bool {
    let class = runtime::class_named("CAAnimationGroup");
    let runtime_table = lock();
    runtime_table.is_subclass(runtime_table.class_of(animation), class)
}

double_property!(anim_duration, anim_set_duration, "duration", 0.0);
double_property!(anim_begin, anim_set_begin, "beginTime", 0.0);
float_property!(anim_speed, anim_set_speed, "speed", 1.0);
double_property!(anim_offset, anim_set_offset, "timeOffset", 0.0);
float_property!(anim_repeat_count, anim_set_repeat_count, "repeatCount", 0.0);
double_property!(anim_repeat_duration, anim_set_repeat_duration, "repeatDuration", 0.0);
bool_property!(anim_autoreverses, anim_set_autoreverses, "autoreverses", false);
bool_property!(anim_removed, anim_set_removed, "removedOnCompletion", true);
bool_property!(anim_additive, anim_set_additive, "additive", false);
bool_property!(anim_cumulative, anim_set_cumulative, "cumulative", false);
float_property!(anim_start_progress, anim_set_start_progress, "startProgress", 0.0);
float_property!(anim_end_progress, anim_set_end_progress, "endProgress", 1.0);
object_property!(anim_timing, anim_set_timing, "timingFunction");
object_property!(anim_key_path, anim_set_key_path, "keyPath");
object_property!(anim_from, anim_set_from, "fromValue");
object_property!(anim_to, anim_set_to, "toValue");
object_property!(anim_by, anim_set_by, "byValue");
object_property!(anim_values, anim_set_values, "values");
object_property!(anim_key_times, anim_set_key_times, "keyTimes");
object_property!(anim_timings, anim_set_timings, "timingFunctions");
object_property!(anim_path, anim_set_path, "path");
object_property!(anim_animations, anim_set_animations, "animations");
object_property!(anim_subtype, anim_set_subtype, "subtype");
object_property!(anim_rotation_mode, anim_set_rotation_mode, "rotationMode");

pub(super) extern "C" fn anim_fill_mode(this: Id, _: Sel) -> Id {
    match object(this, "fillMode") {
        0 => string::make("removed"),
        mode => mode,
    }
}

pub(super) extern "C" fn anim_set_fill_mode(this: Id, _: Sel, value: Id) {
    hold(this, "fillMode", value);
}

pub(super) extern "C" fn anim_calculation_mode(this: Id, _: Sel) -> Id {
    match object(this, "calculationMode") {
        0 => string::make("linear"),
        mode => mode,
    }
}

pub(super) extern "C" fn anim_set_calculation_mode(this: Id, _: Sel, value: Id) {
    hold(this, "calculationMode", value);
}

extern "C" fn transition_type(this: Id, _: Sel) -> Id {
    match object(this, "type") {
        0 => string::make("fade"),
        kind => kind,
    }
}

extern "C" fn transition_set_type(this: Id, _: Sel, value: Id) {
    hold(this, "type", value);
}

/// Returns the animation's delegate (retained strongly by `CAAnimation`, unlike most delegates).
extern "C" fn anim_delegate(this: Id, _: Sel) -> Id {
    object(this, "delegate")
}

pub(super) extern "C" fn anim_set_delegate(this: Id, _: Sel, delegate: Id) {
    let previous = object(this, "delegate");
    if previous == delegate {
        return;
    }
    if delegate != 0 {
        runtime::send(delegate, "retain", &[]);
    }
    property_set(this, "delegate", delegate as u64);
    if previous != 0 {
        runtime::send(previous, "release", &[]);
    }
}

pub(super) extern "C" fn anim_class_animation(class: Class, _: Sel) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

pub(super) extern "C" fn anim_with_key_path(class: Class, _: Sel, path: Id) -> Id {
    let animation = anim_class_animation(class, 0);
    hold(animation, "keyPath", path);
    animation
}

/// Copies every animation property, retains the delegate, and clones arbitrary KVC entries.
fn copy_animation(this: Id) -> Id {
    // Look up the class first because `alloc_instance` also acquires the runtime lock.
    let class = lock().class_of(this);
    let copy = runtime::alloc_instance(class);
    for &key in OBJECT_KEYS {
        if let Some(value) = property_get(this, key) {
            property_set_object(copy, key, value as Id);
        }
    }
    for &key in NUMBER_KEYS {
        if let Some(value) = property_get(this, key) {
            property_set(copy, key, value);
        }
    }
    anim_set_delegate(copy, 0, object(this, "delegate"));
    let store = object(this, "kvcValues");
    if store != 0 {
        property_set(copy, "kvcValues", runtime::send(store, "mutableCopy", &[]) as u64);
    }
    copy
}

extern "C" fn anim_copy(this: Id, _: Sel, _zone: usize) -> Id {
    copy_animation(this)
}

/// `CAAction`: adds this animation to `target` for `key`.
extern "C" fn anim_run_action(this: Id, _: Sel, key: Id, target: Id, _arguments: Id) {
    if target != 0 && runtime::responds(target, "addAnimation:forKey:") {
        runtime::send(target, "addAnimation:forKey:", &[this, key]);
    }
}

extern "C" fn anim_should_archive(_class: Class, _selector: Sel, _key: Id) -> bool {
    true
}

extern "C" fn default_value_for_key(_class: Class, _selector: Sel, _key: Id) -> Id {
    0
}

pub(super) extern "C" fn anim_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    layers::kvc_get(this, key, ANIMATION_KEYS)
}

pub(super) extern "C" fn anim_set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    layers::kvc_set(this, value, key, ANIMATION_KEYS)
}
