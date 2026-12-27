//! Hovering: `UIHoverStyle` and its effects, views' `hoverStyle`, and `UIHoverGestureRecognizer`.
//!
//! Used by `super`. Uses `super::{appearance, shapes}`, `screens::{gestures, touch, views}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the styles and effects, the views' styles, which view is hovered, and
//! the recognizers.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::appearance::{self, Look};
use super::shapes;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::gestures;
use crate::apple::screens::touch::point_in_view;
use crate::apple::screens::views::view_state;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIGestureRecognizerState` values.
const BEGAN: usize = 1;
const CHANGED: usize = 2;
const ENDED: usize = 3;
/// How far up the views a hover style or recognizer is looked for.
const DEEPEST: usize = 64;

const CLASSES: &[Described] = &[
    Described {
        name: "UIHoverStyle",
        properties: &[("effect", Strong), ("shape", Strong), ("enabled", Flag(true))],
        ..BARE
    },
    Described {
        name: "UIHoverEffectBase",
        ..BARE
    },
    Described {
        name: "UIHoverAutomaticEffect",
        parent: "UIHoverEffectBase",
        ..BARE
    },
    Described {
        name: "UIHoverHighlightEffect",
        parent: "UIHoverEffectBase",
        ..BARE
    },
    Described {
        name: "UIHoverLiftEffect",
        parent: "UIHoverEffectBase",
        ..BARE
    },
    Described {
        name: "UIHoverEffectLayerDelegate",
        properties: &[("view", Weak)],
        ..BARE
    },
];

/// The hover styles views have been given.
static STYLES: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);
/// The view whose style is shown now, and the recognizers that have begun.
static HOVERED: Mutex<(Id, Vec<Id>)> = Mutex::new((0, Vec::new()));

fn styles() -> MutexGuard<'static, Option<HashMap<Id, Id>>> {
    STYLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn hovered() -> MutexGuard<'static, (Id, Vec<Id>)> {
    HOVERED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    runtime::on_object_finished(forget);
    describe(CLASSES);
    let style = runtime::class_named("UIHoverStyle");
    class_methods(
        style,
        &[
            ("styleWithEffect:shape:", style_with as usize),
            ("styleWithShape:", style_with_shape as usize),
            ("automaticStyle", automatic_style as usize),
        ],
    );
    for name in ["UIHoverAutomaticEffect", "UIHoverHighlightEffect", "UIHoverLiftEffect"] {
        class_methods(runtime::class_named(name), &[("effect", effect as usize)]);
    }
    methods(
        runtime::class_named("UIView"),
        &[
            ("hoverStyle", view_style as usize),
            ("setHoverStyle:", set_view_style as usize),
            ("_setHoverEffect:", set_hover_effect as usize),
        ],
    );
    methods(
        runtime::class_named("UIHoverGestureRecognizer"),
        &[
            ("locationInView:", location_in_view as usize),
            ("numberOfTouches", no_touches as usize),
            ("azimuthAngleInView:", azimuth as usize),
            ("azimuthUnitVectorInView:", azimuth_vector as usize),
            ("rollAngle", zero as usize),
        ],
    );
}

// ----- Styles and effects -----

extern "C" fn effect(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

fn new_style(effect: Id, shape: Id) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UIHoverStyle"));
    property_set_object(made, "effect", effect);
    property_set_object(made, "shape", shape);
    counted::autorelease(made)
}

fn effect_named(name: &str) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(name)))
}

extern "C" fn style_with(_: Class, _: Sel, effect: Id, shape: Id) -> Id {
    new_style(effect, shape)
}

extern "C" fn style_with_shape(_: Class, _: Sel, shape: Id) -> Id {
    new_style(effect_named("UIHoverAutomaticEffect"), shape)
}

extern "C" fn automatic_style(_: Class, _: Sel) -> Id {
    new_style(effect_named("UIHoverAutomaticEffect"), 0)
}

// ----- Views -----

extern "C" fn view_style(this: Id, _: Sel) -> Id {
    styles().as_ref().and_then(|all| all.get(&this)).copied().unwrap_or(0)
}

extern "C" fn set_view_style(this: Id, _: Sel, style: Id) {
    keep_style(this, style);
}

fn keep_style(view: Id, style: Id) {
    let old = {
        let mut all = styles();
        let all = all.get_or_insert_with(HashMap::new);
        if style == 0 {
            all.remove(&view)
        } else {
            counted::retain(style);
            all.insert(view, style)
        }
    };
    if let Some(old) = old {
        counted::release(old);
    }
    if style == 0 && hovered().0 == view {
        appearance::clear(view);
    }
}

/// Takes what SwiftUI's hover effect gives: a style, an effect, an effect's number or its name.
extern "C" fn set_hover_effect(this: Id, _: Sel, given: Id) {
    if given == 0 {
        return keep_style(this, 0);
    }
    if runtime::is_kind_of(given, runtime::class_named("UIHoverStyle")) {
        return keep_style(this, given);
    }
    let class_for = |number: i64| match number {
        1 => "UIHoverHighlightEffect",
        2 => "UIHoverLiftEffect",
        _ => "UIHoverAutomaticEffect",
    };
    let effect = if runtime::is_kind_of(given, runtime::class_named("UIHoverEffectBase")) {
        given
    } else if string::is_string(given) {
        let name = string::get(given);
        effect_named(class_for(match name.as_str() {
            "highlight" => 1,
            "lift" => 2,
            _ => 0,
        }))
    } else if crate::apple::core_data::collections::is_number(given) {
        effect_named(class_for(crate::apple::core_data::collections::number_as_i64(given)))
    } else {
        effect_named("UIHoverAutomaticEffect")
    };
    keep_style(this, new_style(effect, 0));
}

/// Automatic hovering highlights small things and lifts pictures.
pub(super) fn look_for(view: Id, effect: Id) -> Look {
    if runtime::is_kind_of(effect, runtime::class_named("UIHoverHighlightEffect")) {
        Look::Highlight
    } else if runtime::is_kind_of(effect, runtime::class_named("UIHoverLiftEffect"))
        || runtime::is_kind_of(view, runtime::class_named("UIImageView"))
    {
        Look::Lift
    } else {
        Look::Highlight
    }
}

// ----- Moving the pointer -----

/// The view and its superviews.
fn chain(view: Id) -> Vec<Id> {
    let mut all = Vec::new();
    let mut current = view;
    while current != 0 && all.len() < DEEPEST {
        all.push(current);
        current = view_state(current).superview;
    }
    all
}

/// Shows the style of the nearest view with one and tells the recognizers, as the pointer is over `view`.
pub(super) fn moved(view: Id, point: Point) {
    let chain = chain(view);
    let styled = chain.iter().copied().find(|&one| {
        let style = view_style(one, 0);
        style != 0 && property_get(style, "enabled") != Some(0)
    });
    let styled = styled.unwrap_or(0);
    let old = std::mem::replace(&mut hovered().0, styled);
    if old != styled {
        if old != 0 {
            appearance::clear(old);
        }
        if styled != 0 {
            show_style(styled);
        }
    }
    tell_recognizers(&chain, point);
}

fn show_style(view: Id) {
    let style = view_style(view, 0);
    let effect = property_get(style, "effect").unwrap_or(0) as Id;
    let shape = property_get(style, "shape").unwrap_or(0) as Id;
    let bounds = ask::<Rect>(view, "bounds");
    let path = match shape {
        0 => 0,
        shape => shapes::resolve(shape, bounds).1,
    };
    appearance::show(view, look_for(view, effect), path);
}

/// The pointer has left the screen or stopped hovering.
pub(super) fn left() {
    let old = std::mem::take(&mut hovered().0);
    if old != 0 {
        appearance::clear(old);
    }
    let begun = std::mem::take(&mut hovered().1);
    for recognizer in begun {
        set_state(recognizer, ENDED);
    }
}

fn set_state(recognizer: Id, state: usize) {
    runtime::send(recognizer, "setState:", &[state]);
}

fn is_hover(recognizer: Id) -> bool {
    runtime::is_kind_of(recognizer, runtime::class_named("UIHoverGestureRecognizer"))
}

fn tell_recognizers(chain: &[Id], point: Point) {
    let under: Vec<Id> = chain
        .iter()
        .flat_map(|&view| gestures::recognizers_of(view))
        .filter(|&one| is_hover(one) && runtime::send(one, "isEnabled", &[]) & 0xFF != 0)
        .collect();
    let begun = std::mem::replace(&mut hovered().1, under.clone());
    for &gone in begun.iter().filter(|one| !under.contains(one)) {
        set_state(gone, ENDED);
    }
    for recognizer in under {
        property_set(recognizer, "hoverX", point.x.to_bits());
        property_set(recognizer, "hoverY", point.y.to_bits());
        let state = if begun.contains(&recognizer) { CHANGED } else { BEGAN };
        set_state(recognizer, state);
    }
}

extern "C" fn location_in_view(this: Id, _: Sel, view: Id) -> Point {
    let point = Point {
        x: property_get(this, "hoverX").map_or(0.0, f64::from_bits),
        y: property_get(this, "hoverY").map_or(0.0, f64::from_bits),
    };
    match view {
        0 => point,
        view => point_in_view(view, point),
    }
}

extern "C" fn no_touches(_: Id, _: Sel) -> usize {
    0
}

/// A mouse has no tilt: no direction around the screen's normal.
extern "C" fn azimuth(_: Id, _: Sel, _view: Id) -> f64 {
    0.0
}

extern "C" fn azimuth_vector(_: Id, _: Sel, _view: Id) -> Point {
    Point { x: 1.0, y: 0.0 }
}

extern "C" fn zero(_: Id, _: Sel) -> f64 {
    0.0
}

fn forget(object: Id) {
    let style = styles().as_mut().and_then(|all| all.remove(&object));
    if let Some(style) = style {
        counted::release(style);
    }
    let mut hovered = hovered();
    if hovered.0 == object {
        hovered.0 = 0;
    }
    hovered.1.retain(|&one| one != object);
}
