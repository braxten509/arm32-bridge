//! `SCNCameraController`: real camera orbit, fly, pan, truck, roll, dolly, framing, and inertia.
//!
//! Used by `super::register` and `super::scene_view::step_scene`. Drives `pointOfView` `SCNNode`
//! positions and orientations across all six `SCNInteractionMode` modes, applies inertial damping
//! with `SCNCameraControllerDelegate` callbacks, and registers the delegate protocol.
//!
//! Uses `super::{math, node}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: interaction mode constants, controller state table, `register`,
//! per-frame `step_inertia`, camera transform math, and `SCNCameraController` Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::math::{
    matrix4_transform_point, quaternion_from_axis_angle, quaternion_multiply, quaternion_normalize, quaternion_rotate,
    vector3_add, vector3_cross, vector3_dot, vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnVector3,
    ScnVector4, LENGTH_EPSILON, QUATERNION_IDENTITY, VECTOR3_ZERO,
};
use super::node::{node_local_bounds, node_world_matrix, with_node, with_node_mut};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::object::{methods, register_protocol};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

const MODE_FLY: isize = 0;
const MODE_ORBIT_TURNTABLE: isize = 1;
const MODE_ORBIT_ANGLE: isize = 2;
const MODE_ORBIT_ARCBALL: isize = 3;
const MODE_PAN: isize = 4;
const MODE_TRUCK: isize = 5;

const DEFAULT_FRICTION: f32 = 0.05;
const INERTIA_STOP_EPSILON: f32 = 1e-3;
const MIN_DOLLY_DISTANCE: f32 = 0.01;

#[derive(Clone, Copy)]
struct ControllerState {
    target: ScnVector3,
    world_up: ScnVector3,
    yaw_degrees: f32,
    pitch_degrees: f32,
    last_point: Point,
    last_viewport: Size,
    interacting: bool,
    inertia_running: bool,
    inertia_velocity: (f32, f32),
}

impl Default for ControllerState {
    fn default() -> Self {
        Self {
            target: VECTOR3_ZERO,
            world_up: ScnVector3 { x: 0.0, y: 1.0, z: 0.0 },
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            last_point: Point::default(),
            last_viewport: Size {
                width: 320.0,
                height: 320.0,
            },
            interacting: false,
            inertia_running: false,
            inertia_velocity: (0.0, 0.0),
        }
    }
}

fn controllers() -> &'static Mutex<HashMap<Id, ControllerState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ControllerState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_controller(object: Id) {
    controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
}

/// Registers `SCNCameraController` behavioral methods and `SCNCameraControllerDelegate` protocol.
pub(super) fn register() {
    runtime::on_object_finished(forget_controller);
    register_protocol(
        "SCNCameraControllerDelegate",
        &[
            ("cameraInertiaWillStartForController:", "v@:@"),
            ("cameraInertiaDidEndForController:", "v@:@"),
        ],
    );
    let controller = runtime::class_named("SCNCameraController");
    if controller == 0 {
        return;
    }
    methods(
        controller,
        &[
            ("target", controller_target as usize),
            ("setTarget:", controller_set_target as usize),
            ("worldUp", controller_world_up as usize),
            ("setWorldUp:", controller_set_world_up as usize),
            ("isInertiaRunning", controller_is_inertia_running as usize),
            ("stopInertia", controller_stop_inertia as usize),
            ("clearRoll", controller_clear_roll as usize),
            (
                "translateInCameraSpaceByX:Y:Z:",
                controller_translate_camera_space as usize,
            ),
            ("rotateByX:Y:", controller_rotate_by as usize),
            ("rollBy:aroundScreenPoint:viewport:", controller_roll_by as usize),
            ("rollAroundTarget:", controller_roll_around_target as usize),
            ("dollyBy:onScreenPoint:viewport:", controller_dolly_by as usize),
            ("dollyToTarget:", controller_dolly_to_target as usize),
            ("frameNodes:", controller_frame_nodes as usize),
            ("beginInteraction:withViewport:", controller_begin_interaction as usize),
            (
                "continueInteraction:withViewport:sensitivity:",
                controller_continue_interaction as usize,
            ),
            (
                "endInteraction:withViewport:velocity:",
                controller_end_interaction as usize,
            ),
        ],
    );
}

/// Steps inertia on all active `SCNCameraController` instances for `delta_seconds`.
pub(super) fn step_inertia(delta_seconds: f64) {
    if delta_seconds <= 0.0 || !delta_seconds.is_finite() {
        return;
    }
    let dt = delta_seconds as f32;
    let active: Vec<Id> = controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter_map(|(&id, state)| state.inertia_running.then_some(id))
        .collect();
    for controller in active {
        let (velocity, viewport) = {
            let table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match table.get(&controller) {
                Some(state) if state.inertia_running => (state.inertia_velocity, state.last_viewport),
                _ => continue,
            }
        };
        let friction = read_f32(controller, "inertiaFriction", DEFAULT_FRICTION).clamp(0.001, 0.99);
        let decay = (1.0 - friction).powf((dt * 60.0).max(0.01));
        let step_dx = velocity.0 * dt;
        let step_dy = velocity.1 * dt;
        apply_interaction_delta(controller, step_dx, step_dy, viewport);

        let next_vx = velocity.0 * decay;
        let next_vy = velocity.1 * decay;
        let stopped = next_vx.hypot(next_vy) < INERTIA_STOP_EPSILON;
        {
            let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = table.get_mut(&controller) {
                if stopped {
                    state.inertia_running = false;
                    state.inertia_velocity = (0.0, 0.0);
                } else {
                    state.inertia_velocity = (next_vx, next_vy);
                }
            }
        }
        if stopped {
            notify_delegate(controller, "cameraInertiaDidEndForController:");
        }
    }
}

fn read_f32(this: Id, key: &'static str, fallback: f32) -> f32 {
    property_get(this, key).map_or(fallback, |raw| f32::from_bits(raw as u32))
}

fn read_flag(this: Id, key: &'static str, fallback: bool) -> bool {
    property_get(this, key).map_or(fallback, |raw| raw != 0)
}

fn read_mode(this: Id) -> isize {
    property_get(this, "interactionMode").map_or(MODE_ORBIT_TURNTABLE, |raw| raw as isize)
}

fn point_of_view(this: Id) -> Id {
    property_get(this, "pointOfView").unwrap_or(0) as Id
}

fn notify_delegate(this: Id, selector: &str) {
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, selector) {
        runtime::send(delegate, selector, &[this]);
    }
}

fn quaternion_looking_at(position: ScnVector3, target: ScnVector3, world_up: ScnVector3) -> ScnVector4 {
    let forward = vector3_normalize(vector3_sub(target, position));
    if vector3_length(forward) < LENGTH_EPSILON {
        return QUATERNION_IDENTITY;
    }
    let up_hint = if vector3_length(world_up) > LENGTH_EPSILON {
        vector3_normalize(world_up)
    } else {
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
    };
    let mut right = vector3_cross(forward, up_hint);
    if vector3_length(right) < LENGTH_EPSILON {
        right = ScnVector3 { x: 1.0, y: 0.0, z: 0.0 };
    } else {
        right = vector3_normalize(right);
    }
    let up = vector3_normalize(vector3_cross(right, forward));
    let back = vector3_scale(forward, -1.0);
    // Rotation matrix columns: right (+X), up (+Y), back (+Z)
    let trace = right.x + up.y + back.z;
    let quat = if trace > 0.0 {
        let factor = (trace + 1.0).sqrt() * 2.0;
        ScnVector4 {
            x: (up.z - back.y) / factor,
            y: (back.x - right.z) / factor,
            z: (right.y - up.x) / factor,
            w: 0.25 * factor,
        }
    } else if right.x > up.y && right.x > back.z {
        let factor = (1.0 + right.x - up.y - back.z).sqrt() * 2.0;
        ScnVector4 {
            x: 0.25 * factor,
            y: (up.x + right.y) / factor,
            z: (back.x + right.z) / factor,
            w: (up.z - back.y) / factor,
        }
    } else if up.y > back.z {
        let factor = (1.0 + up.y - right.x - back.z).sqrt() * 2.0;
        ScnVector4 {
            x: (up.x + right.y) / factor,
            y: 0.25 * factor,
            z: (back.y + up.z) / factor,
            w: (back.x - right.z) / factor,
        }
    } else {
        let factor = (1.0 + back.z - right.x - up.y).sqrt() * 2.0;
        ScnVector4 {
            x: (back.x + right.z) / factor,
            y: (back.y + up.z) / factor,
            z: 0.25 * factor,
            w: (right.y - up.x) / factor,
        }
    };
    quaternion_normalize(quat)
}

fn axis_angle_quaternion(axis: ScnVector3, radians: f32) -> ScnVector4 {
    quaternion_from_axis_angle(ScnVector4 {
        x: axis.x,
        y: axis.y,
        z: axis.z,
        w: radians,
    })
}

fn clamp_angle_range(value: f32, minimum_value: f32, maximum_value: f32) -> f32 {
    if minimum_value < maximum_value {
        value.clamp(minimum_value, maximum_value)
    } else {
        value
    }
}

fn apply_interaction_delta(this: Id, dx: f32, dy: f32, viewport: Size) {
    let width = (viewport.width as f32).max(1.0);
    let height = (viewport.height as f32).max(1.0);
    match read_mode(this) {
        MODE_PAN | MODE_TRUCK => {
            let scale = 10.0;
            controller_translate_camera_space(this, 0, -(dx / width) * scale, (dy / height) * scale, 0.0);
        }
        MODE_FLY | MODE_ORBIT_TURNTABLE | MODE_ORBIT_ANGLE | MODE_ORBIT_ARCBALL => {
            let deg_x = (dx / width) * 180.0;
            let deg_y = (dy / height) * 180.0;
            controller_rotate_by(this, 0, deg_x, deg_y);
        }
        _ => {
            let deg_x = (dx / width) * 180.0;
            let deg_y = (dy / height) * 180.0;
            controller_rotate_by(this, 0, deg_x, deg_y);
        }
    }
}

// ----- Objective-C Methods -----

extern "C" fn controller_target(this: Id, _: Sel) -> ScnVector3 {
    controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(VECTOR3_ZERO, |state| state.target)
}

extern "C" fn controller_set_target(this: Id, _: Sel, target: ScnVector3) {
    controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .target = target;
}

extern "C" fn controller_world_up(this: Id, _: Sel) -> ScnVector3 {
    controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }, |state| state.world_up)
}

extern "C" fn controller_set_world_up(this: Id, _: Sel, up: ScnVector3) {
    controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .world_up = up;
}

extern "C" fn controller_is_inertia_running(this: Id, _: Sel) -> bool {
    controllers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|state| state.inertia_running)
}

extern "C" fn controller_stop_inertia(this: Id, _: Sel) {
    let was_running = {
        let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(this).or_default();
        let running = state.inertia_running;
        state.inertia_running = false;
        state.inertia_velocity = (0.0, 0.0);
        running
    };
    if was_running {
        notify_delegate(this, "cameraInertiaDidEndForController:");
    }
}

extern "C" fn controller_translate_camera_space(this: Id, _: Sel, x: f32, y: f32, z: f32) {
    let pov = point_of_view(this);
    if pov == 0 {
        return;
    }
    let orientation = with_node(pov, |node| node.orientation);
    let world_delta = quaternion_rotate(orientation, ScnVector3 { x, y, z });
    with_node_mut(pov, |node| {
        node.position = vector3_add(node.position, world_delta);
    });
    let mode = read_mode(this);
    if mode != MODE_FLY {
        let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(this).or_default();
        state.target = vector3_add(state.target, world_delta);
    }
}

extern "C" fn controller_rotate_by(this: Id, _: Sel, delta_x: f32, delta_y: f32) {
    let pov = point_of_view(this);
    if pov == 0 {
        return;
    }
    let min_horizontal = read_f32(this, "minimumHorizontalAngle", 0.0);
    let max_horizontal = read_f32(this, "maximumHorizontalAngle", 0.0);
    let min_vertical = read_f32(this, "minimumVerticalAngle", 0.0);
    let max_vertical = read_f32(this, "maximumVerticalAngle", 0.0);

    let (applied_x, applied_y, target, world_up) = {
        let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(this).or_default();
        let next_yaw = clamp_angle_range(state.yaw_degrees + delta_x, min_horizontal, max_horizontal);
        let next_pitch = clamp_angle_range(state.pitch_degrees + delta_y, min_vertical, max_vertical);
        let step_x = next_yaw - state.yaw_degrees;
        let step_y = next_pitch - state.pitch_degrees;
        state.yaw_degrees = next_yaw;
        state.pitch_degrees = next_pitch;
        (step_x, step_y, state.target, state.world_up)
    };

    let yaw_radians = applied_x.to_radians();
    let pitch_radians = applied_y.to_radians();
    let up_axis = if vector3_length(world_up) > LENGTH_EPSILON {
        vector3_normalize(world_up)
    } else {
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
    };

    if read_mode(this) == MODE_FLY {
        with_node_mut(pov, |node| {
            let yaw_quat = axis_angle_quaternion(up_axis, yaw_radians);
            let local_right = quaternion_rotate(node.orientation, ScnVector3 { x: 1.0, y: 0.0, z: 0.0 });
            let pitch_quat = axis_angle_quaternion(local_right, pitch_radians);
            node.orientation = quaternion_normalize(quaternion_multiply(
                pitch_quat,
                quaternion_multiply(yaw_quat, node.orientation),
            ));
            node.euler = None;
            node.rotation = None;
        });
        return;
    }

    // Orbit modes: rotate camera offset around target, then look back at target.
    with_node_mut(pov, |node| {
        let offset = vector3_sub(node.position, target);
        let distance = vector3_length(offset);
        let yaw_quat = axis_angle_quaternion(up_axis, yaw_radians);
        if distance < LENGTH_EPSILON {
            node.orientation = quaternion_normalize(quaternion_multiply(yaw_quat, node.orientation));
            node.euler = None;
            node.rotation = None;
            return;
        }
        let after_yaw = quaternion_rotate(yaw_quat, offset);
        let local_right = vector3_normalize(vector3_cross(up_axis, after_yaw));
        let right_axis = if vector3_length(local_right) > LENGTH_EPSILON {
            local_right
        } else {
            ScnVector3 { x: 1.0, y: 0.0, z: 0.0 }
        };
        let pitch_quat = axis_angle_quaternion(right_axis, pitch_radians);
        let rotated = quaternion_rotate(pitch_quat, after_yaw);
        node.position = vector3_add(target, rotated);
        node.orientation = quaternion_looking_at(node.position, target, up_axis);
        node.euler = None;
        node.rotation = None;
    });
}

extern "C" fn controller_roll_by(this: Id, _: Sel, delta: f32, _screen_point: Point, _viewport: Size) {
    let pov = point_of_view(this);
    if pov == 0 {
        return;
    }
    let radians = delta.to_radians();
    with_node_mut(pov, |node| {
        let forward = quaternion_rotate(
            node.orientation,
            ScnVector3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
        );
        let roll_quat = axis_angle_quaternion(forward, radians);
        node.orientation = quaternion_normalize(quaternion_multiply(roll_quat, node.orientation));
        node.euler = None;
        node.rotation = None;
    });
}

extern "C" fn controller_roll_around_target(this: Id, _: Sel, delta: f32) {
    controller_roll_by(this, 0, delta, Point::default(), Size::default());
}

extern "C" fn controller_clear_roll(this: Id, _: Sel) {
    let pov = point_of_view(this);
    if pov == 0 {
        return;
    }
    let world_up = controller_world_up(this, 0);
    with_node_mut(pov, |node| {
        let forward = quaternion_rotate(
            node.orientation,
            ScnVector3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
        );
        let look_target = vector3_add(node.position, forward);
        node.orientation = quaternion_looking_at(node.position, look_target, world_up);
        node.euler = None;
        node.rotation = None;
    });
}

extern "C" fn controller_dolly_by(this: Id, _: Sel, delta: f32, _screen_point: Point, _viewport: Size) {
    controller_dolly_to_target(this, 0, delta);
}

extern "C" fn controller_dolly_to_target(this: Id, _: Sel, delta: f32) {
    let pov = point_of_view(this);
    if pov == 0 {
        return;
    }
    let target = controller_target(this, 0);
    with_node_mut(pov, |node| {
        let to_camera = vector3_sub(node.position, target);
        let dist = vector3_length(to_camera);
        if dist < LENGTH_EPSILON {
            let forward = quaternion_rotate(
                node.orientation,
                ScnVector3 {
                    x: 0.0,
                    y: 0.0,
                    z: -1.0,
                },
            );
            node.position = vector3_add(node.position, vector3_scale(forward, delta));
        } else {
            let factor = (1.0 - delta).max(MIN_DOLLY_DISTANCE / dist);
            let next_dist = (dist * factor).max(MIN_DOLLY_DISTANCE);
            let direction = vector3_scale(to_camera, 1.0 / dist);
            node.position = vector3_add(target, vector3_scale(direction, next_dist));
        }
    });
}

extern "C" fn controller_frame_nodes(this: Id, _: Sel, nodes_array: Id) {
    let pov = point_of_view(this);
    let nodes = collections::array_items(nodes_array);
    if nodes.is_empty() {
        return;
    }
    let mut minimum_point = ScnVector3 {
        x: f32::INFINITY,
        y: f32::INFINITY,
        z: f32::INFINITY,
    };
    let mut maximum_point = ScnVector3 {
        x: f32::NEG_INFINITY,
        y: f32::NEG_INFINITY,
        z: f32::NEG_INFINITY,
    };
    for node_id in nodes {
        let world = node_world_matrix(node_id);
        let bounds = node_local_bounds(node_id).unwrap_or_default();
        for corner in [bounds.minimum, bounds.maximum] {
            let world_corner = matrix4_transform_point(world, corner);
            minimum_point.x = minimum_point.x.min(world_corner.x);
            minimum_point.y = minimum_point.y.min(world_corner.y);
            minimum_point.z = minimum_point.z.min(world_corner.z);
            maximum_point.x = maximum_point.x.max(world_corner.x);
            maximum_point.y = maximum_point.y.max(world_corner.y);
            maximum_point.z = maximum_point.z.max(world_corner.z);
        }
    }
    if !minimum_point.x.is_finite() {
        return;
    }
    let center = vector3_scale(vector3_add(minimum_point, maximum_point), 0.5);
    let half_extents = vector3_scale(vector3_sub(maximum_point, minimum_point), 0.5);
    let radius = vector3_length(half_extents).max(0.5);
    controller_set_target(this, 0, center);
    if pov == 0 {
        return;
    }
    let world_up = controller_world_up(this, 0);
    let distance = (radius * 2.5).max(1.0);
    with_node_mut(pov, |node| {
        let back = quaternion_rotate(node.orientation, ScnVector3 { x: 0.0, y: 0.0, z: 1.0 });
        let direction = if vector3_length(back) > LENGTH_EPSILON {
            vector3_normalize(back)
        } else {
            ScnVector3 { x: 0.0, y: 0.0, z: 1.0 }
        };
        let _ = vector3_dot(direction, direction);
        node.position = vector3_add(center, vector3_scale(direction, distance));
        node.orientation = quaternion_looking_at(node.position, center, world_up);
        node.euler = None;
        node.rotation = None;
    });
}

extern "C" fn controller_begin_interaction(this: Id, _: Sel, location: Point, viewport: Size) {
    controller_stop_inertia(this, 0);
    let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.entry(this).or_default();
    state.last_point = location;
    state.last_viewport = viewport;
    state.interacting = true;
}

extern "C" fn controller_continue_interaction(this: Id, _: Sel, location: Point, viewport: Size, sensitivity: f64) {
    let (dx, dy) = {
        let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(this).or_default();
        let dx = ((location.x - state.last_point.x) * sensitivity) as f32;
        let dy = ((location.y - state.last_point.y) * sensitivity) as f32;
        state.last_point = location;
        state.last_viewport = viewport;
        (dx, dy)
    };
    apply_interaction_delta(this, dx, dy, viewport);
}

extern "C" fn controller_end_interaction(this: Id, _: Sel, location: Point, viewport: Size, velocity: Point) {
    let start_inertia = {
        let mut table = controllers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.entry(this).or_default();
        state.last_point = location;
        state.last_viewport = viewport;
        state.interacting = false;
        let enabled = read_flag(this, "inertiaEnabled", false);
        let vx = velocity.x as f32;
        let vy = velocity.y as f32;
        if enabled && vx.hypot(vy) >= INERTIA_STOP_EPSILON {
            state.inertia_velocity = (vx, vy);
            state.inertia_running = true;
            true
        } else {
            state.inertia_velocity = (0.0, 0.0);
            state.inertia_running = false;
            false
        }
    };
    if start_inertia {
        notify_delegate(this, "cameraInertiaWillStartForController:");
    }
}
