//! Where the lamps of a scene stand and what they can see, for the shadows of everything else.
//!
//! Used by `super::{camera_light, chip}`. Uses `super::math`, `crate::apple::graphics::drawing` and
//! `crate::apple::shared::{properties, stored_settings}`.
//!
//! Apple's page of `SCNLight.castsShadow` names the two kinds that cast shadows, far lights and spots. Each looks
//! at the scene once, and what it can't see lies in its shadow. Only the graphics chip draws them.
//!
//! Main parts, in order: `Shadow` with `shadow_of`, `Seen`, and `Outlook` with `outlook_of`.

use std::f32::consts::PI;

use super::light_space::color_in_light;
use super::math::{
    matrix4_multiply, matrix4_orthographic, matrix4_perspective, matrix4_transform_point, matrix4_transform_vector4,
    matrix4_try_invert, vector3_dot, vector3_normalize, vector3_scale, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY,
};
use crate::apple::graphics::drawing;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::stored_settings::stored_setting;
use crate::apple_objects::runtime::{self, Id};

/// How many dots wide the picture of a lamp is that the game doesn't tell; and the limits when it does.
const FAR_DOTS: usize = 2048;
const SPOT_DOTS: usize = 1024;
const FEWEST_DOTS: f64 = 64.0;
const MOST_DOTS: f64 = 4096.0;
/// Sizes grow in this many steps for each doubling, so that shadows don't crawl while the camera turns.
const SIZE_STEPS: f32 = 8.0;
/// Limits for what a game may tell a lamp, so that its numbers can be reckoned with.
const LEAST_DEPTH: f32 = 0.001;
const LEAST_ANGLE: f32 = 0.01;
const MOST_BLUR: f32 = 100.0;
const MOST_BIAS: f32 = 1000.0;
const MOST_WIDE: f32 = 1e15;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// How a lamp casts shadows.
#[derive(Clone)]
pub struct Shadow {
    pub(super) color: [f32; 4],
    /// How many dots its edges are blurred over.
    pub(super) radius: f32,
    pub(super) bias: f32,
    pub(super) dots: usize,
    /// Turns the world into what the lamp has in front of it.
    to_lamp: ScnMatrix4,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    /// From one place, with the whole angle in radians, and the nearest and farthest it shines.
    Spot(f32, f32, f32),
    /// From far away onto a square of this half size around the lamp, between two distances.
    Square(f32, f32, f32),
    /// From far away onto whatever the camera sees, up to this distance from it.
    Everything(f32),
}

/// How `light`, which stands as `to_world` says, casts shadows; `None` when it doesn't.
pub(super) fn shadow_of(light: Id, is_far: bool, angle: f32, to_world: ScnMatrix4) -> Option<Shadow> {
    let flag = |name: &str| runtime::send(light, name, &[]) & 0xFF != 0;
    if !flag("castsShadow") {
        return None;
    }
    let number = |name: &str, usual: f64| {
        let told = stored_setting(light, name).map(f64::from_bits);
        told.filter(|told| told.is_finite()).unwrap_or(usual) as f32
    };
    let color = match runtime::send(light, "shadowColor", &[]) {
        0 => BLACK,
        color => drawing::color_rgba(color).map_or(BLACK, |parts| color_in_light(parts.map(|part| part as f32))),
    };
    let (near, far) = (number("zNear", 1.0), number("zFar", 100.0));
    let far = if far - near < LEAST_DEPTH { near + 1.0 } else { far };
    let angle = if angle.is_nan() { LEAST_ANGLE } else { angle };
    let kind = if !is_far {
        Kind::Spot(angle.clamp(LEAST_ANGLE, PI - LEAST_ANGLE), near, far)
    } else if flag("automaticallyAdjustsShadowProjection") {
        match number("maximumShadowDistance", 100.0) {
            distance if distance > 0.0 => Kind::Everything(distance),
            _ => return None,
        }
    } else {
        Kind::Square(number("orthographicScale", 1.0).max(LEAST_DEPTH), near, far)
    };
    let side = |key: &'static str| property_get(light, key).map_or(0.0, f64::from_bits);
    let told = side("shadowMapWidth").max(side("shadowMapHeight"));
    let dots = match (told > 0.0, is_far) {
        (true, _) => told.clamp(FEWEST_DOTS, MOST_DOTS) as usize,
        (false, true) => FAR_DOTS,
        (false, false) => SPOT_DOTS,
    };
    Some(Shadow {
        color,
        radius: number("shadowRadius", 3.0).clamp(0.0, MOST_BLUR),
        bias: number("shadowBias", 1.0).clamp(0.0, MOST_BIAS),
        dots,
        to_lamp: lamp_view(to_world),
        kind,
    })
}

/// The reverse of where a lamp stands and how it is turned, without its size.
fn lamp_view(to_world: ScnMatrix4) -> ScnMatrix4 {
    let values = &to_world.values;
    let row = |start: usize| ScnVector3 {
        x: values[start],
        y: values[start + 1],
        z: values[start + 2],
    };
    let sides = [row(0), row(4), row(8)].map(vector3_normalize);
    let place = row(12);
    let mut view = MATRIX4_IDENTITY;
    for (column, side) in sides.into_iter().enumerate() {
        view.values[column] = side.x;
        view.values[4 + column] = side.y;
        view.values[8 + column] = side.z;
        view.values[12 + column] = -vector3_dot(place, side);
    }
    view
}

/// Something in the scene as a lamp sees it.
pub(super) struct Seen {
    /// The corners of the box around it, in the world.
    pub(super) corners: [ScnVector3; 8],
    pub(super) casts: bool,
}

/// What a lamp sees, for the shaders and for its picture.
pub(super) struct Outlook {
    /// Turns the world into the lamp's picture.
    pub(super) from_world: ScnMatrix4,
    /// How wide a dot is in the world, at a distance of 1 for a spot.
    pub(super) dot: f32,
    /// How much of the picture's depth is as deep as a dot is wide; 0 for a spot.
    pub(super) dot_depth: f32,
}

/// Where `shadow`'s lamp has to look; `None` when nothing casts a shadow the camera could see.
pub(super) fn outlook_of(shadow: &Shadow, seen: &[Seen], view_projection: ScnMatrix4) -> Option<Outlook> {
    if !seen.iter().any(|thing| thing.casts) {
        return None;
    }
    let dots = shadow.dots as f32;
    match shadow.kind {
        Kind::Spot(angle, near, far) => Some(Outlook {
            from_world: matrix4_multiply(shadow.to_lamp, matrix4_perspective(angle, 1.0, near, far)),
            dot: 2.0 * (angle / 2.0).tan() / dots,
            dot_depth: 0.0,
        }),
        Kind::Square(half, near, far) => Some(Outlook {
            from_world: matrix4_multiply(shadow.to_lamp, matrix4_orthographic(half, 1.0, near, far)),
            dot: 2.0 * half / dots,
            dot_depth: 2.0 * half / dots / (far - near),
        }),
        Kind::Everything(farthest) => {
            let onto_lamp = |place: ScnVector3| matrix4_transform_point(shadow.to_lamp, place);
            let everything = bounds(seen.iter().flat_map(|thing| thing.corners).map(onto_lamp))?;
            let casting = seen.iter().filter(|thing| thing.casts);
            let casting = bounds(casting.flat_map(|thing| thing.corners).map(onto_lamp))?;
            let view = camera_corners(view_projection, farthest)
                .and_then(|corners| bounds(corners.into_iter().map(onto_lamp)));
            let (low, high) = match view {
                Some(view) => (view.0.zip(everything.0, f32::max), view.1.zip(everything.1, f32::min)),
                None => everything,
            };
            // Lamps look towards -Z: what casts may lie nearer to the lamp than all the camera sees.
            let (nearest, farthest) = (casting.1.z.max(high.z), low.z);
            let sides = [high.x - low.x, high.y - low.y, nearest - farthest];
            if !sides.iter().all(|&side| side > 0.0 && side < MOST_WIDE) {
                return None;
            }
            let size = stepped(sides[0].max(sides[1]));
            let dot = size / (dots - 1.0);
            let on_dots = |low: f32, high: f32| (((low + high - size) / 2.0) / dot).floor() * dot;
            Some(Outlook {
                from_world: matrix4_multiply(
                    shadow.to_lamp,
                    onto_square(
                        [on_dots(low.x, high.x), on_dots(low.y, high.y)],
                        size + dot,
                        nearest,
                        farthest,
                    ),
                ),
                dot,
                dot_depth: dot / (nearest - farthest),
            })
        }
    }
}

/// A little more than `size`, in steps.
fn stepped(size: f32) -> f32 {
    let step = 2.0f32.powf(size.max(f32::MIN_POSITIVE).log2().floor()) / SIZE_STEPS;
    ((size / step).floor() + 2.0) * step
}

/// Puts a square of the lamp's view with its lower left at `corner` onto the whole picture.
fn onto_square([left, bottom]: [f32; 2], size: f32, nearest: f32, farthest: f32) -> ScnMatrix4 {
    let deep = nearest - farthest;
    let mut matrix = MATRIX4_IDENTITY;
    matrix.values[0] = 2.0 / size;
    matrix.values[5] = 2.0 / size;
    // The nearest is at -1, with room before and behind it for rounding.
    matrix.values[10] = -1.9 / deep;
    matrix.values[12] = -1.0 - left * 2.0 / size;
    matrix.values[13] = -1.0 - bottom * 2.0 / size;
    matrix.values[14] = 0.95 * (nearest + farthest) / deep;
    matrix
}

trait Zipped {
    fn zip(self, other: Self, mix: fn(f32, f32) -> f32) -> Self;
}

impl Zipped for ScnVector3 {
    fn zip(self, other: Self, mix: fn(f32, f32) -> f32) -> Self {
        Self {
            x: mix(self.x, other.x),
            y: mix(self.y, other.y),
            z: mix(self.z, other.z),
        }
    }
}

fn bounds(places: impl Iterator<Item = ScnVector3>) -> Option<(ScnVector3, ScnVector3)> {
    places
        .map(|place| (place, place))
        .reduce(|(low, high), (place, _)| (low.zip(place, f32::min), high.zip(place, f32::max)))
}

/// The corners of what the camera sees, in the world, no farther away than `farthest`.
fn camera_corners(view_projection: ScnMatrix4, farthest: f32) -> Option<[ScnVector3; 8]> {
    let back = matrix4_try_invert(view_projection)?;
    let place = |x: f32, y: f32, z: f32| {
        let [x, y, z, w] = matrix4_transform_vector4(back, [x, y, z, 1.0]);
        ScnVector3 {
            x: x / w,
            y: y / w,
            z: z / w,
        }
    };
    let mut corners = [ScnVector3::default(); 8];
    for (index, (x, y)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .into_iter()
        .enumerate()
    {
        let (near, far) = (place(x, y, -1.0), place(x, y, 1.0));
        let way = far.zip(near, |to, from| to - from);
        let length = vector3_dot(way, way).sqrt();
        let share = (farthest / length.max(f32::MIN_POSITIVE)).min(1.0);
        corners[index] = near;
        corners[index + 4] = near.zip(vector3_scale(way, share), |from, step| from + step);
    }
    let known = corners
        .iter()
        .all(|corner| corner.x.is_finite() && corner.y.is_finite() && corner.z.is_finite());
    known.then_some(corners)
}
