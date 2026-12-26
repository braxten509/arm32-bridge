//! `SKScene` lifecycle, viewport coordinate conversion, scale modes, and constraint evaluation.
//!
//! Used by `sprite_kit::register`, `node`, `node_query`, `sprites`, `render`, and `view` to
//! manage scene dimensions, camera projection, physics world ownership, and per-frame constraints.
//!
//! Uses `super::{bridge, constraints, node, node_query, physics_world, state}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: public scene helpers (`scene_state`, `scene_size`, `scene_local_rect`,
//! `scene_view`, `set_scene_view`, `scene_to_view_transform`, `convert_point_*`,
//! `apply_tree_constraints`), `register`, constraint solvers, and `SKScene` Objective-C methods.

use std::collections::HashMap;

use super::bridge::{color_object_or_make, read_color, send_rect};
use super::constraints::{constraint_state, ConstraintKind, RangeState};
use super::node::ensure_node;
use super::node_query::world_transform;
use super::physics_world::create_world;
use super::state::{SceneState, DEFAULT_SCENE_BACKGROUND, NODES, SCENES};
use super::{bounded, OBJECT_INSTANCE_SIZE, SCALE_MODE_ASPECT_FILL, SCALE_MODE_ASPECT_FIT, SCALE_MODE_RESIZE_FILL};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Returns a cloned copy of `scene`'s `SceneState`.
pub(super) fn scene_state(scene: Id) -> SceneState {
    SCENES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&scene).cloned())
        .unwrap_or_default()
}

/// Returns `scene`'s size in scene points.
pub(super) fn scene_size(scene: Id) -> Size {
    scene_state(scene).size
}

/// Returns `scene`'s local coordinate rectangle accounting for `anchorPoint`.
pub(super) fn scene_local_rect(scene: Id) -> Rect {
    let state = scene_state(scene);
    Rect::new(
        -state.size.width * state.anchor_point.x,
        -state.size.height * state.anchor_point.y,
        state.size.width,
        state.size.height,
    )
}

/// Returns the `SKView` currently presenting `scene`, or `0`.
pub(super) fn scene_view(scene: Id) -> Id {
    scene_state(scene).view
}

/// Updates the `SKView` presenting `scene`, adjusting scene size for `ResizeFill`.
pub(super) fn set_scene_view(scene: Id, view: Id) {
    if scene == 0 {
        return;
    }
    with_scene_mut(scene, |state| state.view = view);
    if view == 0 || scene_state(scene).scale_mode != SCALE_MODE_RESIZE_FILL {
        return;
    }
    // `bounds` is a message a game may override, so no lock is held while it runs.
    let size = send_rect(view, "bounds").size;
    let old_size = scene_size(scene);
    if size.width > 0.0 && size.height > 0.0 && size != old_size {
        with_scene_mut(scene, |state| state.size = size);
        notify_did_change_size(scene, old_size);
    }
}

/// Computes the 2D transform mapping scene coordinates into view-bounds coordinates (y down).
pub(super) fn scene_to_view_transform(scene: Id, view_size: Size) -> Transform {
    let state = scene_state(scene);
    let scene_width = state.size.width.max(1.0);
    let scene_height = state.size.height.max(1.0);
    let view_width = view_size.width.max(1.0);
    let view_height = view_size.height.max(1.0);

    let (scale_x, scale_y) = match state.scale_mode {
        SCALE_MODE_ASPECT_FILL => {
            let uniform = (view_width / scene_width).max(view_height / scene_height);
            (uniform, uniform)
        }
        SCALE_MODE_ASPECT_FIT => {
            let uniform = (view_width / scene_width).min(view_height / scene_height);
            (uniform, uniform)
        }
        _ => (view_width / scene_width, view_height / scene_height),
    };

    let offset_x = (view_width - scene_width * scale_x) * 0.5;
    let offset_y = (view_height - scene_height * scale_y) * 0.5;
    let viewport_to_view = Transform {
        a: scale_x,
        b: 0.0,
        c: 0.0,
        d: -scale_y,
        tx: offset_x,
        ty: view_height - offset_y,
    };

    let scene_to_viewport = if state.camera != 0 {
        let camera_inverse = geometry::invert(world_transform(state.camera)).unwrap_or(IDENTITY);
        let shift = Transform {
            tx: scene_width * 0.5,
            ty: scene_height * 0.5,
            ..IDENTITY
        };
        geometry::concat(camera_inverse, shift)
    } else {
        Transform {
            tx: state.size.width * state.anchor_point.x,
            ty: state.size.height * state.anchor_point.y,
            ..IDENTITY
        }
    };
    geometry::concat(scene_to_viewport, viewport_to_view)
}

/// Converts a point in `view`'s bounds coordinates (y down) into `scene` coordinates (y up).
pub(super) fn convert_point_from_view(scene: Id, view: Id, point: Point) -> Point {
    let view_size = if view != 0 {
        send_rect(view, "bounds").size
    } else {
        scene_size(scene)
    };
    let forward = scene_to_view_transform(scene, view_size);
    let inverse = geometry::invert(forward).unwrap_or(IDENTITY);
    let (x, y) = geometry::apply(inverse, point.x, point.y);
    Point { x, y }
}

/// Converts a point in `scene` coordinates (y up) into `view`'s bounds coordinates (y down).
pub(super) fn convert_point_to_view(scene: Id, view: Id, point: Point) -> Point {
    let view_size = if view != 0 {
        send_rect(view, "bounds").size
    } else {
        scene_size(scene)
    };
    let forward = scene_to_view_transform(scene, view_size);
    let (x, y) = geometry::apply(forward, point.x, point.y);
    Point { x, y }
}

/// Applies all enabled `SKConstraint`s across `scene`'s node tree.
pub(super) fn apply_tree_constraints(scene: Id) {
    let constrained: Vec<(Id, Vec<Id>)> = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stack = vec![scene];
        let mut list = Vec::new();
        while let Some(current) = stack.pop() {
            let Some(state) = guard.as_ref().and_then(|map| map.get(&current)) else {
                continue;
            };
            if !state.constraints.is_empty() {
                list.push((current, state.constraints.clone()));
            }
            for &child in &state.children {
                stack.push(child);
            }
        }
        list
    };
    for (node, constraints) in constrained {
        for constraint in constraints {
            let Some(spec) = constraint_state(constraint) else {
                continue;
            };
            if spec.enabled {
                apply_single_constraint(node, &spec.kind);
            }
        }
    }
}

/// Registers `SKScene` (subclass of `SKEffectNode`) and its methods.
pub(super) fn register() {
    let scene_class = define_class("SKScene", "SKEffectNode", OBJECT_INSTANCE_SIZE);
    class_methods(scene_class, &[("sceneWithSize:", scene_with_size as usize)]);
    methods(
        scene_class,
        &[
            ("init", scene_init as usize),
            ("initWithSize:", scene_init_with_size as usize),
            ("size", scene_get_size as usize),
            ("setSize:", scene_set_size as usize),
            ("scaleMode", scene_scale_mode as usize),
            ("setScaleMode:", scene_set_scale_mode as usize),
            ("backgroundColor", scene_background_color as usize),
            ("setBackgroundColor:", scene_set_background_color as usize),
            ("anchorPoint", scene_anchor_point as usize),
            ("setAnchorPoint:", scene_set_anchor_point as usize),
            ("camera", scene_camera as usize),
            ("setCamera:", scene_set_camera as usize),
            ("view", scene_get_view as usize),
            ("physicsWorld", scene_physics_world as usize),
            ("delegate", scene_delegate as usize),
            ("setDelegate:", scene_set_delegate as usize),
            ("listener", scene_listener as usize),
            ("setListener:", scene_set_listener as usize),
            ("didMoveToView:", scene_noop_object as usize),
            ("willMoveFromView:", scene_noop_object as usize),
            ("didChangeSize:", scene_noop_size as usize),
            ("update:", scene_noop_f64 as usize),
            ("didEvaluateActions", scene_noop as usize),
            ("didSimulatePhysics", scene_noop as usize),
            ("didApplyConstraints", scene_noop as usize),
            ("didFinishUpdate", scene_noop as usize),
            ("convertPointFromView:", scene_convert_point_from_view as usize),
            ("convertPointToView:", scene_convert_point_to_view as usize),
        ],
    );
}

fn notify_did_change_size(scene: Id, old_size: Size) {
    let selector = runtime::sel("didChangeSize:");
    if let Some(implementation) = runtime::imp_for(scene, selector) {
        let function: extern "C" fn(Id, Sel, Size) = unsafe { std::mem::transmute(implementation) };
        function(scene, selector, old_size);
    }
}

fn apply_single_constraint(node: Id, kind: &ConstraintKind) {
    match kind {
        ConstraintKind::PositionX(range) => {
            let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
                state.position.x = bounded(state.position.x, range.lower, range.upper);
            }
        }
        ConstraintKind::PositionY(range) => {
            let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
                state.position.y = bounded(state.position.y, range.lower, range.upper);
            }
        }
        ConstraintKind::PositionXY(range_x, range_y) => {
            let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
                state.position.x = bounded(state.position.x, range_x.lower, range_x.upper);
                state.position.y = bounded(state.position.y, range_y.lower, range_y.upper);
            }
        }
        ConstraintKind::RotationZ(range) => {
            let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
                state.z_rotation = bounded(state.z_rotation, range.lower, range.upper);
            }
        }
        ConstraintKind::DistanceToNode(range, target) => {
            if *target != 0 {
                let world = world_transform(*target);
                constrain_distance_to_world_point(
                    node,
                    Point {
                        x: world.tx,
                        y: world.ty,
                    },
                    *range,
                );
            }
        }
        ConstraintKind::DistanceToPoint(range, point, reference_node) => {
            let target = if *reference_node != 0 {
                let (x, y) = geometry::apply(world_transform(*reference_node), point.x, point.y);
                Point { x, y }
            } else {
                *point
            };
            constrain_distance_to_world_point(node, target, *range);
        }
        ConstraintKind::OrientToNode(target, offset) => {
            if *target != 0 {
                let world = world_transform(*target);
                constrain_orientation_to_world_point(
                    node,
                    Point {
                        x: world.tx,
                        y: world.ty,
                    },
                    *offset,
                );
            }
        }
        ConstraintKind::OrientToPoint(point, reference_node, offset) => {
            let target = if *reference_node != 0 {
                let (x, y) = geometry::apply(world_transform(*reference_node), point.x, point.y);
                Point { x, y }
            } else {
                *point
            };
            constrain_orientation_to_world_point(node, target, *offset);
        }
    }
}

fn constrain_distance_to_world_point(node: Id, target: Point, range: RangeState) {
    let current = world_transform(node);
    let delta_x = current.tx - target.x;
    let delta_y = current.ty - target.y;
    let distance = (delta_x * delta_x + delta_y * delta_y).sqrt();
    let clamped = bounded(distance, range.lower.max(0.0), range.upper);
    if (clamped - distance).abs() < 1e-6 {
        return;
    }
    let (unit_x, unit_y) = if distance > 1e-6 {
        (delta_x / distance, delta_y / distance)
    } else {
        (1.0, 0.0)
    };
    let next_world_x = target.x + unit_x * clamped;
    let next_world_y = target.y + unit_y * clamped;
    let parent = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node))
        .map_or(0, |state| state.parent);
    let parent_inverse = if parent != 0 {
        geometry::invert(world_transform(parent)).unwrap_or(IDENTITY)
    } else {
        IDENTITY
    };
    let (local_x, local_y) = geometry::apply(parent_inverse, next_world_x, next_world_y);
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        state.position = Point { x: local_x, y: local_y };
    }
}

fn constrain_orientation_to_world_point(node: Id, target: Point, offset: RangeState) {
    let current = world_transform(node);
    let desired = (target.y - current.ty).atan2(target.x - current.tx);
    let lower = desired + offset.lower;
    let upper = desired + offset.upper;
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        state.z_rotation = bounded(state.z_rotation, lower, upper);
    }
}

pub(super) fn ensure_scene_state(scene: Id, size: Size) {
    ensure_node(scene);
    let mut guard = SCENES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.get_or_insert_with(HashMap::new).entry(scene).or_default();
    if size.width > 0.0 || size.height > 0.0 {
        entry.size = size;
    }
    if entry.physics_world == 0 {
        drop(guard);
        let world = create_world(scene);
        let mut guard = SCENES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .get_or_insert_with(HashMap::new)
            .entry(scene)
            .or_default()
            .physics_world = world;
    }
}

fn with_scene_mut(scene: Id, update: impl FnOnce(&mut SceneState)) {
    let mut guard = SCENES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.get_or_insert_with(HashMap::new).entry(scene).or_default();
    update(entry);
}

extern "C" fn scene_with_size(class: Class, _selector: Sel, size: Size) -> Id {
    init_with_size_message(runtime::alloc_instance(class), size)
}

/// Sends `initWithSize:`, so a game's scene subclass runs its own initializer.
fn init_with_size_message(instance: Id, size: Size) -> Id {
    let selector = runtime::sel("initWithSize:");
    if let Some(implementation) = runtime::imp_for(instance, selector) {
        let function: extern "C" fn(Id, Sel, Size) -> Id = unsafe { std::mem::transmute(implementation) };
        return function(instance, selector, size);
    }
    scene_init_with_size(instance, 0, size)
}

/// A scene of `class` for a file that can't be read.
pub(super) fn make_empty_scene(class: Class) -> Id {
    let size = Size {
        width: 320.0,
        height: 480.0,
    };
    init_with_size_message(runtime::alloc_instance(class), size)
}

extern "C" fn scene_init(this: Id, _selector: Sel) -> Id {
    ensure_scene_state(this, Size::default());
    runtime::send(this, "sceneDidLoad", &[]);
    this
}

extern "C" fn scene_init_with_size(this: Id, _selector: Sel, size: Size) -> Id {
    ensure_scene_state(this, size);
    runtime::send(this, "sceneDidLoad", &[]);
    this
}

extern "C" fn scene_get_size(this: Id, _selector: Sel) -> Size {
    scene_size(this)
}

extern "C" fn scene_set_size(this: Id, _selector: Sel, size: Size) {
    let old_size = scene_size(this);
    with_scene_mut(this, |state| state.size = size);
    if old_size != size {
        notify_did_change_size(this, old_size);
    }
}

extern "C" fn scene_scale_mode(this: Id, _selector: Sel) -> isize {
    scene_state(this).scale_mode
}

extern "C" fn scene_set_scale_mode(this: Id, _selector: Sel, mode: isize) {
    with_scene_mut(this, |state| state.scale_mode = mode);
}

extern "C" fn scene_background_color(this: Id, _selector: Sel) -> Id {
    let state = scene_state(this);
    color_object_or_make(state.background_color_object, state.background_color)
}

extern "C" fn scene_set_background_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_SCENE_BACKGROUND);
    with_scene_mut(this, |state| {
        state.background_color = rgba;
        state.background_color_object = color;
    });
}

extern "C" fn scene_anchor_point(this: Id, _selector: Sel) -> Point {
    scene_state(this).anchor_point
}

extern "C" fn scene_set_anchor_point(this: Id, _selector: Sel, anchor: Point) {
    with_scene_mut(this, |state| state.anchor_point = anchor);
}

extern "C" fn scene_camera(this: Id, _selector: Sel) -> Id {
    scene_state(this).camera
}

extern "C" fn scene_set_camera(this: Id, _selector: Sel, camera: Id) {
    note_named(camera);
    with_scene_mut(this, |state| state.camera = camera);
}

extern "C" fn scene_get_view(this: Id, _selector: Sel) -> Id {
    scene_view(this)
}

extern "C" fn scene_physics_world(this: Id, _selector: Sel) -> Id {
    let existing = scene_state(this).physics_world;
    if existing != 0 {
        return existing;
    }
    let world = create_world(this);
    with_scene_mut(this, |state| state.physics_world = world);
    world
}

extern "C" fn scene_delegate(this: Id, _selector: Sel) -> Id {
    scene_state(this).delegate
}

extern "C" fn scene_set_delegate(this: Id, _selector: Sel, delegate: Id) {
    note_named(delegate);
    with_scene_mut(this, |state| state.delegate = delegate);
}

extern "C" fn scene_listener(this: Id, _selector: Sel) -> Id {
    scene_state(this).listener
}

extern "C" fn scene_set_listener(this: Id, _selector: Sel, listener: Id) {
    note_named(listener);
    with_scene_mut(this, |state| state.listener = listener);
}

extern "C" fn scene_convert_point_from_view(this: Id, _selector: Sel, point: Point) -> Point {
    convert_point_from_view(this, scene_view(this), point)
}

extern "C" fn scene_convert_point_to_view(this: Id, _selector: Sel, point: Point) -> Point {
    convert_point_to_view(this, scene_view(this), point)
}

extern "C" fn scene_noop(_this: Id, _selector: Sel) {}
extern "C" fn scene_noop_object(_this: Id, _selector: Sel, _object: Id) {}
extern "C" fn scene_noop_size(_this: Id, _selector: Sel, _size: Size) {}
extern "C" fn scene_noop_f64(_this: Id, _selector: Sel, _time: f64) {}
