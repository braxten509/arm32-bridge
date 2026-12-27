//! `UIShape`, `UIResolvedShape` and `UIPointerShape`: outlines for hovering and the pointer.
//!
//! Used by `super` and `super::{hover, pointing}`. Uses `controls::surfaces::corners`, `graphics::geometry`,
//! `core_data`, `shared`, `apple_system::mach` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Outline`, `register`, the `UIShape` makers, resolving, `UIResolvedShape` and
//! `UIPointerShape`.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::surfaces::corners::rounded_path;
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OBJECT_SIZE: usize = 8;
/// The corners `UIPointerShape` rounds when none are said.
const POINTER_RADIUS: f64 = 8.0;
/// `UIAxis`: a beam along the horizontal or the vertical.
const HORIZONTAL_AXIS: usize = 1;
/// How thick a beam of text is.
const BEAM_THICKNESS: f64 = 3.0;
/// All four `CACornerMask` bits.
const ALL_CORNERS: usize = 15;

/// What a shape is before it is given a rectangle.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Circle,
    Capsule,
    /// The whole rectangle it is resolved in, with rounded corners.
    Rect {
        radius: f64,
        corners: usize,
    },
    /// A rectangle of its own.
    Fixed {
        rect: Rect,
        radius: f64,
        corners: usize,
    },
    /// The path object kept with the shape.
    Path,
    /// Another shape from the block kept with the shape.
    Provider,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Outline {
    pub kind: Kind,
    pub insets: Insets,
}

static OUTLINES: Mutex<Option<HashMap<Id, Outline>>> = Mutex::new(None);

fn outlines() -> MutexGuard<'static, Option<HashMap<Id, Outline>>> {
    OUTLINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    runtime::on_object_finished(forget);
    let shape = define_class("UIShape", "NSObject", OBJECT_SIZE);
    class_methods(
        shape,
        &[
            ("circleShape", circle as usize),
            ("capsuleShape", capsule as usize),
            ("rectShape", rect as usize),
            ("rectShapeWithCornerRadius:", rect_rounded as usize),
            (
                "rectShapeWithCornerRadius:cornerCurve:maskedCorners:",
                rect_masked as usize,
            ),
            ("fixedRectShape:", fixed as usize),
            ("fixedRectShape:cornerRadius:", fixed_rounded as usize),
            (
                "fixedRectShape:cornerRadius:cornerCurve:maskedCorners:",
                fixed_masked as usize,
            ),
            ("shapeWithBezierPath:", from_path as usize),
            ("shapeWithProvider:", from_provider as usize),
        ],
    );
    methods(
        shape,
        &[
            ("copyWithZone:", same as usize),
            ("shapeByApplyingInsets:", inset_each as usize),
            ("shapeByApplyingInset:", inset_all as usize),
            ("resolvedShapeInContext:", resolved_in_context as usize),
        ],
    );
    let resolved = define_class("UIResolvedShape", "NSObject", OBJECT_SIZE);
    methods(
        resolved,
        &[
            ("shape", resolved_shape as usize),
            ("boundingRect", resolved_bounds as usize),
            ("path", resolved_path as usize),
            ("shapeByApplyingInsets:", resolved_inset_each as usize),
            ("shapeByApplyingInset:", resolved_inset_all as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    register_pointer_shape();
}

fn register_pointer_shape() {
    let shape = define_class("UIPointerShape", "NSObject", OBJECT_SIZE);
    class_methods(
        shape,
        &[
            ("shapeWithPath:", pointer_path as usize),
            ("shapeWithRoundedRect:", pointer_rect as usize),
            ("shapeWithRoundedRect:cornerRadius:", pointer_rounded as usize),
            ("beamWithPreferredLength:axis:", pointer_beam as usize),
        ],
    );
    methods(shape, &[("copyWithZone:", same as usize)]);
}

extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

pub(super) fn outline_of(shape: Id) -> Option<Outline> {
    outlines().as_ref().and_then(|all| all.get(&shape)).copied()
}

fn made_of(class: &str, kind: Kind, insets: Insets) -> Id {
    let shape = runtime::alloc_instance(runtime::class_named(class));
    outlines()
        .get_or_insert_with(HashMap::new)
        .insert(shape, Outline { kind, insets });
    shape
}

fn shape_of(kind: Kind) -> Id {
    counted::autorelease(made_of("UIShape", kind, Insets::default()))
}

// ----- UIShape -----

extern "C" fn circle(_: Class, _: Sel) -> Id {
    shape_of(Kind::Circle)
}

extern "C" fn capsule(_: Class, _: Sel) -> Id {
    shape_of(Kind::Capsule)
}

extern "C" fn rect(_: Class, _: Sel) -> Id {
    shape_of(Kind::Rect {
        radius: 0.0,
        corners: ALL_CORNERS,
    })
}

extern "C" fn rect_rounded(_: Class, _: Sel, radius: f64) -> Id {
    shape_of(Kind::Rect {
        radius,
        corners: ALL_CORNERS,
    })
}

extern "C" fn rect_masked(_: Class, _: Sel, radius: f64, _curve: Id, corners: usize) -> Id {
    shape_of(Kind::Rect { radius, corners })
}

extern "C" fn fixed(_: Class, _: Sel, rect: Rect) -> Id {
    shape_of(Kind::Fixed {
        rect,
        radius: 0.0,
        corners: ALL_CORNERS,
    })
}

extern "C" fn fixed_rounded(_: Class, _: Sel, rect: Rect, radius: f64) -> Id {
    shape_of(Kind::Fixed {
        rect,
        radius,
        corners: ALL_CORNERS,
    })
}

extern "C" fn fixed_masked(_: Class, _: Sel, rect: Rect, radius: f64, _curve: Id, corners: usize) -> Id {
    shape_of(Kind::Fixed { rect, radius, corners })
}

extern "C" fn from_path(_: Class, _: Sel, path: Id) -> Id {
    let shape = shape_of(Kind::Path);
    let copy = runtime::send(path, "copy", &[]);
    property_set_object(shape, "shapePath", copy);
    counted::release(copy);
    shape
}

extern "C" fn from_provider(_: Class, _: Sel, block: usize) -> Id {
    let shape = shape_of(Kind::Provider);
    // A block is an object, so it is copied and kept like one.
    let copy = runtime::send(block, "copy", &[]);
    property_set_object(shape, "shapeProvider", copy);
    counted::release(copy);
    shape
}

fn inset_copy(this: Id, more: Insets) -> Id {
    let Some(outline) = outline_of(this) else {
        return 0;
    };
    let insets = Insets {
        top: outline.insets.top + more.top,
        left: outline.insets.left + more.left,
        bottom: outline.insets.bottom + more.bottom,
        right: outline.insets.right + more.right,
    };
    let copy = made_of("UIShape", outline.kind, insets);
    for key in ["shapePath", "shapeProvider"] {
        if let Some(kept) = property_get(this, key) {
            property_set_object(copy, key, kept as Id);
        }
    }
    counted::autorelease(copy)
}

fn all_round(inset: f64) -> Insets {
    Insets {
        top: inset,
        left: inset,
        bottom: inset,
        right: inset,
    }
}

extern "C" fn inset_each(this: Id, _: Sel, insets: Insets) -> Id {
    inset_copy(this, insets)
}

extern "C" fn inset_all(this: Id, _: Sel, inset: f64) -> Id {
    inset_copy(this, all_round(inset))
}

fn inset_rect(rect: Rect, insets: Insets) -> Rect {
    Rect::new(
        rect.origin.x + insets.left,
        rect.origin.y + insets.top,
        (rect.size.width - insets.left - insets.right).max(0.0),
        (rect.size.height - insets.top - insets.bottom).max(0.0),
    )
}

/// The rectangle the shape takes of `bounds`, and its path there.
pub(super) fn resolve(shape: Id, bounds: Rect) -> (Rect, Id) {
    let Some(outline) = outline_of(shape) else {
        return (bounds, rounded_path(bounds, [0.0; 4]));
    };
    let area = inset_rect(bounds, outline.insets);
    let Size { width, height } = area.size;
    let rounded = |rect: Rect, radius: f64, corners: usize| {
        let radius = radius.min(rect.size.width.min(rect.size.height) / 2.0).max(0.0);
        let each = std::array::from_fn(|place| if corners >> place & 1 != 0 { radius } else { 0.0 });
        (rect, rounded_path(rect, each))
    };
    match outline.kind {
        Kind::Circle => {
            let side = width.min(height);
            let square = Rect::new(
                area.origin.x + (width - side) / 2.0,
                area.origin.y + (height - side) / 2.0,
                side,
                side,
            );
            rounded(square, side / 2.0, ALL_CORNERS)
        }
        Kind::Capsule => rounded(area, width.min(height) / 2.0, ALL_CORNERS),
        Kind::Rect { radius, corners } => rounded(area, radius, corners),
        Kind::Fixed { rect, radius, corners } => rounded(inset_rect(rect, outline.insets), radius, corners),
        Kind::Path => {
            let path = property_get(shape, "shapePath").unwrap_or(0) as Id;
            (path_bounds(path), path)
        }
        Kind::Provider => {
            let block = property_get(shape, "shapeProvider").unwrap_or(0) as usize;
            let given = provided(block);
            match given {
                0 => (area, rounded_path(area, [0.0; 4])),
                given if given == shape => (area, rounded_path(area, [0.0; 4])),
                given => resolve(given, area),
            }
        }
    }
}

/// What the provider block answers.
fn provided(block: usize) -> Id {
    if block == 0 {
        return 0;
    }
    // SAFETY: the block takes nothing but itself and answers a shape.
    let call: extern "C" fn(usize) -> Id = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    call(block)
}

pub(super) fn path_bounds(path: Id) -> Rect {
    crate::apple::shared::asking::ask::<Rect>(path, "bounds")
}

/// The shape in the bounds of the context's content, a view or a layout.
extern "C" fn resolved_in_context(this: Id, _: Sel, context: Id) -> Id {
    let content = match context {
        0 => 0,
        context if runtime::responds(context, "contentShape") => runtime::send(context, "contentShape", &[]),
        context => context,
    };
    let bounds = crate::apple::shared::asking::ask::<Rect>(content, "bounds");
    let made = runtime::alloc_instance(runtime::class_named("UIResolvedShape"));
    property_set_object(made, "resolvedFrom", this);
    store_bounds(made, bounds);
    counted::autorelease(made)
}

// ----- UIResolvedShape -----

const BOUNDS: [&str; 4] = ["resolvedX", "resolvedY", "resolvedWidth", "resolvedHeight"];

fn store_bounds(object: Id, bounds: Rect) {
    let numbers = [bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height];
    for (key, number) in BOUNDS.into_iter().zip(numbers) {
        crate::apple::shared::properties::property_set(object, key, number.to_bits());
    }
}

fn resolved_area(object: Id) -> Rect {
    let [x, y, width, height] = BOUNDS.map(|key| property_get(object, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn resolved_shape(this: Id, _: Sel) -> Id {
    property_get(this, "resolvedFrom").unwrap_or(0) as Id
}

extern "C" fn resolved_bounds(this: Id, selector: Sel) -> Rect {
    resolve(resolved_shape(this, selector), resolved_area(this)).0
}

extern "C" fn resolved_path(this: Id, selector: Sel) -> Id {
    resolve(resolved_shape(this, selector), resolved_area(this)).1
}

fn resolved_inset(this: Id, selector: Sel, insets: Insets) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UIResolvedShape"));
    let shape = inset_copy(resolved_shape(this, selector), insets);
    property_set_object(made, "resolvedFrom", shape);
    store_bounds(made, resolved_area(this));
    counted::autorelease(made)
}

extern "C" fn resolved_inset_each(this: Id, selector: Sel, insets: Insets) -> Id {
    resolved_inset(this, selector, insets)
}

extern "C" fn resolved_inset_all(this: Id, selector: Sel, inset: f64) -> Id {
    resolved_inset(this, selector, all_round(inset))
}

// ----- UIPointerShape -----

extern "C" fn pointer_path(_: Class, _: Sel, path: Id) -> Id {
    let shape = counted::autorelease(made_of("UIPointerShape", Kind::Path, Insets::default()));
    let copy = runtime::send(path, "copy", &[]);
    property_set_object(shape, "shapePath", copy);
    counted::release(copy);
    shape
}

fn pointer_fixed(rect: Rect, radius: f64) -> Id {
    let kind = Kind::Fixed {
        rect,
        radius,
        corners: ALL_CORNERS,
    };
    counted::autorelease(made_of("UIPointerShape", kind, Insets::default()))
}

extern "C" fn pointer_rect(_: Class, _: Sel, rect: Rect) -> Id {
    pointer_fixed(rect, POINTER_RADIUS)
}

extern "C" fn pointer_rounded(_: Class, _: Sel, rect: Rect, radius: f64) -> Id {
    pointer_fixed(rect, radius)
}

/// A thin bar of the text cursor's kind, centred on the pointer.
extern "C" fn pointer_beam(_: Class, _: Sel, length: f64, axis: usize) -> Id {
    let (width, height) = if axis == HORIZONTAL_AXIS {
        (length, BEAM_THICKNESS)
    } else {
        (BEAM_THICKNESS, length)
    };
    let rect = Rect::new(-width / 2.0, -height / 2.0, width, height);
    pointer_fixed(rect, BEAM_THICKNESS / 2.0)
}

/// Moves a path so that its points count from `origin`.
pub(super) fn moved_path(path: Id, origin: Point) -> Id {
    let copy = runtime::send(path, "copy", &[]);
    let shift = crate::apple::graphics::geometry::Transform {
        tx: origin.x,
        ty: origin.y,
        ..crate::apple::graphics::geometry::IDENTITY
    };
    send_struct(copy, "applyTransform:", shift);
    counted::autorelease(copy)
}

fn forget(object: Id) {
    if let Some(all) = outlines().as_mut() {
        all.remove(&object);
    }
}
