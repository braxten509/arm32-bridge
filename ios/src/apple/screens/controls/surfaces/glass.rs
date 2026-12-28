//! `UIGlassEffect` and `UIGlassContainerEffect`: glass that shows what is behind it, and glass that flows together.
//!
//! Used by `super` and `controls::visual_effects`. Uses `super::{corners, motion}`, `graphics::{geometry,
//! layers}`, `screens::views`, `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, showing and taking away one view's glass, the press of interactive
//! glass, following sizes, and the container that draws close pieces as one.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};

use super::corners::{self, Shape};
use super::motion;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::{send_struct, show_material, Material};
use crate::apple::screens::controls::color_of as colored;
use crate::apple::screens::controls::helpers::{get_id, new_view_named};
use crate::apple::screens::views::{view_state, window_of};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;
/// `UIGlassEffectStyleClear`.
const CLEAR: isize = 1;
const GREY_STEPS: usize = 17;
/// How much colour of a tint lies over the glass.
const TINT_SHARE: f64 = 0.55;

const TINT: &str = "glassTintLayer";
const PRESS: &str = "glassPress";
const HELD: &str = "glassHeld";
const IN_CONTAINER: &str = "glassInContainer";
const MERGED: &str = "glassMergeView";
const MERGE_LINK: &str = "glassMergeLink";
const MERGE_SEEN: &str = "glassMergeSeen";

/// The views that show glass, so their tint layers follow their sizes.
static GLASS_VIEWS: Mutex<BTreeSet<Id>> = Mutex::new(BTreeSet::new());

fn glass_views() -> MutexGuard<'static, BTreeSet<Id>> {
    GLASS_VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    runtime::on_object_finished(forget);
    let glass = define_class("UIGlassEffect", "UIVisualEffect", OBJECT_SIZE);
    class_methods(glass, &[("effectWithStyle:", with_style as usize)]);
    methods(
        glass,
        &[
            ("style", style_of as usize),
            ("tintColor", tint_color as usize),
            ("setTintColor:", set_tint_color as usize),
            ("isInteractive", interactive as usize),
            ("interactive", interactive as usize),
            ("setInteractive:", set_interactive as usize),
            ("copyWithZone:", copy_glass as usize),
            ("copy", copy_glass_plain as usize),
        ],
    );
    let container = define_class("UIGlassContainerEffect", "UIVisualEffect", OBJECT_SIZE);
    methods(
        container,
        &[
            ("spacing", spacing as usize),
            ("setSpacing:", set_spacing as usize),
            ("copyWithZone:", copy_container as usize),
            ("copy", copy_container_plain as usize),
        ],
    );
    methods(
        runtime::class_named("UIVisualEffectView"),
        &[
            ("_glassPressed:", pressed as usize),
            ("_glassMerge:", merge_frame as usize),
        ],
    );
}

// ----- The effects -----

extern "C" fn with_style(class: Class, _: Sel, style: isize) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set(made, "glassStyle", style as u64);
    counted::autorelease(made)
}

extern "C" fn style_of(this: Id, _: Sel) -> isize {
    property_get(this, "glassStyle").unwrap_or(0) as isize
}

extern "C" fn tint_color(this: Id, _: Sel) -> Id {
    get_id(this, "tintColor")
}

extern "C" fn set_tint_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "tintColor", color);
}

extern "C" fn interactive(this: Id, _: Sel) -> bool {
    property_get(this, "interactive").unwrap_or(0) != 0
}

extern "C" fn set_interactive(this: Id, _: Sel, value: u8) {
    property_set(this, "interactive", u64::from(value & 1));
}

fn glass_copy(this: Id) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::alloc_instance(class);
    property_set(made, "glassStyle", property_get(this, "glassStyle").unwrap_or(0));
    property_set(made, "interactive", property_get(this, "interactive").unwrap_or(0));
    property_set_object(made, "tintColor", get_id(this, "tintColor"));
    made
}

extern "C" fn copy_glass(this: Id, _: Sel, _zone: usize) -> Id {
    glass_copy(this)
}

extern "C" fn copy_glass_plain(this: Id, _: Sel) -> Id {
    glass_copy(this)
}

extern "C" fn spacing(this: Id, _: Sel) -> f64 {
    property_get(this, "spacing").map_or(0.0, f64::from_bits)
}

extern "C" fn set_spacing(this: Id, _: Sel, spacing: f64) {
    property_set(this, "spacing", spacing.max(0.0).to_bits());
}

fn container_copy(this: Id) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::alloc_instance(class);
    property_set(made, "spacing", property_get(this, "spacing").unwrap_or(0));
    made
}

extern "C" fn copy_container(this: Id, _: Sel, _zone: usize) -> Id {
    container_copy(this)
}

extern "C" fn copy_container_plain(this: Id, _: Sel) -> Id {
    container_copy(this)
}

pub(crate) fn is_glass(effect: Id) -> bool {
    effect != 0 && runtime::is_kind_of(effect, runtime::class_named("UIGlassEffect"))
}

pub(crate) fn is_container(effect: Id) -> bool {
    effect != 0 && runtime::is_kind_of(effect, runtime::class_named("UIGlassContainerEffect"))
}

// ----- A view's glass -----

/// Puts one lasting piece of the usual glass of our own bars and boxes behind what `parent` shows, kept under
/// `key`: its place, its corners, and no touches of its own.
pub(in crate::apple::screens::controls) fn keep_panel(parent: Id, key: &'static str, frame: Rect, radius: f64) -> Id {
    let view = match get_id(parent, key) {
        0 => {
            let made = new_view_named("UIVisualEffectView", frame);
            runtime::send(made, "setUserInteractionEnabled:", &[0]);
            runtime::send(parent, "insertSubview:atIndex:", &[made, 0]);
            property_set_object(parent, key, made);
            counted::release(made);
            made
        }
        view => view,
    };
    fit_panel(view, frame, radius);
    view
}

/// Gives a lasting piece of glass its place and corners, and its glass the first time.
pub(in crate::apple::screens::controls) fn fit_panel(view: Id, frame: Rect, radius: f64) {
    send_struct(view, "setFrame:", frame);
    send_struct(runtime::send(view, "layer", &[]), "setCornerRadius:", radius);
    // The effect is copied when set, so it is set once and only the tint follows later changes of size.
    if get_id(view, "effect") == 0 {
        let class = runtime::class_named("UIGlassEffect");
        runtime::send(view, "setEffect:", &[runtime::send(class, "effectWithStyle:", &[0])]);
    }
    size_tint(view);
}

/// The material glass makes of what is behind it, in the light or dark look.
fn material(style: isize, dark: bool) -> (f64, Material) {
    let (radius, scale, lift) = match (style == CLEAR, dark) {
        (true, false) => (3.0, 0.9, 0.08),
        (true, true) => (3.0, 0.82, 0.02),
        (false, false) => (9.0, 0.5, 0.47),
        (false, true) => (9.0, 0.42, 0.09),
    };
    let greys = (0..GREY_STEPS)
        .map(|step| (step as f32 / (GREY_STEPS - 1) as f32) * scale + lift)
        .map(|grey: f32| grey.min(1.0))
        .collect();
    let material = Material {
        greys,
        strength: 1.6,
        first: true,
    };
    (radius, material)
}

/// Shows `effect`'s glass on `view`, whose layer the glass is.
pub(crate) fn show(view: Id, effect: Id, dark: bool) {
    glass_views().insert(view);
    let layer = runtime::send(view, "layer", &[]);
    let merged = property_get(view, IN_CONTAINER).unwrap_or(0) != 0;
    if merged {
        show_material(layer, None);
    } else {
        let (radius, material) = material(style_of(effect, 0), dark);
        show_material(layer, Some((radius, &material)));
    }
    let own_radius = crate::apple::shared::asking::ask::<f64>(layer, "cornerRadius");
    if !corners::has_shape(view) && own_radius == 0.0 {
        corners::set_default_shape(view, Shape::capsule());
    }
    let tint_layer = match get_id(view, TINT) {
        0 => {
            let made = runtime::send(runtime::class_named("CALayer"), "layer", &[]);
            runtime::send(layer, "insertSublayer:atIndex:", &[made, 0]);
            property_set_object(view, TINT, made);
            made
        }
        layer => layer,
    };
    dress_tint(tint_layer, get_id(effect, "tintColor"), dark, merged);
    size_tint(view);
    watch_presses(view, property_get(effect, "interactive").unwrap_or(0) != 0);
}

/// The colour over the glass and the light catching its edge.
fn dress_tint(layer: Id, tint: Id, dark: bool, merged: bool) {
    let fill = match tint {
        0 => 0,
        tint => runtime::send(with_alpha(tint, alpha_of(tint) * TINT_SHARE), "CGColor", &[]),
    };
    runtime::send(layer, "setBackgroundColor:", &[fill]);
    let edge = if dark { 0.18 } else { 0.45 };
    let edge = colored([1.0, 1.0, 1.0, edge]);
    runtime::send(layer, "setBorderColor:", &[runtime::send(edge, "CGColor", &[])]);
    send_struct(layer, "setBorderWidth:", if merged { 0.0_f64 } else { 0.75 });
}

fn alpha_of(color: Id) -> f64 {
    let cg_color = runtime::send(color, "CGColor", &[]);
    crate::apple::graphics::drawing::color_rgba(cg_color).map_or(1.0, |rgba| rgba[3])
}

/// `color` with another alpha.
pub(super) fn with_alpha(color: Id, alpha: f64) -> Id {
    let selector = runtime::sel("colorWithAlphaComponent:");
    let Some(found) = runtime::imp_for(color, selector) else {
        return color;
    };
    // SAFETY: the method takes one floating-point number and answers a colour.
    let with: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
    with(color, selector, alpha)
}

/// Fits the tint to the view and its corners.
fn size_tint(view: Id) {
    let layer = get_id(view, TINT);
    if layer == 0 {
        return;
    }
    let size = view_state(view).frame.size;
    let radius = corners::radius_at(view, 0);
    send_struct(layer, "setFrame:", Rect::new(0.0, 0.0, size.width, size.height));
    send_struct(layer, "setCornerRadius:", radius);
}

/// Takes the glass away again.
pub(crate) fn remove(view: Id) {
    glass_views().remove(&view);
    let layer = get_id(view, TINT);
    if layer != 0 {
        runtime::send(layer, "removeFromSuperlayer", &[]);
        property_set_object(view, TINT, 0);
    }
    watch_presses(view, false);
    corners::drop_default_shape(view);
    stop_merging(view);
}

// ----- Interactive glass -----

fn watch_presses(view: Id, wanted: bool) {
    let known = get_id(view, PRESS);
    if wanted && known == 0 {
        let recognizer = runtime::send(runtime::class_named("UILongPressGestureRecognizer"), "alloc", &[]);
        let action = runtime::sel("_glassPressed:");
        let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[view, action]);
        send_struct(recognizer, "setMinimumPressDuration:", 0.0_f64);
        runtime::send(recognizer, "setCancelsTouchesInView:", &[0]);
        runtime::send(view, "addGestureRecognizer:", &[recognizer]);
        property_set_object(view, PRESS, recognizer);
        counted::release(recognizer);
    } else if !wanted && known != 0 {
        runtime::send(view, "removeGestureRecognizer:", &[known]);
        property_set_object(view, PRESS, 0);
    }
}

/// The glass swells under the finger and settles again.
extern "C" fn pressed(this: Id, _: Sel, recognizer: Id) {
    const BEGAN: usize = 1;
    const CHANGED: usize = 2;
    let down = matches!(runtime::send(recognizer, "state", &[]), BEGAN | CHANGED);
    let was_down = property_get(this, HELD).unwrap_or(0) != 0;
    if down == was_down {
        return;
    }
    property_set(this, HELD, u64::from(down));
    let layer = runtime::send(this, "layer", &[]);
    let (from, to) = if down { (1.0, 1.05) } else { (1.05, 1.0) };
    motion::scale_layer(layer, from, to, down);
}

// ----- Following sizes and containers -----

/// Fits every piece of glass to its view's size, and starts or stops merging.
pub(super) fn settle() {
    let views: Vec<Id> = glass_views().iter().copied().collect();
    for view in views {
        if window_of(view) != 0 {
            size_tint(view);
        }
    }
}

/// Starts drawing a container's close pieces of glass as one.
pub(crate) fn start_merging(view: Id) {
    if get_id(view, MERGE_LINK) != 0 {
        return;
    }
    let class = runtime::class_named("CADisplayLink");
    let link = runtime::send(
        class,
        "displayLinkWithTarget:selector:",
        &[view, runtime::sel("_glassMerge:")],
    );
    let run_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
    let mode = crate::apple::core_data::string::hand_out("kCFRunLoopCommonModes");
    runtime::send(link, "addToRunLoop:forMode:", &[run_loop, mode]);
    property_set_object(view, MERGE_LINK, link);
}

fn stop_merging(view: Id) {
    let link = get_id(view, MERGE_LINK);
    if link == 0 {
        return;
    }
    runtime::send(link, "invalidate", &[]);
    property_set_object(view, MERGE_LINK, 0);
    let merged = get_id(view, MERGED);
    if merged != 0 {
        runtime::send(merged, "removeFromSuperview", &[]);
        property_set_object(view, MERGED, 0);
    }
}

/// The glass pieces below `view`, with their rectangles in the coordinates of `view`'s content.
fn pieces(view: Id, origin: Point, found: &mut Vec<(Id, Rect)>, depth: usize) {
    for &child in &view_state(view).subviews {
        let state = view_state(child);
        let frame = state.frame;
        let at = Point {
            x: origin.x + frame.origin.x,
            y: origin.y + frame.origin.y,
        };
        let effect = if runtime::is_kind_of(child, runtime::class_named("UIVisualEffectView")) {
            get_id(child, "effect")
        } else {
            0
        };
        let hidden = runtime::send(child, "isHidden", &[]) & 0xFF != 0;
        if is_glass(effect) && !hidden {
            found.push((child, Rect::new(at.x, at.y, frame.size.width, frame.size.height)));
        } else if depth < 8 && !hidden {
            let inner = Point {
                x: at.x - state.bounds_origin.x,
                y: at.y - state.bounds_origin.y,
            };
            pieces(child, inner, found, depth + 1);
        }
    }
}

extern "C" fn merge_frame(this: Id, _: Sel, _link: Id) {
    let effect = get_id(this, "effect");
    if !is_container(effect) || window_of(this) == 0 {
        return;
    }
    let content = get_id(this, "effectContent");
    let mut found = Vec::new();
    pieces(content, Point::default(), &mut found, 0);
    let reach = spacing(effect, 0);
    let radii: Vec<f64> = found.iter().map(|&(piece, _)| corners::radius_at(piece, 0)).collect();
    let seen = found
        .iter()
        .zip(&radii)
        .fold(reach.to_bits(), |sum, ((piece, place), radius)| {
            [
                place.origin.x,
                place.origin.y,
                place.size.width,
                place.size.height,
                *radius,
            ]
            .iter()
            .fold(sum.rotate_left(3) ^ *piece as u64, |sum, value| {
                sum.rotate_left(11) ^ value.to_bits()
            })
        });
    if property_get(this, MERGE_SEEN) == Some(seen) {
        return;
    }
    property_set(this, MERGE_SEEN, seen);
    for &(piece, _) in &found {
        if property_get(piece, IN_CONTAINER).unwrap_or(0) == 0 {
            property_set(piece, IN_CONTAINER, 1);
            runtime::send(piece, "setEffect:", &[get_id(piece, "effect")]);
        }
    }
    draw_merged(this, content, &found, &radii, reach);
}

/// One glass under all the pieces, cut to them and to the necks between close ones.
fn draw_merged(view: Id, content: Id, found: &[(Id, Rect)], radii: &[f64], reach: f64) {
    let size = view_state(view).frame.size;
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let merged = match get_id(view, MERGED) {
        0 => {
            let made = new_view_named("UIView", whole);
            runtime::send(made, "setUserInteractionEnabled:", &[0]);
            runtime::send(view, "insertSubview:belowSubview:", &[made, content]);
            property_set_object(view, MERGED, made);
            counted::release(made);
            made
        }
        merged => merged,
    };
    send_struct(merged, "setFrame:", whole);
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    for (&(_, place), &radius) in found.iter().zip(radii) {
        let one = corners::rounded_path(place, [radius; 4]);
        runtime::send(path, "appendPath:", &[one]);
    }
    for (first, &(_, one)) in found.iter().enumerate() {
        for &(_, other) in found.iter().skip(first + 1) {
            if let Some(neck) = neck_between(one, other, reach) {
                runtime::send(path, "appendPath:", &[neck]);
            }
        }
    }
    let layer = runtime::send(merged, "layer", &[]);
    let dark = crate::apple::screens::controls::visual_effects::is_dark(view);
    let (radius, material) = material(0, dark);
    show_material(layer, Some((radius, &material)));
    let mask = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    send_struct(mask, "setFrame:", whole);
    runtime::send(mask, "setPath:", &[runtime::send(path, "CGPath", &[])]);
    runtime::send(layer, "setMask:", &[mask]);
    let shown = if found.is_empty() { 1 } else { 0 };
    runtime::send(merged, "setHidden:", &[shown]);
}

/// The waist that joins two pieces closer than `reach`: thinner the farther apart they are.
fn neck_between(one: Rect, other: Rect, reach: f64) -> Option<Id> {
    let middle = |rect: Rect| Point {
        x: rect.origin.x + rect.size.width / 2.0,
        y: rect.origin.y + rect.size.height / 2.0,
    };
    let gap = |low: f64, length: f64, other_low: f64, other_length: f64| {
        (other_low - low - length).max(low - other_low - other_length).max(0.0)
    };
    let apart = gap(one.origin.x, one.size.width, other.origin.x, other.size.width).hypot(gap(
        one.origin.y,
        one.size.height,
        other.origin.y,
        other.size.height,
    ));
    if reach <= 0.0 || apart >= reach {
        return None;
    }
    let (from, to) = (middle(one), middle(other));
    let length = (to.x - from.x).hypot(to.y - from.y);
    if length <= 0.0 {
        return None;
    }
    let sideways = Point {
        x: -(to.y - from.y) / length,
        y: (to.x - from.x) / length,
    };
    let smallest = |size: Size| size.width.min(size.height);
    let share = 1.0 - apart / reach;
    let half = smallest(one.size).min(smallest(other.size)) * 0.45;
    let waist = half * share;
    let shifted = |point: Point, amount: f64| Point {
        x: point.x + sideways.x * amount,
        y: point.y + sideways.y * amount,
    };
    let center = Point {
        x: (from.x + to.x) / 2.0,
        y: (from.y + to.y) / 2.0,
    };
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    let selector = runtime::sel("addQuadCurveToPoint:controlPoint:");
    let curve = |end: Point, control: Point| {
        if let Some(found) = runtime::imp_for(path, selector) {
            // SAFETY: the method takes two points.
            let add: extern "C" fn(Id, Sel, Point, Point) = unsafe { std::mem::transmute(found) };
            add(path, selector, end, control);
        }
    };
    send_struct(path, "moveToPoint:", shifted(from, -half));
    curve(shifted(to, -half), shifted(center, -waist));
    send_struct(path, "addLineToPoint:", shifted(to, half));
    curve(shifted(from, half), shifted(center, waist));
    runtime::send(path, "closePath", &[]);
    Some(path)
}

fn forget(object: Id) {
    glass_views().remove(&object);
}
