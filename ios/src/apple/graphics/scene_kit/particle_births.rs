//! How the particles of a 3D scene begin: where, which way, how fast, and in what color.
//!
//! Used by `super::particles`. Uses `super::{geometry, geometry_buffers, math, particle_blocks, particle_settings, particles}`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: chance, `Emitter` and `emit_from_all`, `Nursery`, directions, and colors.

use std::sync::{Arc, Mutex};

use super::geometry::{decoded_mesh, geometry_bounds};
use super::geometry_buffers::DecodedMesh;
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_cross, vector3_length, vector3_lerp,
    vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY, VECTOR3_ZERO,
};
use super::particle_blocks::{self, Moment};
use super::particle_settings::Settings;
use super::particles::{Particle, Place};
use crate::apple_objects::runtime::Id;

/// `SCNParticleBirthLocation` and `SCNParticleBirthDirection`.
const IN_VOLUME: isize = 1;
const AT_CORNER: isize = 2;
const ALONG_SURFACE: isize = 1;
const ANY_WAY: isize = 2;
/// Shortest starting life a particle can have.
const LEAST_LIFE: f32 = 1e-3;
/// Most living particles of one system.
pub(super) const MOST_PARTICLES: usize = 5000;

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
    if variation == 0.0 {
        return value;
    }
    value + (chance() - 0.5) * variation
}

/// One active emission point inside a running particle system.
pub(super) struct Emitter {
    pub(super) place: Place,
    last_matrix: Option<ScnMatrix4>,
    elapsed: f32,
    idling: bool,
    /// Sampled `(emission, idle)` durations for the current cycle.
    round: (f32, f32),
    started: bool,
    /// Fractional particles due that do not yet make a whole one.
    due: f32,
    pub(super) over: bool,
}

impl Emitter {
    pub(super) fn new(place: Place) -> Self {
        Emitter {
            place,
            last_matrix: None,
            elapsed: 0.0,
            idling: false,
            round: (0.0, 0.0),
            started: false,
            due: 0.0,
            over: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.last_matrix = None;
        self.elapsed = 0.0;
        self.idling = false;
        self.round = (0.0, 0.0);
        self.started = false;
        self.due = 0.0;
        self.over = false;
    }

    pub(super) fn sync_matrix(&mut self) {
        self.last_matrix = Some(self.place.matrix());
    }

    fn begin_round(&mut self, settings: &Settings) {
        self.started = true;
        self.elapsed = 0.0;
        self.idling = false;
        let sampled_emission = varied(settings.emission);
        let sampled_idle = varied(settings.idle);
        let emits = if sampled_emission.is_finite() {
            sampled_emission.max(0.0) as f32
        } else {
            0.0
        };
        let idle = if sampled_idle.is_finite() {
            sampled_idle.max(0.0) as f32
        } else {
            0.0
        };
        self.round = (emits, idle);
    }
}

/// Emits particles from every active emitter in `emitters`, running birth blocks and swap-removing finished spawned
/// emitters.
pub(super) fn emit_from_all(
    emitters: &mut Vec<Emitter>,
    settings: &Settings,
    step_seconds: f32,
    spawned: bool,
    system: Id,
    hears: bool,
    particles: &mut Vec<Particle>,
) {
    let mut index = 0;
    while index < emitters.len() {
        let (born_start, born_end) = give_birth(&mut emitters[index], settings, step_seconds, spawned, particles);
        if born_start < born_end && hears {
            let born_indices: Vec<u32> = (born_start as u32..born_end as u32).collect();
            particle_blocks::run_event(system, Moment::Birth, particles, &born_indices);
        }
        if spawned && emitters[index].over {
            emitters.swap_remove(index);
            continue;
        }
        index += 1;
    }
}

fn safe_rate(settings: &Settings) -> f32 {
    let sampled = varied(settings.rate);
    if sampled.is_finite() {
        sampled.max(0.0) as f32
    } else {
        0.0
    }
}

/// Emits particles for one substep from `emitter`, returning the born range in `particles`.
fn give_birth(
    emitter: &mut Emitter,
    settings: &Settings,
    step_seconds: f32,
    spawned: bool,
    particles: &mut Vec<Particle>,
) -> (usize, usize) {
    let start = particles.len();
    if emitter.over || !step_seconds.is_finite() || step_seconds <= 0.0 {
        return (start, start);
    }
    if !emitter.started {
        emitter.begin_round(settings);
    }
    let (emits, idle) = emitter.round;
    let mut count = 0usize;
    if !emitter.idling {
        let rate = safe_rate(settings);
        if emits <= 0.0 {
            if emitter.elapsed == 0.0 {
                let room = MOST_PARTICLES.saturating_sub(particles.len());
                count = (rate.floor() as usize).min(room);
            }
        } else {
            let added = rate * (step_seconds / emits);
            if added.is_finite() {
                emitter.due += added;
            }
            if !emitter.due.is_finite() {
                emitter.due = 0.0;
            }
            let whole = emitter.due.max(0.0).floor();
            let room = MOST_PARTICLES.saturating_sub(particles.len());
            count = (whole as usize).min(room);
            emitter.due -= whole;
        }
        emitter.elapsed += step_seconds;
        if emitter.elapsed > emits {
            if settings.loops && !spawned {
                if idle > 0.0 {
                    emitter.idling = true;
                    emitter.elapsed -= emits;
                } else {
                    emitter.begin_round(settings);
                }
            } else {
                emitter.over = true;
            }
        }
    } else {
        emitter.elapsed += step_seconds;
        if emitter.elapsed > idle {
            emitter.begin_round(settings);
        }
    }
    if count > 0 {
        let current = emitter.place.matrix();
        let previous = emitter.last_matrix.unwrap_or(current);
        let nursery = Nursery::new(settings, previous, current);
        nursery.bear_batch(settings, count, step_seconds, particles);
    }
    (start, particles.len())
}

/// Where new particles come from.
pub(super) struct Nursery {
    place: ScnMatrix4,
    previous_origin: ScnVector3,
    current_origin: ScnVector3,
    moves: bool,
    mesh: Option<Arc<DecodedMesh>>,
    /// The mesh's triangles, with the surface up to and with each.
    triangles: Vec<([usize; 3], f32)>,
}

impl Nursery {
    pub(super) fn new(settings: &Settings, previous: ScnMatrix4, current: ScnMatrix4) -> Self {
        let place = if settings.local { MATRIX4_IDENTITY } else { current };
        let origin_of = |matrix: ScnMatrix4| ScnVector3 {
            x: matrix.values[12],
            y: matrix.values[13],
            z: matrix.values[14],
        };
        let previous_origin = if settings.local {
            VECTOR3_ZERO
        } else {
            origin_of(previous)
        };
        let current_origin = if settings.local {
            VECTOR3_ZERO
        } else {
            origin_of(current)
        };
        let moves = !settings.local
            && (previous_origin.x != current_origin.x
                || previous_origin.y != current_origin.y
                || previous_origin.z != current_origin.z);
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
        Nursery {
            place,
            previous_origin,
            current_origin,
            moves,
            mesh,
            triangles,
        }
    }

    /// Creates `count` particles spread evenly across `step_seconds`, moving each forward for its birth share.
    pub(super) fn bear_batch(&self, settings: &Settings, count: usize, step_seconds: f32, target: &mut Vec<Particle>) {
        let fraction = if count > 1 {
            step_seconds / (count - 1) as f32
        } else {
            0.0
        };
        let mut travel = step_seconds;
        let mut remaining_life = if settings.life.0.is_finite() {
            settings.life.0 as f32
        } else {
            0.0
        };
        for index in 0..count {
            let matrix = if self.moves {
                let blend = (index + 1) as f32 / count as f32;
                let origin = vector3_lerp(self.previous_origin, self.current_origin, blend);
                let mut values = self.place.values;
                values[12] = origin.x;
                values[13] = origin.y;
                values[14] = origin.z;
                ScnMatrix4 { values }
            } else {
                self.place
            };
            let mut particle = self.bear_one(settings, matrix, remaining_life);
            particle.at = vector3_add(particle.at, vector3_scale(particle.velocity, travel));
            particle.angle += particle.spin * travel;
            particle.frame += particle.frame_rate * travel;
            target.push(particle);
            travel -= fraction;
            remaining_life -= fraction;
        }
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

    fn bear_one(&self, settings: &Settings, place: ScnMatrix4, remaining_life: f32) -> Particle {
        let (at, out) = self.spot(settings);
        let shaped = self.mesh.is_some();
        let way = match settings.way {
            ALONG_SURFACE if shaped => out,
            ANY_WAY if shaped => vector3_sub(any_vector(), ScnVector3 { x: 0.5, y: 0.5, z: 0.5 }),
            _ => settings.direction,
        };
        let way = spread(vector3_normalize(way), settings.spread);
        let way = vector3_normalize(matrix4_transform_direction(place, way));
        let base_life = if settings.life.0.is_finite() {
            settings.life.0 as f32
        } else {
            0.0
        };
        let life_shift = if settings.life.1 == 0.0 || !settings.life.1.is_finite() {
            0.0
        } else {
            let sampled = varied(settings.life);
            if sampled.is_finite() {
                (sampled - settings.life.0) as f32
            } else {
                0.0
            }
        };
        let initial_life = (base_life + life_shift).max(LEAST_LIFE);
        let life = if remaining_life.is_finite() {
            remaining_life + life_shift
        } else {
            0.0
        };
        Particle {
            at: matrix4_transform_point(place, at),
            velocity: vector3_scale(way, varied(settings.velocity) as f32),
            life,
            initial_life,
            angle: varied(settings.angle).to_radians() as f32,
            spin: varied(settings.spin).to_radians() as f32,
            size: varied(settings.size).max(0.0) as f32,
            color: colored(settings),
            opacity: 1.0,
            bounce: varied(settings.bounce).max(0.0) as f32,
            friction: varied(settings.friction).clamp(0.0, 1.0) as f32,
            mass: varied(settings.mass) as f32,
            charge: varied(settings.charge) as f32,
            touch: None,
            frame: varied(settings.first_frame).max(0.0) as f32,
            frame_rate: varied(settings.frame_rate) as f32,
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
