//! `ARSKView`: a SpriteKit scene over the camera's picture, with a node at each anchor seen.
//!
//! Used by `super::register`. Uses `view_parts`, `camera`, `frame` and SpriteKit.
//!
//! On each frame every anchor's node is put where the anchor is seen, smaller the farther it is, and hidden
//! when it lies behind the camera.
//!
//! Main parts, in order: `register`, setting a view up, each new frame, and what a game asks of the view.

use super::view_parts::{self, Graph, Shown};
use super::{anchors, camera, frame, ray_casts, vectors};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::sprite_kit;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// As large as `SKView`, which it builds on.
const VIEW_INSTANCE_SIZE: usize = 16;
const SET_UP: &str = "augmentedSetUp";
/// A node's height above its anchor, in meters, to tell which way is up on the screen.
const UP_STEP: f32 = 0.1;
/// The least and most a node is scaled for its distance.
const SCALES: (f64, f64) = (0.05, 20.0);

const GRAPH: Graph = Graph {
    delegate: "view",
    node_class: "SKNode",
    add: "addChild:",
    remove: "removeFromParent",
    parent: "parent",
    // Placed on every frame instead, as the camera moves.
    place: |_, _| {},
};

pub(super) fn register() {
    let view = define_class("ARSKView", "SKView", VIEW_INSTANCE_SIZE);
    methods(
        view,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("dealloc", dealloc as usize),
            ("delegate", view_parts::delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("session", session as usize),
            ("setSession:", set_session as usize),
            ("gamebridgeSessionMoved", session_moved as usize),
            ("anchorForNode:", anchor_for_node as usize),
            ("nodeForAnchor:", node_for_anchor as usize),
            ("hitTest:types:", hit_test as usize),
            ("raycastQueryFromPoint:allowingTarget:alignment:", ray_query as usize),
        ],
    );
}

// ----- Setting a view up -----

fn set_up(view: Id) -> Id {
    if view != 0 && property_get(view, SET_UP).is_none() {
        crate::apple::shared::properties::property_set(view, SET_UP, 1);
        view_parts::watch(view);
        view_parts::session_of(view);
    }
    view
}

fn initialise_with(message: &str, this: Id, argument: Rect) -> Id {
    let Some(found) = view_parts::inherited("SKView", message) else {
        return 0;
    };
    // SAFETY: `initWithFrame:` takes a rectangle and answers the view.
    let initialise: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(found) };
    initialise(this, runtime::sel(message), argument)
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    set_up(initialise_with("initWithFrame:", this, frame))
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let Some(found) = view_parts::inherited("SKView", "initWithCoder:") else {
        return 0;
    };
    // SAFETY: `initWithCoder:` takes the coder and answers the view.
    let initialise: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(found) };
    set_up(initialise(this, runtime::sel("initWithCoder:"), coder))
}

extern "C" fn dealloc(this: Id, _: Sel) {
    view_parts::forget(this);
    if let Some(found) = view_parts::inherited("SKView", "dealloc") {
        // SAFETY: `dealloc` takes nothing.
        let end: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(found) };
        end(this, runtime::sel("dealloc"));
    }
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    view_parts::set_delegate(this, "SKView", delegate);
}

extern "C" fn session(this: Id, _: Sel) -> Id {
    set_up(this);
    view_parts::session_of(this)
}

extern "C" fn set_session(this: Id, _: Sel, session: Id) {
    set_up(this);
    view_parts::adopt(this, session);
}

// ----- Each new frame -----

extern "C" fn session_moved(this: Id, _: Sel) {
    let shown = view_parts::show_camera(this);
    let scene = runtime::send(this, "scene", &[]);
    sprite_kit::show_camera_through(this, shown);
    runtime::send(this, "setAllowsTransparency:", &[usize::from(shown)]);
    let current = view_parts::current_frame(this);
    if current == 0 || scene == 0 {
        return;
    }
    view_parts::follow_anchors(this, &GRAPH, scene, current);
    let seen = frame::view_of(current);
    for held in view_parts::shown_by(this) {
        if held.node != 0 {
            place(this, scene, &seen, held);
        }
    }
}

fn place(view: Id, scene: Id, seen: &camera::View, held: Shown) {
    let orientation = view_parts::orientation();
    let size = view_parts::size_of(view);
    let transform = anchors::transform_of(held.anchor);
    let at = [transform[3][0], transform[3][1], transform[3][2]];
    let in_view = vectors::apply_point(&camera::view_matrix(seen, orientation), at);
    let distance = f64::from(-in_view[2]);
    runtime::send(held.node, "setHidden:", &[usize::from(distance <= 0.0)]);
    if distance <= 0.0 {
        return;
    }
    let point = camera::project(seen, at, orientation, size);
    let above = camera::project(seen, [at[0], at[1] + UP_STEP, at[2]], orientation, size);
    view_parts::set_point(held.node, "setPosition:", in_scene(view, scene, point));
    let scale = (1.0 / distance).clamp(SCALES.0, SCALES.1);
    view_parts::set_real(held.node, "setXScale:", held.scale[0] * scale);
    view_parts::set_real(held.node, "setYScale:", held.scale[1] * scale);
    // Upright in the world; SpriteKit turns against the clock.
    let lean = (above.x - point.x).atan2(point.y - above.y);
    view_parts::set_real(held.node, "setZRotation:", -lean);
}

fn in_scene(view: Id, scene: Id, point: Point) -> Point {
    let selector = runtime::sel("convertPoint:toScene:");
    runtime::imp_for(view, selector).map_or(point, |found| {
        // SAFETY: the message takes a point and a scene and answers a point.
        let convert: extern "C" fn(Id, Sel, Point, Id) -> Point = unsafe { std::mem::transmute(found) };
        convert(view, selector, point, scene)
    })
}

// ----- What a game asks of the view -----

extern "C" fn anchor_for_node(this: Id, _: Sel, node: Id) -> Id {
    view_parts::anchor_of(this, &GRAPH, node)
}

extern "C" fn node_for_anchor(this: Id, _: Sel, anchor: Id) -> Id {
    view_parts::node_of(this, anchor)
}

extern "C" fn hit_test(this: Id, selector: Sel, _at: Point, _types: usize) -> Id {
    ray_casts::nothing_found(this, selector)
}

extern "C" fn ray_query(this: Id, _: Sel, at: Point, target: isize, alignment: isize) -> Id {
    let current = view_parts::current_frame(this);
    if current == 0 {
        return 0;
    }
    let seen = frame::view_of(current);
    let (origin, direction) = camera::ray_through(&seen, at, view_parts::orientation(), view_parts::size_of(this));
    ray_casts::query(origin, direction, target, alignment)
}
