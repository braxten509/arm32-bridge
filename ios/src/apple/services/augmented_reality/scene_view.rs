//! `ARSCNView`: SceneKit's scene over the camera's picture, its camera moved as the phone turns.
//!
//! Used by `super::register`. Uses `view_parts`, `camera`, `frame`, SceneKit's matrices and
//! `graphics::drawing` for snapshots.
//!
//! The view adds a camera node of its own to the game's scene and looks through it. Anchors get nodes as
//! the delegate says.
//!
//! Main parts, in order: `register`, setting a view up, each new frame, what a game asks of the view, and
//! snapshots.

use std::arch::aarch64::float32x4_t;

use super::view_parts::{self, Graph};
use super::{anchors, camera, frame, has_camera, object_of, ray_casts, vectors};
use crate::apple::graphics::drawing::{self, Bitmap, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::scene_kit::math::{ScnMatrix4, ScnVector3};
use crate::apple::media::video_toolbox::pictures;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// As large as `SCNView`, which it builds on.
const VIEW_INSTANCE_SIZE: usize = 16;
const CAMERA_NODE: &str = "augmentedCameraNode";
const SET_UP: &str = "augmentedSetUp";
const NEAR: f64 = 0.001;
const FAR: f64 = 1000.0;
/// The light intensity of a lighting environment left as it is.
const NEUTRAL_INTENSITY: f64 = 1000.0;

const GRAPH: Graph = Graph {
    delegate: "renderer",
    node_class: "SCNNode",
    add: "addChildNode:",
    remove: "removeFromParentNode",
    parent: "parentNode",
    place: place_node,
};

pub(super) fn register() {
    let view = define_class("ARSCNView", "SCNView", VIEW_INSTANCE_SIZE);
    methods(
        view,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("initWithFrame:options:", init_with_options as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("dealloc", dealloc as usize),
            ("delegate", view_parts::delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("session", session as usize),
            ("setSession:", set_session as usize),
            ("setScene:", set_scene as usize),
            ("gamebridgeSessionMoved", session_moved as usize),
            ("anchorForNode:", anchor_for_node as usize),
            ("nodeForAnchor:", node_for_anchor as usize),
            ("hitTest:types:", hit_test as usize),
            ("raycastQueryFromPoint:allowingTarget:alignment:", ray_query as usize),
            ("unprojectPoint:ontoPlaneWithTransform:", unproject as usize),
            ("automaticallyUpdatesLighting", updates_lighting as usize),
            ("setAutomaticallyUpdatesLighting:", set_updates_lighting as usize),
            ("rendersCameraGrain", renders_grain as usize),
            ("setRendersCameraGrain:", set_renders_grain as usize),
            ("rendersMotionBlur", renders_blur as usize),
            ("setRendersMotionBlur:", set_renders_blur as usize),
            ("debugOptions", debug_options as usize),
            ("setDebugOptions:", set_debug_options as usize),
            ("snapshot", snapshot as usize),
            ("unprojectPoint:", unproject_point as usize),
        ],
    );
}

// ----- Setting a view up -----

fn set_up(view: Id) -> Id {
    if view == 0 || property_get(view, SET_UP).is_some() {
        return view;
    }
    property_set(view, SET_UP, 1);
    // A new one takes several fingers and is white behind its scene.
    runtime::send(view, "setMultipleTouchEnabled:", &[1]);
    if runtime::send(view, "backgroundColor", &[]) == 0 {
        let white = runtime::send(runtime::class_named("UIColor"), "whiteColor", &[]);
        runtime::send(view, "setBackgroundColor:", &[white]);
    }
    // Without a camera it has no session, scene or camera of its own, as in the simulator.
    if !has_camera() {
        return view;
    }
    let camera_node = runtime::send(runtime::class_named("SCNNode"), "node", &[]);
    let lens = runtime::send(runtime::class_named("SCNCamera"), "camera", &[]);
    view_parts::set_real(lens, "setZNear:", NEAR);
    view_parts::set_real(lens, "setZFar:", FAR);
    runtime::send(camera_node, "setCamera:", &[lens]);
    property_set_object(view, CAMERA_NODE, camera_node);
    view_parts::watch(view);
    view_parts::session_of(view);
    // A scene the game set before the view was set up stays.
    let scene = match runtime::send(view, "scene", &[]) {
        0 => runtime::send(runtime::class_named("SCNScene"), "scene", &[]),
        scene => scene,
    };
    runtime::send(view, "setScene:", &[scene]);
    view
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let Some(found) = view_parts::inherited("SCNView", "initWithFrame:") else {
        return 0;
    };
    let selector = runtime::sel("initWithFrame:");
    // SAFETY: `initWithFrame:` takes a rectangle and answers the view.
    let initialise: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(found) };
    set_up(initialise(this, selector, frame))
}

extern "C" fn init_with_options(this: Id, selector: Sel, frame: Rect, _options: Id) -> Id {
    init_with_frame(this, selector, frame)
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let Some(found) = view_parts::inherited("SCNView", "initWithCoder:") else {
        return 0;
    };
    let selector = runtime::sel("initWithCoder:");
    // SAFETY: `initWithCoder:` takes the coder and answers the view.
    let initialise: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(found) };
    set_up(initialise(this, selector, coder))
}

extern "C" fn dealloc(this: Id, _: Sel) {
    view_parts::forget(this);
    if let Some(found) = view_parts::inherited("SCNView", "dealloc") {
        // SAFETY: `dealloc` takes nothing.
        let end: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(found) };
        end(this, runtime::sel("dealloc"));
    }
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    view_parts::set_delegate(this, "SCNView", delegate);
}

extern "C" fn session(this: Id, _: Sel) -> Id {
    set_up(this);
    view_parts::session_of(this)
}

extern "C" fn set_session(this: Id, _: Sel, session: Id) {
    set_up(this);
    view_parts::adopt(this, session);
}

/// The camera node goes with whatever scene the game shows.
extern "C" fn set_scene(this: Id, _: Sel, scene: Id) {
    if let Some(found) = view_parts::inherited("SCNView", "setScene:") {
        // SAFETY: `setScene:` takes the scene.
        let set: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(found) };
        set(this, runtime::sel("setScene:"), scene);
    }
    let camera_node = object_of(this, CAMERA_NODE);
    if scene == 0 || camera_node == 0 {
        return;
    }
    runtime::send(camera_node, "removeFromParentNode", &[]);
    let root = runtime::send(scene, "rootNode", &[]);
    runtime::send(root, "addChildNode:", &[camera_node]);
    runtime::send(this, "setPointOfView:", &[camera_node]);
}

// ----- Each new frame -----

fn set_transform(node: Id, matrix: vectors::Matrix) {
    let selector = runtime::sel("setSimdTransform:");
    if let Some(found) = runtime::imp_for(node, selector) {
        let [first, second, third, fourth] = matrix.map(vectors::vector);
        // SAFETY: a `simd_float4x4` travels in the four vector registers.
        let set: extern "C" fn(Id, Sel, float32x4_t, float32x4_t, float32x4_t, float32x4_t) =
            unsafe { std::mem::transmute(found) };
        set(node, selector, first, second, third, fourth);
    }
}

fn place_node(node: Id, anchor: Id) {
    set_transform(node, anchors::transform_of(anchor));
}

/// Has the view's camera see as the phone's does, for SceneKit's depths from -1 to 1.
fn move_camera(view: Id, seen: &camera::View) {
    let camera_node = object_of(view, CAMERA_NODE);
    if camera_node == 0 {
        return;
    }
    let orientation = view_parts::orientation();
    set_transform(
        camera_node,
        vectors::rigid_inverse(&camera::view_matrix(seen, orientation)),
    );
    let lens = runtime::send(camera_node, "camera", &[]);
    let (near, far) = (view_parts::real_of(lens, "zNear"), view_parts::real_of(lens, "zFar"));
    let size = view_parts::size_of(view);
    // A camera the game gave unusable clip distances keeps the projection it has.
    if seen.is_empty() || !camera::projects(size, near, far) {
        return;
    }
    let mut matrix = camera::projection(seen, orientation, size, near, far);
    matrix[2][2] = ((far + near) / (near - far)) as f32;
    matrix[3][2] = (2.0 * far * near / (near - far)) as f32;
    let selector = runtime::sel("setProjectionTransform:");
    if let Some(found) = runtime::imp_for(lens, selector) {
        // SAFETY: the setter takes an `SCNMatrix4`.
        let set: extern "C" fn(Id, Sel, ScnMatrix4) = unsafe { std::mem::transmute(found) };
        let values = vectors::flat(&matrix);
        set(lens, selector, ScnMatrix4 { values });
    }
}

extern "C" fn session_moved(this: Id, _: Sel) {
    view_parts::show_camera(this);
    let current = view_parts::current_frame(this);
    if current == 0 {
        return;
    }
    let scene = runtime::send(this, "scene", &[]);
    let root = match scene {
        0 => 0,
        scene => runtime::send(scene, "rootNode", &[]),
    };
    move_camera(this, &frame::view_of(current));
    view_parts::follow_anchors(this, &GRAPH, root, current);
    let lights = updates_lighting(this, 0);
    if let Some(intensity) = frame::intensity_of(current).filter(|_| lights && scene != 0) {
        let environment = runtime::send(scene, "lightingEnvironment", &[]);
        view_parts::set_real(environment, "setIntensity:", intensity / NEUTRAL_INTENSITY);
    }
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

/// The ray through a point of the view, once a frame has come.
fn ray_at(view: Id, at: Point) -> Option<([f32; 3], [f32; 3])> {
    let current = view_parts::current_frame(view);
    (current != 0).then(|| {
        let seen = frame::view_of(current);
        camera::ray_through(&seen, at, view_parts::orientation(), view_parts::size_of(view))
    })
}

extern "C" fn ray_query(this: Id, _: Sel, at: Point, target: isize, alignment: isize) -> Id {
    ray_at(this, at).map_or(0, |(origin, direction)| {
        ray_casts::query(origin, direction, target, alignment)
    })
}

extern "C" fn unproject(
    this: Id,
    _: Sel,
    at: Point,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) -> float32x4_t {
    let plane = vectors::matrix_in(first, second, third, fourth);
    // Zeros without a frame, as an iPhone without a camera answers; not a number where the ray misses.
    let found = ray_at(this, at).map_or([0.0; 3], |(origin, direction)| {
        camera::meet_plane(origin, direction, &plane)
    });
    vectors::vector3(found)
}

fn flag(view: Id, key: &'static str, usual: bool) -> bool {
    property_get(view, key).map_or(usual, |value| value != 0)
}

extern "C" fn updates_lighting(this: Id, _: Sel) -> bool {
    flag(this, "augmentedLighting", has_camera())
}

extern "C" fn set_updates_lighting(this: Id, _: Sel, on: bool) {
    property_set(this, "augmentedLighting", u64::from(on));
}

extern "C" fn renders_grain(this: Id, _: Sel) -> bool {
    flag(this, "augmentedGrain", has_camera())
}

extern "C" fn set_renders_grain(this: Id, _: Sel, on: bool) {
    property_set(this, "augmentedGrain", u64::from(on));
}

extern "C" fn renders_blur(this: Id, _: Sel) -> bool {
    flag(this, "augmentedBlur", false)
}

extern "C" fn set_renders_blur(this: Id, _: Sel, on: bool) {
    property_set(this, "augmentedBlur", u64::from(on));
}

extern "C" fn debug_options(this: Id, _: Sel) -> usize {
    property_get(this, "augmentedDebug").unwrap_or(0) as usize
}

/// Kept for the game to read back: nothing extra is drawn.
extern "C" fn set_debug_options(this: Id, _: Sel, options: usize) {
    property_set(this, "augmentedDebug", options as u64);
}

/// A view that looks through nothing answers the point it was asked about, as the simulator's does.
extern "C" fn unproject_point(this: Id, _: Sel, point: ScnVector3) -> ScnVector3 {
    let found = view_parts::inherited("SCNView", "unprojectPoint:");
    let (Some(found), true) = (found, runtime::send(this, "pointOfView", &[]) != 0) else {
        return point;
    };
    // SAFETY: `unprojectPoint:` takes and answers an `SCNVector3`.
    let unproject: extern "C" fn(Id, Sel, ScnVector3) -> ScnVector3 = unsafe { std::mem::transmute(found) };
    unproject(this, runtime::sel("unprojectPoint:"), point)
}

// ----- Snapshots -----

/// The view as it looks: the scene over the camera's last picture, a point of it for each pixel.
extern "C" fn snapshot(this: Id, _: Sel) -> Id {
    let Some(found) = view_parts::inherited("SCNView", "snapshot") else {
        return 0;
    };
    // SAFETY: `snapshot` takes nothing and answers a picture.
    let take: extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(found) };
    let scene = take(this, runtime::sel("snapshot"));
    if scene == 0 {
        return 0;
    }
    let current = view_parts::current_frame(this);
    let behind = (current != 0).then(|| over_camera(this, scene, current)).flatten();
    behind.unwrap_or_else(|| {
        let pixels = runtime::send(scene, "CGImage", &[]);
        counted::autorelease(drawing::uikit_image_from_cg(pixels, 1.0, 0))
    })
}

fn over_camera(view: Id, scene: Id, current: Id) -> Option<Id> {
    let drawn = drawing::image_bitmap(runtime::send(scene, "CGImage", &[]))?;
    let picture = pictures::read(frame::image_of(current))?;
    if drawn.bits_per_pixel != 32 || drawn.info != PREMULTIPLIED_LAST {
        return None;
    }
    let seen = frame::view_of(current);
    let [a, b, c, d, move_x, move_y] =
        camera::display_transform(&seen, view_parts::orientation(), view_parts::size_of(view));
    // Back from the view to the picture, both from 0 to 1.
    let measure = a * d - b * c;
    if measure.abs() < f64::EPSILON {
        return None;
    }
    let mut data = drawn.data.clone();
    for (row, line) in data.chunks_mut(drawn.bytes_per_row).take(drawn.height).enumerate() {
        let down = (row as f64 + 0.5) / drawn.height as f64 - move_y;
        for (column, pixel) in line.chunks_exact_mut(4).take(drawn.width).enumerate() {
            let across = (column as f64 + 0.5) / drawn.width as f64 - move_x;
            let x = ((d * across - c * down) / measure * picture.width as f64) as usize;
            let y = ((a * down - b * across) / measure * picture.height as f64) as usize;
            let place = (y.min(picture.height - 1) * picture.width + x.min(picture.width - 1)) * 4;
            let behind = u32::from(255 - pixel[3]);
            for (part, &camera) in pixel.iter_mut().zip(&picture.rgba[place..place + 3]) {
                *part = part.saturating_add(((u32::from(camera) * behind + 127) / 255) as u8);
            }
            pixel[3] = 255;
        }
    }
    let image = drawing::make_image(Bitmap {
        data,
        width: drawn.width,
        height: drawn.height,
        bits_per_pixel: drawn.bits_per_pixel,
        bytes_per_row: drawn.bytes_per_row,
        info: drawn.info,
        space: drawn.space,
    });
    let made = drawing::uikit_image_from_cg(image, 1.0, 0);
    counted::release(image);
    Some(counted::autorelease(made))
}
