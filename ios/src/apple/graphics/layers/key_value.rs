//! Core Animation key-value coding (`valueForKey:` / `setValue:forKey:`) and `NSValue` struct helpers.
//!
//! Used by `super::register`, `super::subclasses`, `graphics::animation`, and `crate::apple::screens::controls`.
//! Uses `super::super::geometry`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `LAYER_KEYS` table, `Kind` enum, crate-internal KVC and struct boxing
//! helpers (`send_struct`, `boxed`, `unboxed`, `number_value`, `kvc_get`, `kvc_set`), `register`,
//! selector lookup helpers, and `CALayer` KVC Objective-C methods.

use super::super::geometry::{Point, Rect, Size, Transform3D};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const LAYER_KEYS: &[(&str, Kind)] = &[
    ("bounds", Kind::Rect),
    ("frame", Kind::Rect),
    ("position", Kind::Point),
    ("anchorPoint", Kind::Point),
    ("zPosition", Kind::Double),
    ("opacity", Kind::Float),
    ("hidden", Kind::Bool),
    ("masksToBounds", Kind::Bool),
    ("cornerRadius", Kind::Double),
    ("borderWidth", Kind::Double),
    ("borderColor", Kind::Object),
    ("backgroundColor", Kind::Object),
    ("shadowOpacity", Kind::Float),
    ("shadowRadius", Kind::Double),
    ("shadowOffset", Kind::Size),
    ("shadowColor", Kind::Object),
    ("shouldRasterize", Kind::Bool),
    ("rasterizationScale", Kind::Double),
    ("contents", Kind::Object),
    ("mask", Kind::Object),
    ("name", Kind::Object),
    ("delegate", Kind::Object),
    ("speed", Kind::Float),
    ("timeOffset", Kind::Double),
    ("beginTime", Kind::Double),
    ("startPoint", Kind::Point),
    ("endPoint", Kind::Point),
    ("colors", Kind::Object),
    ("locations", Kind::Object),
    ("instanceCount", Kind::Integer),
    ("instanceDelay", Kind::Double),
    ("fillColor", Kind::Object),
    ("strokeColor", Kind::Object),
    ("lineWidth", Kind::Double),
    ("strokeStart", Kind::Double),
    ("strokeEnd", Kind::Double),
    ("lineDashPhase", Kind::Double),
    ("string", Kind::Object),
    ("fontSize", Kind::Double),
    ("foregroundColor", Kind::Object),
    ("transform", Kind::Transform),
    ("sublayerTransform", Kind::Transform),
    ("sublayers", Kind::Object),
    ("superlayer", Kind::Object),
    ("anchorPointZ", Kind::Double),
    ("doubleSided", Kind::Bool),
    ("opaque", Kind::Bool),
    ("geometryFlipped", Kind::Bool),
    ("contentsScale", Kind::Double),
    ("contentsRect", Kind::Rect),
    ("contentsCenter", Kind::Rect),
    ("contentsGravity", Kind::Object),
    ("magnificationFilter", Kind::Object),
    ("minificationFilter", Kind::Object),
    ("edgeAntialiasingMask", Kind::Word),
    ("maskedCorners", Kind::Integer),
    ("cornerCurve", Kind::Object),
    ("allowsEdgeAntialiasing", Kind::Bool),
    ("allowsGroupOpacity", Kind::Bool),
    ("duration", Kind::Double),
    ("repeatDuration", Kind::Double),
    ("repeatCount", Kind::Float),
    ("autoreverses", Kind::Bool),
    ("fillMode", Kind::Object),
    ("actions", Kind::Object),
    ("style", Kind::Object),
];

/// Storage type of a Core Animation property key for `valueForKey:` and `setValue:forKey:`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind {
    Object,
    Double,
    Float,
    Bool,
    Integer,
    /// A whole number of 32 bits without a sign.
    Word,
    Point,
    Size,
    Rect,
    Transform,
}

/// Sends a one-argument struct message to `object`, doing nothing if it does not respond.
pub(crate) fn send_struct<Value: Copy>(object: Id, name: &str, value: Value) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(object, selector) {
        let method: extern "C" fn(Id, Sel, Value) = unsafe { std::mem::transmute(implementation) };
        method(object, selector, value);
    }
}

/// Boxes a C struct into an `NSValue` via class factory selector `name`, returning `0` if unsupported.
pub(crate) fn boxed<Value: Copy>(name: &str, value: Value) -> Id {
    let class = runtime::class_named("NSValue");
    let selector = runtime::sel(name);
    match runtime::imp_for(class, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Class, Sel, Value) -> Id = unsafe { std::mem::transmute(implementation) };
            method(class, selector, value)
        }
        None => 0,
    }
}

/// Unboxes a C struct from an `NSValue` via getter selector `name`, returning `None` if absent.
pub(crate) fn unboxed<Value: Copy>(value: Id, name: &str) -> Option<Value> {
    if value == 0 {
        return None;
    }
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(value, selector)?;
    let method: extern "C" fn(Id, Sel) -> Value = unsafe { std::mem::transmute(implementation) };
    Some(method(value, selector))
}

/// Reads an `NSNumber`'s `f64` value, or returns `0.0` for non-number objects.
pub(crate) fn number_value(value: Id) -> f64 {
    if collections::is_number(value) {
        collections::number_as_f64(value)
    } else {
        0.0
    }
}

/// Implements `valueForKey:` on Core Animation objects using known typed getters or an arbitrary key store.
pub(crate) fn kvc_get(object: Id, key: Id, keys: &[(&str, Kind)]) -> Id {
    let name = string::get(key);
    let Some(&(_, kind)) = keys.iter().find(|(known_key, _)| *known_key == name) else {
        let store = property_get(object, "kvcValues").unwrap_or(0) as Id;
        return if store == 0 {
            0
        } else {
            collections::dictionary_get(store, key)
        };
    };
    let Some(selector) = getter(object, &name) else {
        return 0;
    };
    let implementation = runtime::imp_for(object, selector).unwrap();
    unsafe {
        match kind {
            Kind::Object => {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Id>(implementation)(object, selector)
            }
            Kind::Double => collections::number_float(std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> f64>(
                implementation,
            )(object, selector)),
            Kind::Float => collections::number_float(std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> f32>(
                implementation,
            )(object, selector) as f64),
            Kind::Bool => collections::number_bool(std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> bool>(
                implementation,
            )(object, selector)),
            Kind::Word => collections::number_int(i64::from(
                std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> u32>(implementation)(object, selector),
            )),
            Kind::Integer => collections::number_int(std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> isize>(
                implementation,
            )(object, selector) as i64),
            Kind::Point => boxed(
                "valueWithCGPoint:",
                std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Point>(implementation)(object, selector),
            ),
            Kind::Size => boxed(
                "valueWithCGSize:",
                std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Size>(implementation)(object, selector),
            ),
            Kind::Rect => boxed(
                "valueWithCGRect:",
                std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Rect>(implementation)(object, selector),
            ),
            Kind::Transform => boxed(
                "valueWithCATransform3D:",
                std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Transform3D>(implementation)(object, selector),
            ),
        }
    }
}

/// Implements `setValue:forKey:` on Core Animation objects using known typed setters or an arbitrary key store.
pub(crate) fn kvc_set(object: Id, value: Id, key: Id, keys: &[(&str, Kind)]) {
    let name = string::get(key);
    let known = keys
        .iter()
        .find(|(known_key, _)| *known_key == name)
        .map(|&(_, kind)| kind);
    if let (Some(kind), Some(selector)) = (known, setter(object, &name)) {
        let implementation = runtime::imp_for(object, selector).unwrap();
        unsafe {
            match kind {
                Kind::Object => {
                    std::mem::transmute::<usize, extern "C" fn(Id, Sel, Id)>(implementation)(object, selector, value)
                }
                Kind::Double => std::mem::transmute::<usize, extern "C" fn(Id, Sel, f64)>(implementation)(
                    object,
                    selector,
                    number_value(value),
                ),
                Kind::Float => std::mem::transmute::<usize, extern "C" fn(Id, Sel, f32)>(implementation)(
                    object,
                    selector,
                    number_value(value) as f32,
                ),
                Kind::Bool => std::mem::transmute::<usize, extern "C" fn(Id, Sel, u8)>(implementation)(
                    object,
                    selector,
                    (number_value(value) != 0.0) as u8,
                ),
                Kind::Word => std::mem::transmute::<usize, extern "C" fn(Id, Sel, u32)>(implementation)(
                    object,
                    selector,
                    number_value(value) as u32,
                ),
                Kind::Integer => std::mem::transmute::<usize, extern "C" fn(Id, Sel, isize)>(implementation)(
                    object,
                    selector,
                    number_value(value) as isize,
                ),
                Kind::Point => {
                    if let Some(point) = unboxed::<Point>(value, "CGPointValue") {
                        std::mem::transmute::<usize, extern "C" fn(Id, Sel, Point)>(implementation)(
                            object, selector, point,
                        )
                    }
                }
                Kind::Size => {
                    if let Some(size) = unboxed::<Size>(value, "CGSizeValue") {
                        std::mem::transmute::<usize, extern "C" fn(Id, Sel, Size)>(implementation)(
                            object, selector, size,
                        )
                    }
                }
                Kind::Rect => {
                    if let Some(rect) = unboxed::<Rect>(value, "CGRectValue") {
                        std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect)>(implementation)(
                            object, selector, rect,
                        )
                    }
                }
                Kind::Transform => {
                    if let Some(transform) = unboxed::<Transform3D>(value, "CATransform3DValue") {
                        std::mem::transmute::<usize, extern "C" fn(Id, Sel, Transform3D)>(implementation)(
                            object, selector, transform,
                        )
                    }
                }
            }
        }
        return;
    }
    let mut store = property_get(object, "kvcValues").unwrap_or(0) as Id;
    if store == 0 {
        store = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
        property_set(object, "kvcValues", store as u64);
    }
    if value == 0 {
        runtime::send(store, "removeObjectForKey:", &[key]);
    } else {
        runtime::send(store, "setObject:forKey:", &[value, key]);
    }
}

/// Registers `CALayer`'s `valueForKey:` and `setValue:forKey:` Objective-C methods.
pub(super) fn register(layer: Class) {
    methods(
        layer,
        &[
            ("valueForKey:", layer_value_for_key as usize),
            ("setValue:forKey:", layer_set_value_for_key as usize),
        ],
    );
}

/// Finds a getter selector for `key`, checking both `key` and `isKey`.
fn getter(object: Id, key: &str) -> Option<Sel> {
    let mut chars = key.chars();
    let capital = chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default();
    [key.to_string(), format!("is{capital}")]
        .into_iter()
        .map(|name| runtime::sel(&name))
        .find(|&selector| runtime::imp_for(object, selector).is_some())
}

fn setter(object: Id, key: &str) -> Option<Sel> {
    let mut chars = key.chars();
    let capital = chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default();
    Some(runtime::sel(&format!("set{capital}:"))).filter(|&selector| runtime::imp_for(object, selector).is_some())
}

pub(super) extern "C" fn layer_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    kvc_get(this, key, LAYER_KEYS)
}

pub(super) extern "C" fn layer_set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    kvc_set(this, value, key, LAYER_KEYS)
}
