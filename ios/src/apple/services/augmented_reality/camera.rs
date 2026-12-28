//! `ARCamera`: where the camera looks, how its lens maps the world onto pictures, and pictures onto a screen.
//!
//! Used by `frame` and the AR views. Uses `super::vectors`.
//!
//! As on an iPhone, the camera's own axes are those of a phone lying on its side with its usual home button
//! on the right: x to the right of the picture, y up, and z out of the screen.
//!
//! Main parts, in order: `View`, `register`, the maths of views, lenses and screens, and what a camera answers.

use std::arch::aarch64::float32x4_t;

use super::new_object;
use super::vectors::{self, Float3x3, Float4x4, Matrix};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{Id, Sel};

const INSTANCE_SIZE: usize = 8;
/// `UIInterfaceOrientation`s.
pub(super) const PORTRAIT: isize = 1;
pub(super) const UPSIDE_DOWN: isize = 2;
pub(super) const LANDSCAPE_RIGHT: isize = 3;
pub(super) const LANDSCAPE_LEFT: isize = 4;
/// The nearest and farthest of `projectionMatrix`.
const NEAR: f64 = 0.001;
const FAR: f64 = 1000.0;

/// What a camera saw at one moment.
#[derive(Clone, Copy, Default)]
pub(super) struct View {
    /// From the camera's axes to the world's.
    pub transform: Matrix,
    /// The focal lengths and the middle, in pixels of the picture: `fx`, `fy`, `cx`, `cy`.
    pub lens: [f32; 4],
    pub width: f32,
    pub height: f32,
    pub tracking: isize,
    pub reason: isize,
    pub exposure: f64,
}

impl View {
    /// A camera a game made itself, which saw nothing.
    pub(super) fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

static VIEWS: PerObject<View> = PerObject::new();

pub(super) fn register() {
    let camera = define_class("ARCamera", "NSObject", INSTANCE_SIZE);
    methods(
        camera,
        &[
            ("transform", gives_vectors!(transform)),
            ("intrinsics", gives_vectors!(intrinsics)),
            ("imageResolution", resolution as usize),
            ("exposureDuration", exposure_duration as usize),
            ("exposureOffset", exposure_offset as usize),
            ("trackingState", tracking_state as usize),
            ("trackingStateReason", tracking_reason as usize),
            ("eulerAngles", euler_angles as usize),
            ("projectionMatrix", gives_vectors!(plain_projection)),
            ("viewMatrixForOrientation:", gives_vectors!(view_matrix_for)),
            (
                "projectionMatrixForOrientation:viewportSize:zNear:zFar:",
                gives_vectors!(projection_for),
            ),
            ("projectPoint:orientation:viewportSize:", project_point as usize),
            (
                "unprojectPoint:ontoPlaneWithTransform:orientation:viewportSize:",
                unproject_point as usize,
            ),
            ("copyWithZone:", same as usize),
            ("description", description as usize),
        ],
    );
    sweeper::sweep_releasing_class(camera, ended);
}

fn ended(camera: Id) {
    VIEWS.forget(camera);
}

/// A camera object of this view, held by the caller.
pub(super) fn make(view: View) -> Id {
    let made = new_object("ARCamera");
    VIEWS.set(made, view);
    made
}

/// The view a camera object holds.
pub(super) fn view_of(camera: Id) -> View {
    VIEWS.read(camera, |view| *view).unwrap_or_default()
}

// ----- Views, lenses and screens -----

/// From the camera's axes to those of a screen held in `orientation`: x right, y up.
fn screen_turn(orientation: isize) -> Matrix {
    let (right, up) = match orientation {
        PORTRAIT => ([0.0, -1.0], [1.0, 0.0]),
        UPSIDE_DOWN => ([0.0, 1.0], [-1.0, 0.0]),
        LANDSCAPE_LEFT => ([-1.0, 0.0], [0.0, -1.0]),
        _ => ([1.0, 0.0], [0.0, 1.0]),
    };
    let mut turn = vectors::IDENTITY;
    turn[0][0] = right[0];
    turn[0][1] = right[1];
    turn[1][0] = up[0];
    turn[1][1] = up[1];
    turn
}

/// A point of the picture, in pixels, on the picture as that screen shows it, and that picture's size.
fn turned(view: &View, orientation: isize, [u, v]: [f32; 2]) -> [f32; 2] {
    match orientation {
        PORTRAIT => [view.height - v, u],
        UPSIDE_DOWN => [v, view.width - u],
        LANDSCAPE_LEFT => [view.width - u, view.height - v],
        _ => [u, v],
    }
}

/// The lens and size of the picture as that screen shows it.
fn shown(view: &View, orientation: isize) -> ([f32; 4], [f32; 2]) {
    let [fx, fy, cx, cy] = view.lens;
    let middle = turned(view, orientation, [cx, cy]);
    match orientation {
        PORTRAIT | UPSIDE_DOWN => ([fy, fx, middle[0], middle[1]], [view.height, view.width]),
        _ => ([fx, fy, middle[0], middle[1]], [view.width, view.height]),
    }
}

/// How much the picture is enlarged to fill a screen, losing what hangs over.
fn fill(size: [f32; 2], viewport: Size) -> f32 {
    let across = viewport.width as f32 / size[0].max(1.0);
    let down = viewport.height as f32 / size[1].max(1.0);
    across.max(down)
}

/// From the world's axes to a screen's.
pub(super) fn view_matrix(view: &View, orientation: isize) -> Matrix {
    if view.is_empty() {
        return vectors::IDENTITY;
    }
    vectors::multiply(&screen_turn(orientation), &vectors::rigid_inverse(&view.transform))
}

/// Whether there is a projection for a screen of this size with these clip distances: it needs a size,
/// and a near plane in front of the camera and short of the far one.
pub(super) fn projects(viewport: Size, near: f64, far: f64) -> bool {
    let size = viewport.width > 0.0 && viewport.height > 0.0;
    size && viewport.width.is_finite() && viewport.height.is_finite() && near > 0.0 && near < far && far.is_finite()
}

/// From a screen's axes to what is seen on it, for depths from 0 to 1 as Metal has them.
pub(super) fn projection(view: &View, orientation: isize, viewport: Size, near: f64, far: f64) -> Matrix {
    let ([fx, fy, cx, cy], size) = shown(view, orientation);
    let scale = fill(size, viewport);
    let (width, height) = (viewport.width as f32, viewport.height as f32);
    let mut matrix = [[0.0f32; 4]; 4];
    if view.is_empty() || !projects(viewport, near, far) {
        return vectors::IDENTITY;
    }
    matrix[0][0] = 2.0 * scale * fx / width;
    matrix[1][1] = 2.0 * scale * fy / height;
    matrix[2][0] = -2.0 * scale * (cx - size[0] / 2.0) / width;
    matrix[2][1] = 2.0 * scale * (cy - size[1] / 2.0) / height;
    matrix[2][2] = (far / (near - far)) as f32;
    matrix[2][3] = -1.0;
    matrix[3][2] = (near * far / (near - far)) as f32;
    matrix
}

/// Where a point of the world is seen on a screen, in points from its top left.
pub(super) fn project(view: &View, point: [f32; 3], orientation: isize, viewport: Size) -> Point {
    let [x, y, z] = vectors::apply_point(&view_matrix(view, orientation), point);
    let ([fx, fy, cx, cy], size) = shown(view, orientation);
    if view.is_empty() || z.abs() < f32::EPSILON {
        return Point::default();
    }
    let scale = fill(size, viewport);
    let across = fx * x / -z + cx - size[0] / 2.0;
    let down = -fy * y / -z + cy - size[1] / 2.0;
    Point {
        x: viewport.width / 2.0 + f64::from(scale * across),
        y: viewport.height / 2.0 + f64::from(scale * down),
    }
}

/// The start and direction, in the world, of the ray through a point of a screen.
pub(super) fn ray_through(view: &View, at: Point, orientation: isize, viewport: Size) -> ([f32; 3], [f32; 3]) {
    if view.is_empty() {
        return ([0.0; 3], [0.0; 3]);
    }
    let ([fx, fy, cx, cy], size) = shown(view, orientation);
    let scale = fill(size, viewport).max(f32::EPSILON);
    let across = (at.x - viewport.width / 2.0) as f32 / scale + size[0] / 2.0;
    let down = (at.y - viewport.height / 2.0) as f32 / scale + size[1] / 2.0;
    let seen = [
        (across - cx) / fx.max(f32::EPSILON),
        -(down - cy) / fy.max(f32::EPSILON),
        -1.0,
    ];
    let back = vectors::rigid_inverse(&view_matrix(view, orientation));
    let origin = [back[3][0], back[3][1], back[3][2]];
    (origin, vectors::normalized(vectors::apply_direction(&back, seen)))
}

/// From a place in the picture to the place on a screen, both from 0 to 1, as the six numbers of a
/// `CGAffineTransform`.
pub(super) fn display_transform(view: &View, orientation: isize, viewport: Size) -> [f64; 6] {
    if view.is_empty() {
        return [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    }
    let (_, size) = shown(view, orientation);
    let scale = f64::from(fill(size, viewport));
    let screen = |place: [f32; 2]| {
        let [column, row] = turned(view, orientation, [place[0] * view.width, place[1] * view.height]);
        let across = 0.5 + scale * f64::from(column - size[0] / 2.0) / viewport.width.max(f64::EPSILON);
        let down = 0.5 + scale * f64::from(row - size[1] / 2.0) / viewport.height.max(f64::EPSILON);
        [across, down]
    };
    let start = screen([0.0, 0.0]);
    let (right, below) = (screen([1.0, 0.0]), screen([0.0, 1.0]));
    [
        right[0] - start[0],
        right[1] - start[1],
        below[0] - start[0],
        below[1] - start[1],
        start[0],
        start[1],
    ]
}

/// Pitch, yaw and roll, turned in the order roll, pitch, yaw.
pub(super) fn euler(transform: &Matrix) -> [f32; 3] {
    let pitch = (-transform[2][1]).clamp(-1.0, 1.0).asin();
    let yaw = transform[2][0].atan2(transform[2][2]);
    let roll = transform[0][1].atan2(transform[1][1]);
    [pitch, yaw, roll]
}

// ----- What a camera answers -----

extern "C" fn transform(this: Id, _: Sel) -> Float4x4 {
    vectors::matrix_out(view_of(this).transform)
}

extern "C" fn intrinsics(this: Id, _: Sel) -> Float3x3 {
    let [fx, fy, cx, cy] = view_of(this).lens;
    let columns = [[fx, 0.0, 0.0], [0.0, fy, 0.0], [cx, cy, 1.0]];
    Float3x3(columns.map(vectors::vector3))
}

extern "C" fn resolution(this: Id, _: Sel) -> Size {
    let view = view_of(this);
    Size {
        width: f64::from(view.width),
        height: f64::from(view.height),
    }
}

extern "C" fn exposure_duration(this: Id, _: Sel) -> f64 {
    view_of(this).exposure
}

/// The bias of the exposure, which stays Android's own.
extern "C" fn exposure_offset(_: Id, _: Sel) -> f32 {
    0.0
}

extern "C" fn tracking_state(this: Id, _: Sel) -> isize {
    view_of(this).tracking
}

extern "C" fn tracking_reason(this: Id, _: Sel) -> isize {
    view_of(this).reason
}

extern "C" fn euler_angles(this: Id, _: Sel) -> float32x4_t {
    vectors::vector3(euler(&view_of(this).transform))
}

extern "C" fn plain_projection(this: Id, _: Sel) -> Float4x4 {
    let view = view_of(this);
    if view.is_empty() {
        return vectors::matrix_out([[0.0; 4]; 4]);
    }
    let picture = Size {
        width: f64::from(view.width),
        height: f64::from(view.height),
    };
    vectors::matrix_out(projection(&view, LANDSCAPE_RIGHT, picture, NEAR, FAR))
}

extern "C" fn view_matrix_for(this: Id, _: Sel, orientation: isize) -> Float4x4 {
    vectors::matrix_out(view_matrix(&view_of(this), orientation))
}

extern "C" fn projection_for(this: Id, _: Sel, orientation: isize, viewport: Size, near: f64, far: f64) -> Float4x4 {
    vectors::matrix_out(projection(&view_of(this), orientation, viewport, near, far))
}

extern "C" fn project_point(this: Id, _: Sel, point: float32x4_t, orientation: isize, viewport: Size) -> Point {
    project(&view_of(this), vectors::numbers3(point), orientation, viewport)
}

/// Where the ray through a point of the screen meets a plane (the x and z of `plane`), or not a number.
pub(super) fn meet_plane(origin: [f32; 3], direction: [f32; 3], plane: &Matrix) -> [f32; 3] {
    let normal = [plane[1][0], plane[1][1], plane[1][2]];
    let on_plane = [plane[3][0], plane[3][1], plane[3][2]];
    let facing = vectors::dot(direction, normal);
    let towards = std::array::from_fn(|i| on_plane[i] - origin[i]);
    let distance = vectors::dot(towards, normal) / facing;
    if facing.abs() < 1e-6 || !(0.0..f32::INFINITY).contains(&distance) {
        return [f32::NAN; 3];
    }
    std::array::from_fn(|i| origin[i] + distance * direction[i])
}

#[allow(clippy::too_many_arguments)]
extern "C" fn unproject_point(
    this: Id,
    _: Sel,
    at: Point,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
    orientation: isize,
    viewport: Size,
) -> float32x4_t {
    let plane = vectors::matrix_in(first, second, third, fourth);
    let view = view_of(this);
    // As an iPhone answers for a camera that saw nothing.
    if view.is_empty() {
        return vectors::vector3([0.0; 3]);
    }
    let (origin, direction) = ray_through(&view, at, orientation, viewport);
    vectors::vector3(meet_plane(origin, direction, &plane))
}

/// A camera never changes, so it is its own copy.
extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let view = view_of(this);
    let text = format!(
        "<ARCamera: {this:#x} imageResolution=({:.0}, {:.0}) trackingState={}>",
        view.width, view.height, view.tracking
    );
    string::hand_out(&text)
}
