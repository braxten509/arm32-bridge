//! `UICornerRadius`, `UICornerConfiguration` and the corner shape of views.
//!
//! Used by `super` (registration and glass), and by `screens::views::layout_pass` through `settle`. Uses
//! `screens::views`, `graphics::{geometry, layers}`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the shape, `register`, the two value classes, the views' own methods, working out
//! radii, and putting them on the layer.
//!
//! A concentric corner takes the radius of the nearest rounded view around it, less the gap to its edge.
//! Views in one container that name the same group share the largest radius worked out among them.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::{self, send_struct};
use crate::apple::screens::views::{view_state, view_state_mut, window_of};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;
/// How far up the views a container is looked for.
const DEEPEST: usize = 64;
/// How the two rounded forms of the dictionary's kinds are numbered.
const FIXED: isize = 1;
const CONCENTRIC: isize = 2;
/// `UIRectCorner` bits, in the order the radii are kept: top left, top right, bottom left, bottom right.
const CORNER_BITS: [usize; 4] = [1, 2, 4, 8];
/// The path mask we made for corners of different radii, so a program's own mask is left alone.
const MASK: &str = "cornerMask";

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) enum Corner {
    #[default]
    Square,
    Fixed(f64),
    /// Follows the container's corner, never under this radius.
    Concentric(f64),
}

/// How a view's corners are asked to be.
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Shape {
    /// Rounded ends, up to this radius (under zero: no limit).
    pub capsule: Option<f64>,
    pub corners: [Corner; 4],
    pub sharing: Option<String>,
}

impl Shape {
    pub(super) fn capsule() -> Shape {
        Shape {
            capsule: Some(-1.0),
            ..Shape::default()
        }
    }
}

struct Tracked {
    shape: Shape,
    applied: Option<[f64; 4]>,
    /// Given by us (glass), so a radius the program sets on the layer wins.
    by_default: bool,
}

static TRACKED: Mutex<Option<HashMap<Id, Tracked>>> = Mutex::new(None);

fn tracked() -> MutexGuard<'static, Option<HashMap<Id, Tracked>>> {
    TRACKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    runtime::on_object_finished(forget);
    let radius = define_class("UICornerRadius", "NSObject", OBJECT_SIZE);
    class_methods(
        radius,
        &[
            ("fixedRadius:", fixed_radius as usize),
            ("containerConcentricRadius", concentric_radius as usize),
            ("containerConcentricRadiusWithMinimum:", concentric_minimum as usize),
        ],
    );
    methods(
        radius,
        &[
            ("copyWithZone:", same as usize),
            ("isEqual:", radius_equals as usize),
            ("hash", radius_hash as usize),
        ],
    );
    let configuration = define_class("UICornerConfiguration", "NSObject", OBJECT_SIZE);
    class_methods(
        configuration,
        &[
            ("capsuleConfiguration", capsule as usize),
            ("capsuleConfigurationWithMaximumRadius:", capsule_up_to as usize),
            ("configurationWithRadius:", uniform as usize),
            ("configurationWithUniformRadius:", uniform as usize),
            (
                "configurationWithTopLeftRadius:topRightRadius:bottomLeftRadius:bottomRightRadius:",
                each_corner as usize,
            ),
            (
                "configurationWithUniformTopRadius:uniformBottomRadius:",
                top_and_bottom as usize,
            ),
            (
                "configurationWithUniformLeftRadius:uniformRightRadius:",
                left_and_right as usize,
            ),
            (
                "configurationWithUniformTopRadius:bottomLeftRadius:bottomRightRadius:",
                top_and_each_bottom as usize,
            ),
            (
                "configurationWithTopLeftRadius:topRightRadius:uniformBottomRadius:",
                each_top_and_bottom as usize,
            ),
            (
                "configurationWithUniformLeftRadius:topRightRadius:bottomRightRadius:",
                left_and_each_right as usize,
            ),
            (
                "configurationWithTopLeftRadius:bottomLeftRadius:uniformRightRadius:",
                each_left_and_right as usize,
            ),
        ],
    );
    methods(
        configuration,
        &[
            ("copyWithZone:", same as usize),
            ("isEqual:", configuration_equals as usize),
            ("hash", configuration_hash as usize),
        ],
    );
    methods(
        runtime::class_named("UIView"),
        &[
            ("cornerConfiguration", view_configuration as usize),
            ("setCornerConfiguration:", set_view_configuration as usize),
            ("effectiveRadiusForCorner:", effective_radius as usize),
            ("_setCornerShape:", set_corner_shape as usize),
        ],
    );
}

extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

// ----- UICornerRadius -----

fn radius_object(corner: Corner) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UICornerRadius"));
    let (kind, value) = parts_of(corner);
    property_set(made, "cornerKind", kind as u64);
    property_set(made, "cornerValue", value.to_bits());
    counted::autorelease(made)
}

fn parts_of(corner: Corner) -> (isize, f64) {
    match corner {
        Corner::Square => (0, 0.0),
        Corner::Fixed(radius) => (FIXED, radius),
        Corner::Concentric(minimum) => (CONCENTRIC, minimum),
    }
}

fn corner_of(kind: isize, value: f64) -> Corner {
    let value = value.max(0.0);
    match kind {
        FIXED if value > 0.0 => Corner::Fixed(value),
        CONCENTRIC => Corner::Concentric(value),
        _ => Corner::Square,
    }
}

fn corner_in(radius: Id) -> Corner {
    let kind = property_get(radius, "cornerKind").unwrap_or(0) as isize;
    let value = property_get(radius, "cornerValue").map_or(0.0, f64::from_bits);
    corner_of(kind, value)
}

extern "C" fn fixed_radius(_: Class, _: Sel, radius: f64) -> Id {
    radius_object(Corner::Fixed(radius.max(0.0)))
}

extern "C" fn concentric_radius(_: Class, _: Sel) -> Id {
    radius_object(Corner::Concentric(0.0))
}

extern "C" fn concentric_minimum(_: Class, _: Sel, minimum: f64) -> Id {
    radius_object(Corner::Concentric(minimum.max(0.0)))
}

extern "C" fn radius_equals(this: Id, _: Sel, other: Id) -> bool {
    other != 0
        && runtime::is_kind_of(other, runtime::class_named("UICornerRadius"))
        && corner_in(this) == corner_in(other)
}

extern "C" fn radius_hash(this: Id, _: Sel) -> usize {
    let (kind, value) = parts_of(corner_in(this));
    (value.to_bits() as usize) ^ kind as usize
}

// ----- UICornerConfiguration -----

fn configuration_object(shape: &Shape) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UICornerConfiguration"));
    keep_shape(made, shape);
    counted::autorelease(made)
}

const KINDS: [&str; 4] = ["kind0", "kind1", "kind2", "kind3"];
const VALUES: [&str; 4] = ["value0", "value1", "value2", "value3"];

fn keep_shape(object: Id, shape: &Shape) {
    property_set(object, "capsule", u64::from(shape.capsule.is_some()));
    property_set(object, "capsuleMaximum", shape.capsule.unwrap_or(-1.0).to_bits());
    for (place, &corner) in shape.corners.iter().enumerate() {
        let (kind, value) = parts_of(corner);
        property_set(object, KINDS[place], kind as u64);
        property_set(object, VALUES[place], value.to_bits());
    }
    let sharing = shape.sharing.as_deref().map_or(0, string::make);
    property_set_object(object, "sharing", sharing);
    counted::release(sharing);
}

pub(super) fn shape_in(configuration: Id) -> Shape {
    let number = |key| property_get(configuration, key).unwrap_or(0);
    let capsule = (number("capsule") != 0).then(|| f64::from_bits(number("capsuleMaximum")));
    let corners =
        std::array::from_fn(|place| corner_of(number(KINDS[place]) as isize, f64::from_bits(number(VALUES[place]))));
    let sharing = match number("sharing") as Id {
        0 => None,
        text => Some(string::get(text)),
    };
    Shape {
        capsule,
        corners,
        sharing,
    }
}

extern "C" fn configuration_equals(this: Id, _: Sel, other: Id) -> bool {
    other != 0
        && runtime::is_kind_of(other, runtime::class_named("UICornerConfiguration"))
        && shape_in(this) == shape_in(other)
}

extern "C" fn configuration_hash(this: Id, _: Sel) -> usize {
    let shape = shape_in(this);
    shape
        .corners
        .iter()
        .fold(usize::from(shape.capsule.is_some()), |sum, &corner| {
            let (kind, value) = parts_of(corner);
            sum.rotate_left(7) ^ kind as usize ^ value.to_bits() as usize
        })
}

fn made(corners: [Corner; 4]) -> Id {
    configuration_object(&Shape {
        corners,
        ..Shape::default()
    })
}

extern "C" fn capsule(_: Class, _: Sel) -> Id {
    configuration_object(&Shape::capsule())
}

extern "C" fn capsule_up_to(_: Class, _: Sel, maximum: f64) -> Id {
    configuration_object(&Shape {
        capsule: Some(maximum),
        ..Shape::default()
    })
}

extern "C" fn uniform(_: Class, _: Sel, radius: Id) -> Id {
    made([corner_in(radius); 4])
}

extern "C" fn each_corner(_: Class, _: Sel, top_left: Id, top_right: Id, bottom_left: Id, bottom_right: Id) -> Id {
    made([top_left, top_right, bottom_left, bottom_right].map(corner_in))
}

extern "C" fn top_and_bottom(_: Class, _: Sel, top: Id, bottom: Id) -> Id {
    made([top, top, bottom, bottom].map(corner_in))
}

extern "C" fn left_and_right(_: Class, _: Sel, left: Id, right: Id) -> Id {
    made([left, right, left, right].map(corner_in))
}

extern "C" fn top_and_each_bottom(_: Class, _: Sel, top: Id, bottom_left: Id, bottom_right: Id) -> Id {
    made([top, top, bottom_left, bottom_right].map(corner_in))
}

extern "C" fn each_top_and_bottom(_: Class, _: Sel, top_left: Id, top_right: Id, bottom: Id) -> Id {
    made([top_left, top_right, bottom, bottom].map(corner_in))
}

extern "C" fn left_and_each_right(_: Class, _: Sel, left: Id, top_right: Id, bottom_right: Id) -> Id {
    made([left, top_right, left, bottom_right].map(corner_in))
}

extern "C" fn each_left_and_right(_: Class, _: Sel, top_left: Id, bottom_left: Id, right: Id) -> Id {
    made([top_left, right, bottom_left, right].map(corner_in))
}

// ----- The views -----

extern "C" fn view_configuration(this: Id, _: Sel) -> Id {
    let shape = tracked()
        .as_ref()
        .and_then(|all| all.get(&this))
        .map(|tracked| tracked.shape.clone())
        .unwrap_or_default();
    configuration_object(&shape)
}

extern "C" fn set_view_configuration(this: Id, _: Sel, configuration: Id) {
    let shape = match configuration {
        0 => Shape::default(),
        configuration => shape_in(configuration),
    };
    set_shape(this, shape);
}

/// Gives a view its shape and puts it on the layer at once.
pub(super) fn set_shape(view: Id, shape: Shape) {
    {
        let mut all = tracked();
        let all = all.get_or_insert_with(HashMap::new);
        let entry = all.entry(view).or_insert(Tracked {
            shape: Shape::default(),
            applied: None,
            by_default: false,
        });
        entry.by_default = false;
        if entry.shape == shape && entry.applied.is_some() {
            return;
        }
        entry.shape = shape;
        entry.applied = None;
    }
    view_state_mut(view);
    apply(view);
}

/// The shape a view has until the program gives it one, or rounds its layer itself.
pub(super) fn set_default_shape(view: Id, shape: Shape) {
    set_shape(view, shape);
    if let Some(tracked) = tracked().as_mut().and_then(|all| all.get_mut(&view)) {
        tracked.by_default = true;
    }
}

/// Takes away a shape that `set_default_shape` gave.
pub(super) fn drop_default_shape(view: Id) {
    let given = tracked()
        .as_ref()
        .and_then(|all| all.get(&view))
        .is_some_and(|tracked| tracked.by_default);
    if given {
        set_shape(view, Shape::default());
        forget(view);
    }
}

pub(super) fn has_shape(view: Id) -> bool {
    tracked().as_ref().is_some_and(|all| all.contains_key(&view))
}

/// The radius a corner of the view has now.
pub(super) fn radius_at(view: Id, place: usize) -> f64 {
    let applied = tracked()
        .as_ref()
        .and_then(|all| all.get(&view))
        .and_then(|tracked| tracked.applied);
    match applied {
        Some(radii) => radii[place],
        None => ask::<f64>(runtime::send(view, "layer", &[]), "cornerRadius"),
    }
}

extern "C" fn effective_radius(this: Id, _: Sel, corner: usize) -> f64 {
    let place = CORNER_BITS.iter().position(|bit| corner & bit != 0).unwrap_or(0);
    if has_shape(this) {
        apply(this);
    }
    radius_at(this, place)
}

/// `{"capsule": maximum or -1}` or `{"corners": [[kind, value] x4], "sharing": name}`.
extern "C" fn set_corner_shape(this: Id, _: Sel, dictionary: Id) {
    let mut shape = Shape::default();
    if dictionary != 0 {
        let capsule = collections::dictionary_named(dictionary, "capsule");
        if capsule != 0 {
            shape.capsule = Some(collections::number_as_f64(capsule));
        }
        let corners = collections::dictionary_named(dictionary, "corners");
        if corners != 0 {
            for (place, pair) in collections::array_items(corners).into_iter().take(4).enumerate() {
                if let [kind, value] = collections::array_items(pair)[..] {
                    let kind = collections::number_as_i64(kind) as isize;
                    shape.corners[place] = corner_of(kind, collections::number_as_f64(value));
                }
            }
        }
        let sharing = collections::dictionary_named(dictionary, "sharing");
        if sharing != 0 && string::is_string(sharing) {
            shape.sharing = Some(string::get(sharing));
        }
    }
    set_shape(this, shape);
}

// ----- Working out the radii -----

/// The nearest view around `view` with rounded corners, and where `view` lies in it.
fn container_of(view: Id) -> Option<(Id, Rect)> {
    let mut frame = view_state(view).frame;
    let mut current = view_state(view).superview;
    for _ in 0..DEEPEST {
        if current == 0 {
            return None;
        }
        let state = view_state(current);
        frame.origin.x -= state.bounds_origin.x;
        frame.origin.y -= state.bounds_origin.y;
        if has_shape(current) || ask::<f64>(runtime::send(current, "layer", &[]), "cornerRadius") > 0.0 {
            return Some((current, frame));
        }
        frame.origin.x += state.frame.origin.x;
        frame.origin.y += state.frame.origin.y;
        current = state.superview;
    }
    None
}

fn radii_of(view: Id, shape: &Shape) -> [f64; 4] {
    let size = view_state(view).frame.size;
    let largest = (size.width.min(size.height) / 2.0).max(0.0);
    if let Some(maximum) = shape.capsule {
        let radius = if maximum >= 0.0 { largest.min(maximum) } else { largest };
        return [radius; 4];
    }
    let container = shape
        .corners
        .iter()
        .any(|corner| matches!(corner, Corner::Concentric(_)))
        .then(|| container_of(view))
        .flatten();
    std::array::from_fn(|place| {
        let radius = match shape.corners[place] {
            Corner::Square => 0.0,
            Corner::Fixed(radius) => radius,
            Corner::Concentric(minimum) => {
                let around = container.map_or(0.0, |(around, frame)| {
                    let outer = view_state(around).frame.size;
                    let across = if place % 2 == 0 {
                        frame.origin.x
                    } else {
                        outer.width - frame.origin.x - frame.size.width
                    };
                    let down = if place < 2 {
                        frame.origin.y
                    } else {
                        outer.height - frame.origin.y - frame.size.height
                    };
                    radius_at(around, place) - across.min(down).max(0.0)
                });
                around.max(minimum)
            }
        };
        radius.clamp(0.0, largest)
    })
}

/// The largest radius that views of the same group in the same container work out.
fn shared_radius(view: Id, name: &str, own: f64) -> f64 {
    let parent = view_state(view).superview;
    let others: Vec<(Id, Shape)> = tracked()
        .iter()
        .flatten()
        .filter(|(&other, tracked)| other != view && tracked.shape.sharing.as_deref() == Some(name))
        .map(|(&other, tracked)| (other, tracked.shape.clone()))
        .collect();
    others
        .into_iter()
        .filter(|(other, _)| view_state(*other).superview == parent)
        .flat_map(|(other, shape)| radii_of(other, &shape))
        .fold(own, f64::max)
}

/// Works the radii out again and puts them on the layer if they changed.
pub(super) fn apply(view: Id) {
    let Some((shape, given)) = tracked().as_ref().and_then(|all| all.get(&view)).map(|tracked| {
        (
            tracked.shape.clone(),
            tracked.by_default.then_some(tracked.applied).flatten(),
        )
    }) else {
        return;
    };
    if let Some(applied) = given {
        let now = ask::<f64>(runtime::send(view, "layer", &[]), "cornerRadius");
        if now != applied.into_iter().fold(0.0, f64::max) {
            return forget(view);
        }
    }
    let mut radii = radii_of(view, &shape);
    if let Some(name) = shape.sharing.as_deref() {
        let largest = radii.iter().copied().fold(0.0, f64::max);
        let shared = shared_radius(view, name, largest);
        radii = radii.map(|radius| if radius > 0.0 { shared } else { 0.0 });
    }
    let different = radii
        .iter()
        .any(|&radius| radius != 0.0 && radius != radii.iter().copied().fold(0.0, f64::max));
    {
        let mut all = tracked();
        let Some(tracked) = all.as_mut().and_then(|all| all.get_mut(&view)) else {
            return;
        };
        // A path mask has to follow the size; a single radius follows it by itself.
        if tracked.applied == Some(radii) && !different {
            return;
        }
        tracked.applied = Some(radii);
    }
    put_on_layer(view, radii, different);
}

fn put_on_layer(view: Id, radii: [f64; 4], different: bool) {
    let layer = runtime::send(view, "layer", &[]);
    let ours = property_get(view, MASK).unwrap_or(0) as Id;
    let theirs = runtime::send(layer, "mask", &[]);
    if different && (theirs == 0 || theirs == ours) {
        let size = view_state(view).frame.size;
        let mask = match ours {
            0 => {
                let made = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
                property_set_object(view, MASK, made);
                made
            }
            mask => mask,
        };
        send_struct(mask, "setFrame:", Rect::new(0.0, 0.0, size.width, size.height));
        let path = rounded_path(Rect::new(0.0, 0.0, size.width, size.height), radii);
        runtime::send(mask, "setPath:", &[runtime::send(path, "CGPath", &[])]);
        send_struct(layer, "setCornerRadius:", 0.0_f64);
        runtime::send(layer, "setMask:", &[mask]);
        return;
    }
    if ours != 0 {
        if theirs == ours {
            runtime::send(layer, "setMask:", &[0]);
        }
        property_set_object(view, MASK, 0);
    }
    let radius = radii.iter().copied().fold(0.0, f64::max);
    let rounded = radii
        .iter()
        .zip(CORNER_BITS)
        .filter(|(&corner, _)| corner > 0.0)
        .fold(0, |bits, (_, bit)| bits | bit);
    send_struct(layer, "setCornerRadius:", radius);
    let bits = if radius > 0.0 {
        rounded
    } else {
        usize::from(layers::TOP_LEFT | layers::TOP_RIGHT | layers::BOTTOM_LEFT | layers::BOTTOM_RIGHT)
    };
    runtime::send(layer, "setMaskedCorners:", &[bits]);
}

/// A rectangle with its own radius at each corner, as a `UIBezierPath`.
pub(in crate::apple::screens) fn rounded_path(rect: Rect, radii: [f64; 4]) -> Id {
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    let [top_left, top_right, bottom_left, bottom_right] = radii;
    let (left, top) = (rect.origin.x, rect.origin.y);
    let (right, bottom) = (left + rect.size.width, top + rect.size.height);
    let point = |x, y| Point { x, y };
    // A quarter circle's curve handles reach this share of the radius.
    const HANDLE: f64 = 0.552_284_75;
    let curve = |end: Point, first: Point, second: Point| {
        let selector = runtime::sel("addCurveToPoint:controlPoint1:controlPoint2:");
        if let Some(found) = runtime::imp_for(path, selector) {
            // SAFETY: the method takes three points.
            let add: extern "C" fn(Id, Sel, Point, Point, Point) = unsafe { std::mem::transmute(found) };
            add(path, selector, end, first, second);
        }
    };
    send_struct(path, "moveToPoint:", point(left + top_left, top));
    send_struct(path, "addLineToPoint:", point(right - top_right, top));
    let reach = |radius: f64| radius * (1.0 - HANDLE);
    curve(
        point(right, top + top_right),
        point(right - reach(top_right), top),
        point(right, top + reach(top_right)),
    );
    send_struct(path, "addLineToPoint:", point(right, bottom - bottom_right));
    curve(
        point(right - bottom_right, bottom),
        point(right, bottom - reach(bottom_right)),
        point(right - reach(bottom_right), bottom),
    );
    send_struct(path, "addLineToPoint:", point(left + bottom_left, bottom));
    curve(
        point(left, bottom - bottom_left),
        point(left + reach(bottom_left), bottom),
        point(left, bottom - reach(bottom_left)),
    );
    send_struct(path, "addLineToPoint:", point(left, top + top_left));
    curve(
        point(left + top_left, top),
        point(left, top + reach(top_left)),
        point(left + reach(top_left), top),
    );
    runtime::send(path, "closePath", &[]);
    path
}

/// Follows views whose size or place changed since their corners were worked out.
pub(super) fn settle() {
    let views: Vec<Id> = tracked().iter().flatten().map(|(&view, _)| view).collect();
    for view in views {
        if window_of(view) != 0 {
            apply(view);
        }
    }
}

fn forget(object: Id) {
    if let Some(all) = tracked().as_mut() {
        all.remove(&object);
    }
}
