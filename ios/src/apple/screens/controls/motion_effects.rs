//! `UIMotionEffect`, its interpolating and group kinds, and the list of them each `UIView` keeps.
//!
//! Used by `super::register`. Uses `super::helpers`, `core_data::{collections, string}`,
//! `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the values for a viewer offset, and the view's list.
//!
//! The effects work out their values when asked, but tilting the device does not move views: they
//! stay where they are, as on an iPhone with Reduce Motion on.

use super::helpers::{copied, get_id, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIInterpolatingMotionEffectTypeTiltAlongVerticalAxis`.
const TILT_VERTICAL: isize = 1;

/// `UIOffset`: a viewer offset, each part from -1 to 1.
#[repr(C)]
#[derive(Clone, Copy)]
struct Offset {
    horizontal: f64,
    vertical: f64,
}

/// Registers the motion effect classes and `UIView`'s motion effect methods.
pub(super) fn register() {
    let effect = define_class("UIMotionEffect", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        effect,
        &[
            ("keyPathsAndRelativeValuesForViewerOffset:", no_values as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    let interpolating = define_class("UIInterpolatingMotionEffect", "UIMotionEffect", OBJECT_INSTANCE_SIZE);
    methods(
        interpolating,
        &[
            ("initWithKeyPath:type:", init_with_key_path as usize),
            ("keyPath", key_path as usize),
            ("type", tilt_type as usize),
            ("minimumRelativeValue", minimum as usize),
            ("setMinimumRelativeValue:", set_minimum as usize),
            ("maximumRelativeValue", maximum as usize),
            ("setMaximumRelativeValue:", set_maximum as usize),
            ("keyPathsAndRelativeValuesForViewerOffset:", interpolated as usize),
        ],
    );
    let group = define_class("UIMotionEffectGroup", "UIMotionEffect", OBJECT_INSTANCE_SIZE);
    methods(
        group,
        &[
            ("motionEffects", grouped as usize),
            ("setMotionEffects:", set_grouped as usize),
            ("keyPathsAndRelativeValuesForViewerOffset:", merged as usize),
        ],
    );
    methods(
        runtime::class_named("UIView"),
        &[
            ("addMotionEffect:", add as usize),
            ("removeMotionEffect:", remove as usize),
            ("motionEffects", view_effects as usize),
            ("setMotionEffects:", set_view_effects as usize),
        ],
    );
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

extern "C" fn no_values(_this: Id, _: Sel, _offset: Offset) -> Id {
    0
}

extern "C" fn init_with_key_path(this: Id, _: Sel, path: Id, tilt: isize) -> Id {
    property_set_object(this, "motionKeyPath", copied(path));
    property_set(this, "motionType", tilt as u64);
    this
}

extern "C" fn key_path(this: Id, _: Sel) -> Id {
    get_id(this, "motionKeyPath")
}

extern "C" fn tilt_type(this: Id, _: Sel) -> isize {
    property_get(this, "motionType").unwrap_or(0) as isize
}

extern "C" fn minimum(this: Id, _: Sel) -> Id {
    get_id(this, "motionMinimum")
}

extern "C" fn set_minimum(this: Id, _: Sel, value: Id) {
    property_set_object(this, "motionMinimum", value);
}

extern "C" fn maximum(this: Id, _: Sel) -> Id {
    get_id(this, "motionMaximum")
}

extern "C" fn set_maximum(this: Id, _: Sel, value: Id) {
    property_set_object(this, "motionMaximum", value);
}

fn double_of(number: Id) -> Option<f64> {
    let selector = runtime::sel("doubleValue");
    let implementation = runtime::imp_for(number, selector)?;
    let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(function(number, selector))
}

/// One number between the minimum and maximum; only numbers are interpolated, not `NSValue`s.
extern "C" fn interpolated(this: Id, _: Sel, offset: Offset) -> Id {
    let tilt = if tilt_type(this, 0) == TILT_VERTICAL {
        offset.vertical
    } else {
        offset.horizontal
    };
    let (low, high) = (minimum(this, 0), maximum(this, 0));
    let path = text_of(key_path(this, 0));
    let (Some(low), Some(high)) = (double_of(low), double_of(high)) else {
        return collections::dictionary_from(&[]);
    };
    let value = low + (high - low) * (tilt.clamp(-1.0, 1.0) + 1.0) / 2.0;
    collections::dictionary_from(&[(string::hand_out(&path), collections::number_float(value))])
}

extern "C" fn grouped(this: Id, _: Sel) -> Id {
    get_id(this, "groupedEffects")
}

extern "C" fn set_grouped(this: Id, _: Sel, list: Id) {
    let kept = collections::array_from(&collections::array_items(list));
    property_set_new(this, "groupedEffects", kept);
}

/// Every grouped effect's values in one dictionary.
extern "C" fn merged(this: Id, _: Sel, offset: Offset) -> Id {
    let mut pairs = Vec::new();
    for effect in collections::array_items(grouped(this, 0)) {
        let selector = runtime::sel("keyPathsAndRelativeValuesForViewerOffset:");
        if let Some(implementation) = runtime::imp_for(effect, selector) {
            let function: extern "C" fn(Id, Sel, Offset) -> Id = unsafe { std::mem::transmute(implementation) };
            pairs.extend(collections::dictionary_pairs(function(effect, selector, offset)));
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn view_effects(this: Id, _: Sel) -> Id {
    collections::array_from(&collections::array_items(get_id(this, "motionEffects")))
}

extern "C" fn set_view_effects(this: Id, _: Sel, list: Id) {
    let kept = collections::array_from(&collections::array_items(list));
    property_set_new(this, "motionEffects", kept);
}

extern "C" fn add(this: Id, _: Sel, effect: Id) {
    if effect == 0 {
        return;
    }
    let mut effects = collections::array_items(get_id(this, "motionEffects"));
    effects.push(effect);
    property_set_new(this, "motionEffects", collections::array_from(&effects));
}

extern "C" fn remove(this: Id, _: Sel, effect: Id) {
    let mut effects = collections::array_items(get_id(this, "motionEffects"));
    effects.retain(|&other| other != effect);
    property_set_new(this, "motionEffects", collections::array_from(&effects));
}
