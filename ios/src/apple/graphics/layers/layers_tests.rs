//! Unit tests for `CALayer` geometry, hierarchy, actions, timing, presentation, KVC, and subclasses.
//!
//! Runs under `#[cfg(feature = "own_tests")]` via `super`. Exercises `layers` together with `animation`, `drawing`,
//! `geometry`, `core_data::{collections, string}`, `shared::properties`, `apple_objects::runtime`,
//! `loader::run::setup`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: test helpers (`setup`, `new_view`, `call_point`), coordinate/hierarchy/anchor
//! tests, implicit and view-block animation tests, presentation-layer and timing tests, and KVC/gradient tests.

use std::sync::Once;

use super::super::geometry::{Point, Rect, Transform, Transform3D, IDENTITY, IDENTITY_3D};
use super::super::{animation, drawing};
use super::appearance::{layer_opacity, layer_set_opacity};
use super::geometry::{
    layer_convert_point_from, layer_convert_point_to, layer_convert_rect_from, layer_convert_rect_to,
    layer_set_affine_transform, layer_set_anchor, layer_set_bounds, layer_set_frame, layer_set_position,
};
use super::hierarchy::{
    layer_add_sublayer, layer_class_layer, layer_insert_above, layer_insert_below, layer_remove_from_superlayer,
    layer_replace_sublayer, layer_sublayers, layer_superlayer,
};
use super::key_value::{layer_set_value_for_key, layer_value_for_key};
use super::subclasses::gradient_set_colors;
use super::timing::{layer_convert_time, layer_convert_time_to, layer_set_begin, layer_set_offset};
use super::*;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{send_rect, view_state};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

fn new_view(frame: Rect) -> Id {
    let view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    send_rect(view, "initWithFrame:", frame);
    view
}

fn call_point(object: Id, name: &str) -> Point {
    unboxed::<Point>(object, name).unwrap()
}

/// Layers convert points and rects through positions, anchors, bounds
/// origins, and transforms; `nil` is the root layer's space (a window's).
#[own_test]
fn layers_convert_points_and_rects() {
    setup();
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    send_rect(window, "initWithFrame:", Rect::new(0.0, 0.0, 320.0, 480.0));
    let view = new_view(Rect::new(10.0, 20.0, 100.0, 100.0));
    runtime::send(window, "addSubview:", &[view]);
    let host = runtime::send(view, "layer", &[]);
    let own = layer_class_layer(runtime::class_named("CALayer"), 0);
    layer_set_bounds(own, 0, Rect::new(0.0, 0.0, 10.0, 10.0));
    layer_set_position(own, 0, Point { x: 50.0, y: 50.0 });
    layer_add_sublayer(host, 0, own);
    let scaled = layer_class_layer(runtime::class_named("CALayer"), 0);
    layer_set_bounds(scaled, 0, Rect::new(0.0, 0.0, 10.0, 10.0));
    layer_set_position(scaled, 0, Point { x: 50.0, y: 50.0 });
    layer_set_affine_transform(
        scaled,
        0,
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 2.0,
            tx: 0.0,
            ty: 0.0,
        },
    );
    layer_add_sublayer(host, 0, scaled);
    let point = |x: f64, y: f64| Point { x, y };
    assert_eq!(layer_convert_point_to(own, 0, point(0.0, 0.0), host), point(45.0, 45.0));
    assert_eq!(
        layer_convert_point_to(own, 0, point(0.0, 0.0), 0),
        point(55.0, 65.0),
        "nil: the window's layer"
    );
    assert_eq!(layer_convert_point_from(own, 0, point(55.0, 65.0), 0), point(0.0, 0.0));
    assert_eq!(
        layer_convert_point_to(scaled, 0, point(0.0, 0.0), host),
        point(40.0, 40.0),
        "scaled around its anchor"
    );
    assert_eq!(
        layer_convert_point_from(scaled, 0, point(0.0, 0.0), own),
        point(2.5, 2.5)
    );
    assert_eq!(
        layer_convert_rect_to(scaled, 0, Rect::new(0.0, 0.0, 10.0, 10.0), host),
        Rect::new(40.0, 40.0, 20.0, 20.0)
    );
    assert_eq!(
        layer_convert_rect_from(host, 0, Rect::new(0.0, 0.0, 10.0, 10.0), own),
        Rect::new(45.0, 45.0, 10.0, 10.0)
    );
}

/// Layers put above or below a subview's layer, or in place of one of
/// the app's layers, sit among the subviews as in Apple's one sublayer list.
#[own_test]
fn sublayers_go_among_subviews_where_put() {
    setup();
    let view = new_view(Rect::new(0.0, 0.0, 100.0, 100.0));
    let (first, second) = (
        new_view(Rect::new(0.0, 0.0, 10.0, 10.0)),
        new_view(Rect::new(0.0, 0.0, 10.0, 10.0)),
    );
    runtime::send(view, "addSubview:", &[first]);
    runtime::send(view, "addSubview:", &[second]);
    let host = runtime::send(view, "layer", &[]);
    let layer_of = |subview: Id| runtime::send(subview, "layer", &[]);
    let class = runtime::class_named("CALayer");
    let (below, above, swapped) = (
        layer_class_layer(class, 0),
        layer_class_layer(class, 0),
        layer_class_layer(class, 0),
    );
    layer_insert_below(host, 0, below, layer_of(second));
    layer_insert_above(host, 0, above, layer_of(first));
    assert_eq!(
        children(host),
        [
            Child::View(first),
            Child::Layer(above),
            Child::Layer(below),
            Child::View(second)
        ]
    );
    layer_replace_sublayer(host, 0, below, swapped);
    assert_eq!(
        children(host),
        [
            Child::View(first),
            Child::Layer(above),
            Child::Layer(swapped),
            Child::View(second)
        ]
    );
}

/// A new anchor point keeps the layer's position and moves its frame;
/// a view's center is its layer's position, so it stays too, and later
/// centers and sizes keep to the anchor (UIKit's rules).
#[own_test]
fn anchor_point_keeps_the_position_and_moves_the_frame() {
    setup();
    let view = new_view(Rect::new(100.0, 100.0, 40.0, 20.0));
    let layer = runtime::send(view, "layer", &[]);
    assert_eq!(view_of(layer), view);
    assert_eq!(call_point(layer, "position"), Point { x: 120.0, y: 110.0 });
    layer_set_anchor(layer, 0, Point { x: 0.0, y: 0.0 });
    assert_eq!(call_point(layer, "position"), Point { x: 120.0, y: 110.0 });
    assert_eq!(view_state(view).frame, Rect::new(120.0, 110.0, 40.0, 20.0));
    assert_eq!(call_point(view, "center"), Point { x: 120.0, y: 110.0 });
    layer_set_position(layer, 0, Point { x: 10.0, y: 10.0 });
    assert_eq!(view_state(view).frame.origin, Point { x: 10.0, y: 10.0 });
    send_rect(view, "setBounds:", Rect::new(0.0, 0.0, 80.0, 80.0));
    assert_eq!(
        view_state(view).frame,
        Rect::new(10.0, 10.0, 80.0, 80.0),
        "bounds keep the anchor in place"
    );
    // A standalone layer: frame from position, size, and anchor.
    let own = layer_class_layer(runtime::class_named("CALayer"), 0);
    assert_eq!(view_of(own), 0);
    layer_set_frame(own, 0, Rect::new(0.0, 0.0, 10.0, 10.0));
    assert_eq!(call_point(own, "position"), Point { x: 5.0, y: 5.0 });
    layer_set_anchor(own, 0, Point { x: 1.0, y: 1.0 });
    assert_eq!(frame(own), Rect::new(-5.0, -5.0, 10.0, 10.0));
    // A transformed layer's frame holds its rotated bounds; setting one sizes the bounds to fit it.
    let turned = layer_class_layer(runtime::class_named("CALayer"), 0);
    layer_set_frame(turned, 0, Rect::new(0.0, 0.0, 10.0, 20.0));
    let quarter = std::f64::consts::FRAC_PI_2;
    layer_set_affine_transform(
        turned,
        0,
        Transform {
            a: quarter.cos(),
            b: quarter.sin(),
            c: -quarter.sin(),
            d: quarter.cos(),
            tx: 0.0,
            ty: 0.0,
        },
    );
    let near = |first: Rect, second: Rect| {
        (first.origin.x - second.origin.x).abs()
            + (first.origin.y - second.origin.y).abs()
            + (first.size.width - second.size.width).abs()
            + (first.size.height - second.size.height).abs()
            < 1e-9
    };
    assert!(
        near(frame(turned), Rect::new(-5.0, 5.0, 20.0, 10.0)),
        "{:?}",
        frame(turned)
    );
    layer_set_frame(turned, 0, Rect::new(0.0, 0.0, 40.0, 20.0));
    assert!(
        near(bounds(turned), Rect::new(0.0, 0.0, 20.0, 40.0)),
        "{:?}",
        bounds(turned)
    );
    assert!(
        near(frame(turned), Rect::new(0.0, 0.0, 40.0, 20.0)),
        "{:?}",
        frame(turned)
    );
    // A view's layer opacity is its alpha.
    layer_set_opacity(layer, 0, 0.25);
    assert_eq!(property_get(view, "alpha").map(f64::from_bits), Some(0.25));
}

/// A view's layer's transform and opacity changed inside a `UIView`
/// animation block animate, as `UIView`'s `actionForLayer:forKey:` makes
/// them (SpellCraft's card reveal); its full 3D transform is kept.
#[own_test]
fn view_layer_changes_animate_in_view_blocks_and_keep_3d() {
    setup();
    let view = new_view(Rect::new(0.0, 0.0, 100.0, 100.0));
    let layer = runtime::send(view, "layer", &[]);
    let ui_view = runtime::class_named("UIView");
    runtime::send(ui_view, "beginAnimations:context:", &[0, 0]);
    send_struct(ui_view, "setAnimationDuration:", 0.5f64);
    let mut scaled = IDENTITY_3D;
    (scaled.0[0], scaled.0[5]) = (2.0, 2.0);
    send_struct(layer, "setTransform:", scaled);
    send_struct(layer, "setOpacity:", 0.5f32);
    runtime::send(ui_view, "commitAnimations", &[]);
    let turn = runtime::send(layer, "animationForKey:", &[string::make("transform")]);
    let fade = runtime::send(layer, "animationForKey:", &[string::make("opacity")]);
    assert!(turn != 0 && fade != 0, "both animate");
    assert_eq!(
        unboxed::<Transform3D>(runtime::send(turn, "fromValue", &[]), "CATransform3DValue"),
        Some(IDENTITY_3D)
    );
    runtime::send(layer, "removeAllAnimations", &[]);
    // Perspective (m34) stays on a view's layer.
    let mut card = IDENTITY_3D;
    card.0[11] = -0.0005;
    send_struct(layer, "setTransform:", card);
    assert_eq!(transform(layer).0[11], -0.0005);
}

/// A view's layer added to another layer leaves its old superview (UIKit's
/// subviews are its layer's sublayers) and is drawn there as a view.
#[own_test]
fn view_layer_moved_to_another_layer_leaves_its_superview() {
    setup();
    let (parent, child) = (
        new_view(Rect::new(0.0, 0.0, 100.0, 100.0)),
        new_view(Rect::new(0.0, 0.0, 10.0, 10.0)),
    );
    runtime::send(parent, "addSubview:", &[child]);
    let own = layer_class_layer(runtime::class_named("CALayer"), 0);
    let child_layer = runtime::send(child, "layer", &[]);
    layer_add_sublayer(own, 0, child_layer);
    assert!(!view_state(parent).subviews.contains(&child));
    assert_eq!(layer_superlayer(child_layer, 0), own);
    assert_eq!(children(own), [Child::View(child)]);
}

/// A layer of its own animates a change implicitly (0.25 s, from the old
/// value) once it has been committed, unless actions are disabled; a
/// view's layer doesn't outside an animation block.
#[own_test]
fn layers_of_their_own_animate_changes_implicitly() {
    setup();
    let transaction = runtime::class_named("CATransaction");
    let layer = layer_class_layer(runtime::class_named("CALayer"), 0);
    let opacity_key = string::make("opacity");
    send_struct(layer, "setOpacity:", 1.0f32);
    assert_eq!(
        runtime::send(layer, "animationForKey:", &[opacity_key]),
        0,
        "a new layer doesn't animate"
    );
    animation::commit();
    send_struct(layer, "setOpacity:", 0.5f32);
    let fade = runtime::send(layer, "animationForKey:", &[opacity_key]);
    assert!(fade != 0, "a committed layer does");
    assert_eq!(number_value(runtime::send(fade, "fromValue", &[])), 1.0);
    runtime::send(layer, "removeAllAnimations", &[]);
    runtime::send(transaction, "begin", &[]);
    runtime::send(transaction, "setDisableActions:", &[1]);
    send_struct(layer, "setOpacity:", 0.2f32);
    runtime::send(transaction, "commit", &[]);
    assert_eq!(
        runtime::send(layer, "animationForKey:", &[opacity_key]),
        0,
        "actions disabled"
    );
    let view_layer = runtime::send(new_view(Rect::new(0.0, 0.0, 10.0, 10.0)), "layer", &[]);
    send_struct(view_layer, "setOpacity:", 0.5f32);
    assert_eq!(runtime::send(view_layer, "animationForKey:", &[opacity_key]), 0);
}

/// A view's new transform replaces its layer's whole transform, even when
/// its 2D part is the same (a perspective set on the layer goes).
#[own_test]
fn view_transform_replaces_its_layers_3d_one() {
    setup();
    let view = new_view(Rect::new(0.0, 0.0, 10.0, 10.0));
    let layer = runtime::send(view, "layer", &[]);
    let mut perspective = IDENTITY_3D;
    perspective.0[11] = -0.002;
    send_struct(layer, "setTransform:", perspective);
    send_struct(view, "setTransform:", IDENTITY);
    assert_eq!(transform(layer), IDENTITY_3D);
}

/// `removeFromSuperlayer` on a view's layer takes the view out of its
/// superview too (UIKit's superview is its layer's superlayer's delegate).
#[own_test]
fn view_layer_removed_from_its_superlayer_leaves_the_superview() {
    setup();
    let (parent, child) = (
        new_view(Rect::new(0.0, 0.0, 100.0, 100.0)),
        new_view(Rect::new(0.0, 0.0, 10.0, 10.0)),
    );
    runtime::send(parent, "addSubview:", &[child]);
    let child_layer = runtime::send(child, "layer", &[]);
    runtime::send(child_layer, "removeFromSuperlayer", &[]);
    assert!(!view_state(parent).subviews.contains(&child));
    assert_eq!((view_state(child).superview, layer_superlayer(child_layer, 0)), (0, 0));
}

/// `setFrame:` on a committed standalone layer eases its size along with its
/// position (Apple's implicit action covers bounds too): the size doesn't jump.
#[own_test]
fn layer_new_frame_eases_its_size_too() {
    let _still = crate::apple::core_data::run_loop::hold_media_time();
    setup();
    let layer = layer_class_layer(runtime::class_named("CALayer"), 0);
    layer_set_frame(layer, 0, Rect::new(0.0, 0.0, 100.0, 10.0));
    animation::commit();
    // Long implicit duration: the size shown first is well short of the new one.
    send_struct(runtime::class_named("CATransaction"), "setAnimationDuration:", 10.0f64);
    send_struct(layer, "setFrame:", Rect::new(0.0, 0.0, 200.0, 10.0));
    assert!(
        runtime::send(layer, "animationForKey:", &[string::make("bounds")]) != 0,
        "the size animates"
    );
    let presented = runtime::send(layer, "presentationLayer", &[]);
    let width = unboxed::<Rect>(presented, "bounds").unwrap().size.width;
    assert!(width < 150.0, "the old size shows at first: {width}");
    runtime::send(layer, "removeAllAnimations", &[]);
}

/// `presentationLayer`: a copy with what shows now (animations included);
/// `modelLayer`: the layer itself.
#[own_test]
fn presentation_layers_show_animated_values() {
    let _still = crate::apple::core_data::run_loop::hold_media_time();
    setup();
    let layer = layer_class_layer(runtime::class_named("CALayer"), 0);
    assert!(runtime::responds(layer, "presentationLayer") && runtime::responds(layer, "modelLayer"));
    let slide = runtime::send(
        runtime::class_named("CABasicAnimation"),
        "animationWithKeyPath:",
        &[string::make("position")],
    );
    runtime::send(
        slide,
        "setFromValue:",
        &[boxed("valueWithCGPoint:", Point { x: 40.0, y: 40.0 })],
    );
    runtime::send(
        slide,
        "setToValue:",
        &[boxed("valueWithCGPoint:", Point { x: 40.0, y: 40.0 })],
    );
    send_struct(slide, "setDuration:", 100.0f64);
    runtime::send(layer, "addAnimation:forKey:", &[slide, 0]);
    let presented = runtime::send(layer, "presentationLayer", &[]);
    assert!(presented != 0 && presented != layer);
    assert_eq!(call_point(presented, "position"), Point { x: 40.0, y: 40.0 });
    assert_eq!(call_point(layer, "position"), Point::default());
    assert_eq!(runtime::send(layer, "modelLayer", &[]), layer);
    runtime::send(layer, "removeAllAnimations", &[]);
}

/// Layer time: a stopped layer (`speed == 0`) keeps its `timeOffset`, which
/// is how games pause animations; times convert both ways between layers.
#[own_test]
fn layer_time_follows_speed_offset_and_superlayers() {
    setup();
    let class = runtime::class_named("CALayer");
    let (outer, inner) = (layer_class_layer(class, 0), layer_class_layer(class, 0));
    layer_add_sublayer(outer, 0, inner);
    assert_eq!(layer_superlayer(inner, 0), outer);
    assert_eq!(layer_convert_time(inner, 0, 100.0, 0), 100.0);
    layer_set_speed(outer, 0, 2.0);
    layer_set_begin(outer, 0, 10.0);
    assert_eq!(local_time(inner, 20.0), 20.0, "(20 - 10) * 2");
    assert_eq!(global_time(inner, 20.0), Some(20.0));
    assert_eq!(layer_convert_time(outer, 0, 30.0, 0), 40.0);
    assert_eq!(layer_convert_time_to(inner, 0, 40.0, 0), 30.0);
    // Paused at 7: the layer's time stays 7 whatever the clock says.
    layer_set_speed(inner, 0, 0.0);
    layer_set_offset(inner, 0, 7.0);
    assert_eq!((local_time(inner, 50.0), local_time(inner, 90.0)), (7.0, 7.0));
    assert_eq!(global_time(inner, 8.0), None);
    layer_remove_from_superlayer(inner, 0);
    assert_eq!((layer_superlayer(inner, 0), layer_sublayers(outer, 0)), (0, 0));
}

/// Key-value coding: known keys go through their accessors (opacity of
/// a view's layer is the view's alpha), while unknown keys are stored for the app.
#[own_test]
fn layers_keep_any_key() {
    setup();
    let layer = layer_class_layer(runtime::class_named("CAGradientLayer"), 0);
    let tag = string::make("tag");
    layer_set_value_for_key(layer, 0, string::make("hello"), tag);
    assert_eq!(string::get(layer_value_for_key(layer, 0, tag)), "hello");
    layer_set_value_for_key(layer, 0, collections::number_float(0.5), string::make("opacity"));
    assert_eq!(layer_opacity(layer, 0), 0.5);
    assert_eq!(
        number_value(layer_value_for_key(layer, 0, string::make("opacity"))),
        0.5
    );
    let red = drawing::make_color([1.0, 0.0, 0.0, 1.0]);
    let blue = drawing::make_color([0.0, 0.0, 1.0, 1.0]);
    gradient_set_colors(layer, 0, collections::array_from(&[red, blue]));
    assert_eq!(
        gradient_stops(layer),
        vec![([1.0, 0.0, 0.0, 1.0], 0.0), ([0.0, 0.0, 1.0, 1.0], 1.0)]
    );
    assert_eq!(
        gradient_points(layer),
        (Point { x: 0.5, y: 0.0 }, Point { x: 0.5, y: 1.0 })
    );
}
