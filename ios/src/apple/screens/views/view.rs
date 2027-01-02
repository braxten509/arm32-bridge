//! `UIView` state storage, properties, frame/bounds/center/transform geometry, and registration.
//!
//! Used by `views::mod`, sibling view submodules (`screen`, `layout`, `hierarchy`, `animations`,
//! `transitions`, `window`, `controller`, `presentation`, `image_view`, `application`), other
//! `screens` modules, `graphics::{layers, pictures}`, and `media`.
//!
//! Uses `super::{animations, hierarchy, layout, screen, transitions}`, `crate::apple::core_data::changes`,
//! `crate::apple::graphics::{geometry, layers}`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple::screens::controls`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `ViewState`, public state accessors and geometry message helpers,
//! `register`, property accessors, layer creation, and geometry Objective-C methods.

use super::animations::{self, block_lays_out, will_change};
use super::hierarchy;
use super::layout::{self, has_screen_scale, lay_out_tree, resized_view};
use super::screen::screen_points;
use super::state::{view_frame, view_state, view_state_mut};
use super::transitions;
use crate::apple::graphics::geometry::{Point, Rect, Transform, IDENTITY};
use crate::apple::graphics::layers;
use crate::apple::screens::controls::{geometry_changed, offset_changed, relayout_holding_stack};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
use crate::apple::shared::stubs::{ignore_bool, ignore_object, return_false_for_object, return_nothing};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const VIEW_INSTANCE_SIZE: usize = 16;

/// Registers `UIView` and attaches class and instance methods across view submodules.
pub(super) fn register() {
    let view = define_class("UIView", "UIResponder", VIEW_INSTANCE_SIZE);
    class_methods(view, &[("layerClass", layer_class as usize)]);
    animations::register_class_methods(view);
    transitions::register_class_methods(view);
    methods(
        view,
        &[
            ("initWithFrame:", view_init_with_frame as usize),
            ("init", view_init as usize),
            // Move hooks: UIView's own do nothing (see hierarchy::attach and window::take_out).
            ("willMoveToSuperview:", ignore_object as usize),
            ("didMoveToSuperview", return_nothing as usize),
            ("willMoveToWindow:", ignore_object as usize),
            ("didMoveToWindow", return_nothing as usize),
            ("didAddSubview:", ignore_object as usize),
            ("willRemoveSubview:", ignore_object as usize),
            ("frame", view_frame as usize),
            ("setFrame:", view_set_frame as usize),
            ("bounds", view_bounds as usize),
            ("setBounds:", view_set_bounds as usize),
            ("center", view_center as usize),
            ("setCenter:", view_set_center as usize),
            ("transform", view_transform as usize),
            ("setTransform:", view_set_transform as usize),
            ("layer", view_layer as usize),
            ("isHidden", view_hidden as usize),
            ("setHidden:", view_set_hidden as usize),
            ("alpha", view_alpha as usize),
            ("setAlpha:", view_set_alpha as usize),
            ("isUserInteractionEnabled", view_user_interaction as usize),
            ("setUserInteractionEnabled:", view_set_user_interaction as usize),
            ("isMultipleTouchEnabled", view_multiple_touch as usize),
            ("setMultipleTouchEnabled:", view_set_multiple_touch as usize),
            ("isExclusiveTouch", view_exclusive_touch as usize),
            ("setExclusiveTouch:", view_set_exclusive_touch as usize),
            ("isOpaque", view_opaque as usize),
            ("setOpaque:", view_set_opaque as usize),
            ("clipsToBounds", view_clips as usize),
            ("setClipsToBounds:", view_set_clips as usize),
            ("tag", view_tag as usize),
            ("setTag:", view_set_tag as usize),
            ("autoresizingMask", view_autoresizing as usize),
            ("setAutoresizingMask:", view_set_autoresizing as usize),
            ("autoresizesSubviews", view_autoresizes as usize),
            ("setAutoresizesSubviews:", view_set_autoresizes as usize),
            ("contentMode", view_content_mode as usize),
            ("setContentMode:", view_set_content_mode as usize),
            ("backgroundColor", view_background as usize),
            ("setBackgroundColor:", view_set_background as usize),
            ("contentScaleFactor", view_content_scale as usize),
            ("setContentScaleFactor:", view_set_content_scale as usize),
            ("endEditing:", return_false_for_object as usize),
            ("setClearsContextBeforeDrawing:", ignore_bool as usize),
        ],
    );
    hierarchy::register_methods(view);
    layout::register_methods(view);
}

/// Sends a method taking a `CGPoint` (`setCenter:`) so game overrides run.
pub(super) fn send_point(view: Id, name: &str, point: Point) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(view, selector) {
        let function: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(implementation) };
        function(view, selector, point);
    }
}

/// Sends a method taking a `CGAffineTransform` (`setTransform:`) so game overrides run.
pub(super) fn send_transform(view: Id, name: &str, transform: Transform) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(view, selector) {
        let function: extern "C" fn(Id, Sel, Transform) = unsafe { std::mem::transmute(implementation) };
        function(view, selector, transform);
    }
}

/// Gives a view's layer its scale through `-setContentsScale:`, as UIKit does.
///
/// A layer class of the game's may override it, to pass the scale on to a layer inside it.
pub(super) fn send_layer_scale(layer: Id, scale: f64) {
    let selector = runtime::sel("setContentsScale:");
    if let Some(implementation) = runtime::imp_for(layer, selector) {
        let function: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
        function(layer, selector, scale);
    }
}

/// Makes the view's layer, with the screen's scale where Apple's views start with it.
pub(super) fn make_layer_for(view: Id) {
    let class = lock().class_of(view);
    let layer_class = runtime::send(class, "layerClass", &[]);
    let layer = runtime::send(runtime::send(layer_class, "alloc", &[]), "init", &[]);
    property_set(layer, "delegate", view as u64);
    view_state_mut(view).layer = layer;
    if has_screen_scale(view) {
        send_layer_scale(layer, screen_points().2);
    }
}

pub(super) extern "C" fn view_hidden(this: Id, _selector: Sel) -> bool {
    property_get(this, "hidden").map(|value| value != 0).unwrap_or(false)
}

pub(super) extern "C" fn view_set_hidden(this: Id, _selector: Sel, value: u8) {
    property_set(this, "hidden", (value != 0) as u64);
    relayout_holding_stack(this);
}

pub(super) extern "C" fn view_alpha(this: Id, _selector: Sel) -> f64 {
    property_get(this, "alpha").map(f64::from_bits).unwrap_or(1.0)
}

pub(super) extern "C" fn view_set_alpha(this: Id, _selector: Sel, value: f64) {
    will_change(this, "opacity");
    property_set(this, "alpha", value.to_bits());
}

pub(super) extern "C" fn view_autoresizing(this: Id, _selector: Sel) -> isize {
    property_get(this, "autoresizing")
        .map(|value| value as isize)
        .unwrap_or(0)
}

pub(super) extern "C" fn view_content_mode(this: Id, _selector: Sel) -> isize {
    property_get(this, "contentMode")
        .map(|value| value as isize)
        .unwrap_or(0)
}

pub(super) extern "C" fn view_background(this: Id, _selector: Sel) -> Id {
    property_get(this, "background").unwrap_or(0) as Id
}

pub(super) extern "C" fn view_set_background(this: Id, _selector: Sel, color: Id) {
    will_change(this, "backgroundColor");
    property_set_held(this, "background", color);
}

pub(super) extern "C" fn view_init_with_frame(this: Id, _selector: Sel, frame: Rect) -> Id {
    let state = view_state_mut(this);
    state.frame = frame.standard();
    state.bounds_origin = Rect::new(0.0, 0.0, frame.size.width, frame.size.height)
        .standard()
        .origin;
    make_layer_for(this);
    super::first_settings::give(this);
    this
}

/// Updates frame while keeping any non-identity transform intact, as Core Animation does.
pub(super) extern "C" fn view_set_frame(this: Id, _selector: Sel, frame: Rect) {
    let frame = frame.standard();
    will_change(this, "position");
    will_change(this, "bounds");
    let anchor = layers::view_anchor(this);
    let (old_frame, transform, layer) = {
        let state = view_state(this);
        (state.frame, state.transform, state.layer)
    };
    let old = old_frame.size;
    let next_frame = if transform == IDENTITY {
        frame
    } else {
        let (size, center) = layers::place_in_frame(old, anchor, transform, frame);
        Rect {
            origin: Point {
                x: center.x - size.width * anchor.x,
                y: center.y - size.height * anchor.y,
            },
            size,
        }
    };
    let old_position = Point {
        x: old_frame.origin.x + old.width * anchor.x,
        y: old_frame.origin.y + old.height * anchor.y,
    };
    let new_position = Point {
        x: next_frame.origin.x + next_frame.size.width * anchor.x,
        y: next_frame.origin.y + next_frame.size.height * anchor.y,
    };
    let keys: &[&str] = match (next_frame.size != old, new_position != old_position) {
        (true, true) => &["bounds", "position", "frame"],
        (true, false) => &["bounds", "frame"],
        (false, true) => &["position", "frame"],
        (false, false) => &["frame"],
    };
    layers::notify_change(layer, keys, || {
        view_state_mut(this).frame = next_frame;
    });
    let new = next_frame.size;
    geometry_changed(this);
    if old != new {
        resized_view(this, old);
        // UIViewAnimationOptionLayoutSubviews: laid out inside the block.
        if block_lays_out() {
            lay_out_tree(this, 0);
        }
    }
}

pub(super) extern "C" fn view_bounds(this: Id, _selector: Sel) -> Rect {
    let state = view_state(this);
    Rect {
        origin: state.bounds_origin,
        size: state.frame.size,
    }
}

/// Returns the view's center (its layer's anchor position in superview coordinates).
pub(super) extern "C" fn view_center(this: Id, _selector: Sel) -> Point {
    let anchor = layers::view_anchor(this);
    let frame = view_state(this).frame;
    Point {
        x: frame.origin.x + frame.size.width * anchor.x,
        y: frame.origin.y + frame.size.height * anchor.y,
    }
}

pub(super) extern "C" fn view_set_center(this: Id, _selector: Sel, center: Point) {
    will_change(this, "position");
    let anchor = layers::view_anchor(this);
    let layer = view_state(this).layer;
    layers::notify_change(layer, &["position", "frame"], || {
        let state = view_state_mut(this);
        state.frame.origin = Point {
            x: center.x - state.frame.size.width * anchor.x,
            y: center.y - state.frame.size.height * anchor.y,
        };
    });
    geometry_changed(this);
}

pub(super) extern "C" fn view_set_transform(this: Id, _selector: Sel, transform: Transform) {
    will_change(this, "transform");
    view_state_mut(this).transform = transform;
    // As UIKit's: the layer's whole transform becomes this one (no perspective left).
    layers::view_transform_set(this, transform);
}

pub(super) extern "C" fn view_layer(this: Id, _selector: Sel) -> Id {
    if view_state(this).layer == 0 {
        make_layer_for(this);
    }
    view_state(this).layer
}

define_property!(
    view_user_interaction,
    view_set_user_interaction,
    "userInteraction",
    bool,
    true
);
define_property!(
    view_multiple_touch,
    view_set_multiple_touch,
    "multipleTouch",
    bool,
    false
);
define_property!(
    view_exclusive_touch,
    view_set_exclusive_touch,
    "exclusiveTouch",
    bool,
    false
);
define_property!(view_opaque, view_set_opaque, "opaque", bool, true);
define_property!(view_clips, view_set_clips, "clips", bool, false);
define_property!(view_tag, view_set_tag, "tag", isize, 0);
define_property!(view_autoresizes, view_set_autoresizes, "autoresizes", bool, true);

extern "C" fn view_set_autoresizing(this: Id, _selector: Sel, value: isize) {
    property_set(this, "autoresizing", value as u64);
}

extern "C" fn view_set_content_mode(this: Id, _selector: Sel, value: isize) {
    property_set(this, "contentMode", value as u64);
}

/// The view's scale is its layer's.
pub(super) extern "C" fn view_content_scale(this: Id, _selector: Sel) -> f64 {
    property_get(view_layer(this, 0), "contentsScale").map_or(1.0, f64::from_bits)
}

/// The view's `contentScaleFactor`: how many pixels one of its points is.
pub fn content_scale(view: Id) -> f64 {
    view_content_scale(view, 0)
}

extern "C" fn view_set_content_scale(this: Id, selector: Sel, value: f64) {
    let value = if value > 0.0 { value } else { 1.0 };
    send_layer_scale(view_layer(this, selector), value);
}

extern "C" fn layer_class(_class: Class, _selector: Sel) -> Class {
    runtime::class_named("CALayer")
}

extern "C" fn view_init(this: Id, _selector: Sel) -> Id {
    let frame = Rect::default();
    let selector = runtime::sel("initWithFrame:");
    let implementation = runtime::imp_for(this, selector).unwrap();
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    function(this, selector, frame)
}

/// Updates bounds while keeping the view's center (layer anchor position) fixed.
pub(super) extern "C" fn view_set_bounds(this: Id, _selector: Sel, bounds: Rect) {
    will_change(this, "bounds");
    let center = view_center(this, 0);
    let anchor = layers::view_anchor(this);
    let (old, layer) = {
        let state = view_state(this);
        (state.frame.size, state.layer)
    };
    let keys: &[&str] = if old != bounds.size {
        &["bounds", "frame"]
    } else {
        &["bounds"]
    };
    let scrolled = layers::notify_change(layer, keys, || {
        let state = view_state_mut(this);
        let scrolled = state.bounds_origin != bounds.origin;
        state.bounds_origin = bounds.origin;
        state.frame.size = bounds.size;
        state.frame.origin = Point {
            x: center.x - bounds.size.width * anchor.x,
            y: center.y - bounds.size.height * anchor.y,
        };
        scrolled
    });
    if scrolled {
        offset_changed(this);
    }
    geometry_changed(this);
    if old != bounds.size {
        resized_view(this, old);
        if block_lays_out() {
            lay_out_tree(this, 0);
        }
    }
}

extern "C" fn view_transform(this: Id, _selector: Sel) -> Transform {
    view_state(this).transform
}
