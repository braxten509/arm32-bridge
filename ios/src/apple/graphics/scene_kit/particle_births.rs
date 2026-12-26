//! How the particles of a 3D scene begin: where, which way, how fast, and in what color.
//!
//! Used by `super::particles`. Uses `super::{geometry, geometry_buffers, math, particle_settings, particles}`.
//!
//! Main parts, in order: chance, `Nursery`, directions, and colors.

use std::sync::{Arc, Mutex};

use super::geometry::{decoded_mesh, geometry_bounds};
use super::geometry_buffers::DecodedMesh;
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_cross, vector3_length,
    vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY, VECTOR3_ZERO,
};
use super::particle_settings::Settings;
use super::particles::Particle;

/// `SCNParticleBirthLocation` and `SCNParticleBirthDirection`.
const IN_VOLUME: isize = 1;
const AT_CORNER: isize = 2;
const ALONG_SURFACE: isize = 1;
const ANY_WAY: isize = 2;

/// Between 0 and 1.
fn chance() -> f64 {
    static STATE: Mutex<u64> = Mutex::new(0x9E37_79B9_7F4A_7C15);
    let mut state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

/// A value and how far around it others may be.
pub(super) fn varied((value, variation): (f64, f64)) -> f64 {
    value + (chance() - 0.5) * variation
}

/// Where new particles come from.
pub(super) struct Nursery {
    place: ScnMatrix4,
    mesh: Option<Arc<DecodedMesh>>,
    /// The mesh's triangles, with the surface up to and with each.
    triangles: Vec<([usize; 3], f32)>,
}

impl Nursery {
    pub(super) fn new(settings: &Settings, place: ScnMatrix4) -> Self {
        let place = if settings.local { MATRIX4_IDENTITY } else { place };
        let mesh = (settings.shape != 0).then(|| decoded_mesh(settings.shape));
        let mut triangles = Vec::new();
        if let Some(mesh) = mesh.as_ref().filter(|_| settings.location != AT_CORNER) {
            let mut whole = 0.0;
            for corners in mesh.element_triangles.iter().flatten() {
                let [first, second, third] = corners.map(|corner| mesh.positions[corner]);
                whole += vector3_length(vector3_cross(vector3_sub(second, first), vector3_sub(third, first)));
                triangles.push((*corners, whole));
            }
        }
        Nursery { place, mesh, triangles }
    }

    /// A place on or in the shape, and which way is out there.
    fn spot(&self, settings: &Settings) -> (ScnVector3, ScnVector3) {
        let Some(mesh) = self.mesh.as_ref().filter(|mesh| !mesh.positions.is_empty()) else {
            return (VECTOR3_ZERO, settings.direction);
        };
        let out_of = |corner: usize| mesh.normals.get(corner).copied().unwrap_or(settings.direction);
        if settings.location == AT_CORNER {
            let corner = ((chance() * mesh.positions.len() as f64) as usize).min(mesh.positions.len() - 1);
            return (mesh.positions[corner], out_of(corner));
        }
        let Some((_, whole)) = self.triangles.last() else {
            return (VECTOR3_ZERO, settings.direction);
        };
        let wanted = chance() as f32 * whole;
        let place = self.triangles.partition_point(|(_, upto)| *upto < wanted);
        let corners = self.triangles[place.min(self.triangles.len() - 1)].0;
        let (mut one, mut other) = (chance() as f32, chance() as f32);
        if one + other > 1.0 {
            (one, other) = (1.0 - one, 1.0 - other);
        }
        let mix = |parts: [ScnVector3; 3]| {
            let sides = vector3_add(vector3_scale(parts[1], one), vector3_scale(parts[2], other));
            vector3_add(vector3_scale(parts[0], 1.0 - one - other), sides)
        };
        let mut at = mix(corners.map(|corner| mesh.positions[corner]));
        if settings.location == IN_VOLUME {
            // Somewhere between the middle and the surface, no thicker in the middle.
            let bounds = geometry_bounds(settings.shape).unwrap_or_default();
            let middle = vector3_scale(vector3_add(bounds.minimum, bounds.maximum), 0.5);
            at = vector3_add(middle, vector3_scale(vector3_sub(at, middle), chance().cbrt() as f32));
        }
        (at, mix(corners.map(out_of)))
    }

    pub(super) fn bear(&self, settings: &Settings) -> Particle {
        let (at, out) = self.spot(settings);
        let shaped = self.mesh.is_some();
        let way = match settings.way {
            ALONG_SURFACE if shaped => out,
            ANY_WAY if shaped => vector3_sub(any_vector(), ScnVector3 { x: 0.5, y: 0.5, z: 0.5 }),
            _ => settings.direction,
        };
        let way = spread(vector3_normalize(way), settings.spread);
        let way = vector3_normalize(matrix4_transform_direction(self.place, way));
        Particle {
            at: matrix4_transform_point(self.place, at),
            velocity: vector3_scale(way, varied(settings.velocity) as f32),
            age: 0.0,
            life: varied(settings.life).max(1e-3),
            angle: varied(settings.angle).to_radians(),
            spin: varied(settings.spin).to_radians(),
            size: varied(settings.size).max(0.0),
            color: colored(settings),
            opacity: 1.0,
            bounce: varied(settings.bounce).max(0.0),
            friction: varied(settings.friction).clamp(0.0, 1.0),
            mass: varied(settings.mass),
            charge: varied(settings.charge),
            touch: None,
            frame: varied(settings.first_frame).max(0.0),
            frame_rate: varied(settings.frame_rate),
        }
    }
}

fn any_vector() -> ScnVector3 {
    ScnVector3 {
        x: chance() as f32,
        y: chance() as f32,
        z: chance() as f32,
    }
}

/// Two directions that stand upright on this one and each other.
fn sides_of(way: ScnVector3) -> (ScnVector3, ScnVector3) {
    let other = if way.x.abs() < 0.9 {
        ScnVector3 { x: 1.0, y: 0.0, z: 0.0 }
    } else {
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
    };
    let side = vector3_normalize(vector3_cross(way, other));
    (side, vector3_cross(way, side))
}

/// A direction at most `angle` away from this one.
fn spread(way: ScnVector3, angle: f64) -> ScnVector3 {
    if angle <= 0.0 {
        return way;
    }
    let (across, up) = sides_of(way);
    let (away, around) = (angle * chance().sqrt(), chance() * std::f64::consts::TAU);
    let aside = vector3_add(
        vector3_scale(across, around.cos() as f32),
        vector3_scale(up, around.sin() as f32),
    );
    vector3_add(
        vector3_scale(way, away.cos() as f32),
        vector3_scale(aside, away.sin() as f32),
    )
}

/// The system's color with this particle's own shade.
fn colored(settings: &Settings) -> [f32; 4] {
    let by = settings.color_variation;
    let [red, green, blue, alpha] = settings.color;
    if by.x == 0.0 && by.y == 0.0 && by.z == 0.0 && by.w == 0.0 {
        return settings.color;
    }
    let shift = |amount: f32| (chance() as f32 - 0.5) * amount;
    let most = red.max(green).max(blue);
    let range = most - red.min(green).min(blue);
    let hue = match range {
        range if range <= 0.0 => 0.0,
        range if most == red => ((green - blue) / range).rem_euclid(6.0),
        range if most == green => (blue - red) / range + 2.0,
        range => (red - green) / range + 4.0,
    };
    let hue = (hue + shift(by.x) * 6.0).rem_euclid(6.0);
    let full = if most > 0.0 { range / most } else { 0.0 };
    let full = (full + shift(by.y)).clamp(0.0, 1.0);
    let bright = (most + shift(by.z)).clamp(0.0, 1.0);
    let part = |from: f32| {
        let place = (from + hue).rem_euclid(6.0);
        bright - bright * full * place.min(4.0 - place).clamp(0.0, 1.0)
    };
    [part(5.0), part(3.0), part(1.0), (alpha + shift(by.w)).clamp(0.0, 1.0)]
}
