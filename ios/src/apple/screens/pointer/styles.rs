//! The values a pointer is described with: `UIPointerStyle`, regions, effects and accessories.
//!
//! Used by `super` and `super::pointing`. Uses `shared::{described, object}`, `graphics::geometry`,
//! `loader::symbols` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, the accessory positions, `register`, and the makers.

use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// How far from the pointer an accessory sits.
const ACCESSORY_OFFSET: f64 = 11.0;
/// `UIPointerAccessoryPosition…`, going around clockwise from the top in steps of a quarter of a half turn.
const POSITIONS: [&str; 8] = [
    "UIPointerAccessoryPositionTop",
    "UIPointerAccessoryPositionTopRight",
    "UIPointerAccessoryPositionRight",
    "UIPointerAccessoryPositionBottomRight",
    "UIPointerAccessoryPositionBottom",
    "UIPointerAccessoryPositionBottomLeft",
    "UIPointerAccessoryPositionLeft",
    "UIPointerAccessoryPositionTopLeft",
];

const CLASSES: &[Described] = &[
    Described {
        name: "UIPointerStyle",
        properties: &[
            ("effect", Strong),
            ("shape", Strong),
            ("constrainedAxes", Number(0)),
            ("accessories", Copied),
            ("hidden", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UIPointerRegion",
        properties: &[("identifier", Strong), ("latchingAxes", Number(0))],
        ..BARE
    },
    Described {
        name: "UIPointerRegionRequest",
        properties: &[("modifiers", Number(0))],
        ..BARE
    },
    Described {
        name: "UIPointerEffect",
        properties: &[("preview", Strong)],
        ..BARE
    },
    Described {
        name: "UIPointerHighlightEffect",
        parent: "UIPointerEffect",
        ..BARE
    },
    Described {
        name: "UIPointerLiftEffect",
        parent: "UIPointerEffect",
        ..BARE
    },
    Described {
        name: "UIPointerHoverEffect",
        parent: "UIPointerEffect",
        properties: &[
            ("preferredTintMode", Number(0)),
            ("prefersShadow", Flag(false)),
            ("prefersScaledContent", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "UIPointerAccessory",
        properties: &[("shape", Strong), ("orientationMatchesAngle", Flag(true))],
        ..BARE
    },
];

pub(super) fn register(registry: &mut Registry) {
    describe(CLASSES);
    for (step, name) in POSITIONS.into_iter().enumerate() {
        let position = Point {
            x: ACCESSORY_OFFSET,
            y: step as f64 * std::f64::consts::FRAC_PI_4,
        };
        registry.data(name, leak(position));
    }
    class_methods(
        runtime::class_named("UIPointerStyle"),
        &[
            ("styleWithEffect:shape:", style_with_effect as usize),
            ("styleWithShape:constrainedAxes:", style_with_shape as usize),
            ("hiddenPointerStyle", hidden_style as usize),
            ("systemPointerStyle", system_style as usize),
        ],
    );
    let region = runtime::class_named("UIPointerRegion");
    class_methods(region, &[("regionWithRect:identifier:", region_with as usize)]);
    methods(
        region,
        &[
            ("rect", region_rect as usize),
            ("containsPoint:", region_contains as usize),
        ],
    );
    methods(
        runtime::class_named("UIPointerRegionRequest"),
        &[("location", request_location as usize)],
    );
    class_methods(
        runtime::class_named("UIPointerEffect"),
        &[("effectWithPreview:", effect_with as usize)],
    );
    let accessory = runtime::class_named("UIPointerAccessory");
    class_methods(
        accessory,
        &[
            ("arrowAccessoryWithPosition:", arrow_accessory as usize),
            ("accessoryWithShape:position:", shape_accessory as usize),
        ],
    );
    methods(accessory, &[("position", accessory_position as usize)]);
}

fn blank(class: Class) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

pub(super) fn new_style(effect: Id, shape: Id) -> Id {
    let style = blank(runtime::class_named("UIPointerStyle"));
    property_set_object(style, "effect", effect);
    property_set_object(style, "shape", shape);
    style
}

extern "C" fn style_with_effect(_: Class, _: Sel, effect: Id, shape: Id) -> Id {
    new_style(effect, shape)
}

extern "C" fn style_with_shape(_: Class, _: Sel, shape: Id, axes: usize) -> Id {
    let style = new_style(0, shape);
    property_set(style, "constrainedAxes", axes as u64);
    style
}

extern "C" fn hidden_style(_: Class, _: Sel) -> Id {
    let style = new_style(0, 0);
    property_set(style, "hidden", 1);
    style
}

extern "C" fn system_style(_: Class, _: Sel) -> Id {
    new_style(0, 0)
}

const REGION: [&str; 4] = ["regionX", "regionY", "regionWidth", "regionHeight"];

pub(super) fn new_region(rect: Rect, identifier: Id) -> Id {
    let region = blank(runtime::class_named("UIPointerRegion"));
    let numbers = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (key, number) in REGION.into_iter().zip(numbers) {
        property_set(region, key, number.to_bits());
    }
    property_set_object(region, "identifier", identifier);
    region
}

extern "C" fn region_with(_: Class, _: Sel, rect: Rect, identifier: Id) -> Id {
    new_region(rect, identifier)
}

pub(super) extern "C" fn region_rect(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = REGION.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn region_contains(this: Id, selector: Sel, point: Point) -> bool {
    let Rect { origin, size } = region_rect(this, selector);
    (origin.x..origin.x + size.width).contains(&point.x) && (origin.y..origin.y + size.height).contains(&point.y)
}

pub(super) fn new_request(location: Point, modifiers: usize) -> Id {
    let request = blank(runtime::class_named("UIPointerRegionRequest"));
    property_set(request, "locationX", location.x.to_bits());
    property_set(request, "locationY", location.y.to_bits());
    property_set(request, "modifiers", modifiers as u64);
    request
}

extern "C" fn request_location(this: Id, _: Sel) -> Point {
    let number = |key| property_get(this, key).map_or(0.0, f64::from_bits);
    Point {
        x: number("locationX"),
        y: number("locationY"),
    }
}

extern "C" fn effect_with(class: Class, _: Sel, preview: Id) -> Id {
    let effect = blank(class);
    property_set_object(effect, "preview", preview);
    effect
}

fn accessory(class: Class, shape: Id, offset: f64, angle: f64) -> Id {
    let made = blank(class);
    property_set_object(made, "shape", shape);
    property_set(made, "offset", offset.to_bits());
    property_set(made, "angle", angle.to_bits());
    made
}

extern "C" fn arrow_accessory(class: Class, _: Sel, offset: f64, angle: f64) -> Id {
    accessory(class, 0, offset, angle)
}

extern "C" fn shape_accessory(class: Class, _: Sel, shape: Id, offset: f64, angle: f64) -> Id {
    accessory(class, shape, offset, angle)
}

pub(super) extern "C" fn accessory_position(this: Id, _: Sel) -> Point {
    let number = |key| property_get(this, key).map_or(0.0, f64::from_bits);
    Point {
        x: number("offset"),
        y: number("angle"),
    }
}
