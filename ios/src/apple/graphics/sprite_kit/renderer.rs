//! `SKRenderer` offscreen/Metal scene driver and `UITouch` SpriteKit coordinate helpers.
//!
//! Used by `sprite_kit::register` to expose `SKRenderer` (`rendererWithDevice:`, `updateAtTime:`,
//! `renderWithViewport:commandBuffer:renderPassDescriptor:`) and `UITouch`'s `locationInNode:`
//! and `previousLocationInNode:` category methods.
//!
//! Uses `super::{bridge, node_query, scene, view}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `SKRenderer` methods, and `UITouch` node-space helpers.

use super::bridge::send_point_for_object;
use super::node_query::{scene_of, world_transform};
use super::scene::{convert_point_from_view, scene_view};
use super::view::{run_scene_frame, MAX_FRAME_DELTA_SECONDS};
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::graphics::geometry::{self, Point, Rect, IDENTITY};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers `SKRenderer` and attaches SpriteKit's `UITouch` category methods.
pub(super) fn register() {
    let renderer_class = define_class("SKRenderer", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        renderer_class,
        &[("rendererWithDevice:", renderer_with_device as usize)],
    );
    methods(
        renderer_class,
        &[
            ("scene", renderer_scene as usize),
            ("setScene:", renderer_set_scene as usize),
            ("updateAtTime:", renderer_update_at_time as usize),
            (
                "renderWithViewport:commandBuffer:renderPassDescriptor:",
                renderer_render_with_viewport as usize,
            ),
        ],
    );

    let touch_class = runtime::class_named("UITouch");
    if touch_class != 0 {
        methods(
            touch_class,
            &[
                ("locationInNode:", touch_location_in_node as usize),
                ("previousLocationInNode:", touch_previous_location_in_node as usize),
            ],
        );
    }
}

extern "C" fn renderer_with_device(class: Class, _selector: Sel, device: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "metalDevice", device);
    instance
}

extern "C" fn renderer_scene(this: Id, _selector: Sel) -> Id {
    property_get(this, "scene").unwrap_or(0) as Id
}

extern "C" fn renderer_set_scene(this: Id, _selector: Sel, scene: Id) {
    property_set_object(this, "scene", scene);
}

extern "C" fn renderer_update_at_time(this: Id, _selector: Sel, current_time: f64) {
    let scene = renderer_scene(this, 0);
    if scene == 0 {
        return;
    }
    let previous = property_get(this, "lastTime").map(f64::from_bits);
    property_set(this, "lastTime", current_time.to_bits());
    let delta = previous
        .map(|last| (current_time - last).clamp(0.0, MAX_FRAME_DELTA_SECONDS))
        .unwrap_or(1.0 / 60.0);
    run_scene_frame(scene, current_time, delta);
}

extern "C" fn renderer_render_with_viewport(
    _this: Id,
    _selector: Sel,
    _viewport: Rect,
    _command_buffer: Id,
    _descriptor: Id,
) {
    // Drawing into a Metal pass is not supported yet; `SKView` is the path that shows scenes.
}

fn convert_touch_to_node(touch: Id, node: Id, location_selector: &str) -> Point {
    let scene = scene_of(node);
    if scene == 0 {
        return Point::default();
    }
    let view = scene_view(scene);
    let view_point = send_point_for_object(touch, location_selector, view);
    let scene_point = convert_point_from_view(scene, view, view_point);
    if node == scene {
        return scene_point;
    }
    let inverse = geometry::invert(world_transform(node)).unwrap_or(IDENTITY);
    let (x, y) = geometry::apply(inverse, scene_point.x, scene_point.y);
    Point { x, y }
}

extern "C" fn touch_location_in_node(this: Id, _selector: Sel, node: Id) -> Point {
    convert_touch_to_node(this, node, "locationInView:")
}

extern "C" fn touch_previous_location_in_node(this: Id, _selector: Sel, node: Id) -> Point {
    convert_touch_to_node(this, node, "previousLocationInView:")
}
