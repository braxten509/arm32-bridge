//! The pictures of a 3D scene's particles: little squares that face the camera.
//!
//! Used by `super::particles` and `super::renderer`. Uses `super::{geometry_buffers, material, math, node,
//! particle_settings, particles}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `View` and `Cloud`, `cloud_of`, a system's material, and `Squares`.

use std::sync::Arc;

use super::geometry_buffers::DecodedMesh;
use super::light_space::color_in_light;
use super::material::{
    lazy_material_property, resolve_color_contents, ResolvedMaterial, BLEND_ADD, BLEND_ALPHA, BLEND_MULTIPLY,
    BLEND_REPLACE, BLEND_SCREEN, BLEND_SUBTRACT, LIGHTING_MODEL_CONSTANT,
};
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_cross, vector3_dot, vector3_length,
    vector3_normalize, vector3_scale, vector3_sub, ScnVector3, MATRIX4_IDENTITY, VECTOR3_ZERO,
};
use super::node::node_state_snapshot;
use super::particle_settings::{self, courses_of, held, real, whole};
use super::particles::{Particle, Place, Running};
use crate::apple_objects::runtime::{self, Id};

/// `SCNParticleOrientationMode`: standing upright.
const UPRIGHT: isize = 3;
/// `SCNParticleImageSequenceAnimationMode`.
const STAY_AT_END: isize = 1;
const TURN_BACK: isize = 2;

/// The camera's own directions in the world.
#[derive(Clone, Copy)]
pub(super) struct View {
    pub(super) eye: ScnVector3,
    pub(super) right: ScnVector3,
    pub(super) up: ScnVector3,
}

/// One system's particles, ready to draw.
pub(super) struct Cloud {
    pub(super) mesh: Arc<DecodedMesh>,
    pub(super) material: ResolvedMaterial,
    pub(super) middle: ScnVector3,
    pub(super) opacity: f32,
}

/// How much of a node is seen, with all above it; 0 when one of them is hidden.
fn opacity_of(node: Id) -> f64 {
    let (mut opacity, mut current) = (1.0, node);
    while current != 0 {
        let state = node_state_snapshot(current);
        opacity *= if state.hidden { 0.0 } else { state.opacity };
        current = state.parent;
    }
    opacity
}

pub(super) fn cloud_of(entry: &Running, view: View) -> Option<Cloud> {
    let opacity = match entry.place {
        Place::Node(node) => opacity_of(node),
        Place::Fixed(..) => 1.0,
    };
    if opacity <= 0.001 {
        return None;
    }
    let system = entry.system;
    let local = held(system, "local") != 0;
    let place = if local { entry.place.matrix() } else { MATRIX4_IDENTITY };
    let blend = whole(system, "blendMode", 0);
    let mut order: Vec<(&Particle, ScnVector3)> = entry
        .particles
        .iter()
        .map(|particle| (particle, matrix4_transform_point(place, particle.at)))
        .collect();
    if blend != 0 {
        let far = |at: &ScnVector3| {
            let away = vector3_sub(*at, view.eye);
            vector3_dot(away, away)
        };
        order.sort_by(|one, other| far(&other.1).total_cmp(&far(&one.1)));
    }
    let squares = Squares::new(system, view);
    let mut mesh = DecodedMesh {
        element_triangles: vec![Vec::with_capacity(order.len() * 2)],
        ..DecodedMesh::default()
    };
    let mut middle = VECTOR3_ZERO;
    for (particle, at) in &order {
        let velocity = matrix4_transform_direction(place, particle.velocity);
        squares.add(&mut mesh, particle, *at, velocity);
        middle = vector3_add(middle, *at);
    }
    Some(Cloud {
        mesh: Arc::new(mesh),
        material: material_of(system, blend),
        middle: vector3_scale(middle, 1.0 / order.len() as f32),
        opacity: opacity as f32,
    })
}

fn material_of(system: Id, blend: isize) -> ResolvedMaterial {
    let picture = lazy_material_property(system, "particlePicture");
    let image = held(system, "particleImage");
    if runtime::send(picture, "contents", &[]) != image {
        runtime::send(picture, "setContents:", &[image]);
    }
    let texture = if image == 0 {
        None
    } else {
        resolve_color_contents(picture, [1.0; 4]).1
    };
    ResolvedMaterial {
        diffuse_texture: texture,
        lighting_model: LIGHTING_MODEL_CONSTANT.to_string(),
        double_sided: true,
        writes_depth: held(system, "writesToDepthBuffer") != 0,
        blend_mode: match blend {
            0 => BLEND_ADD,
            1 => BLEND_SUBTRACT,
            2 => BLEND_MULTIPLY,
            3 => BLEND_SCREEN,
            5 => BLEND_REPLACE,
            _ => BLEND_ALPHA,
        },
        ..ResolvedMaterial::default()
    }
}

/// Makes a square for each particle of a system.
struct Squares {
    view: View,
    courses: particle_settings::Courses,
    stretch: f64,
    intensity: f64,
    /// Columns and rows of the picture, and what comes after its last part.
    parts: (usize, usize),
    ending: isize,
}

impl Squares {
    fn new(system: Id, view: View) -> Self {
        let up = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
        let view = match whole(system, "orientationMode", 0) {
            UPRIGHT => View { up, ..view },
            _ => view,
        };
        let count = |key| whole(system, key, 1).clamp(1, 256) as usize;
        Squares {
            view,
            courses: courses_of(system),
            stretch: real(system, "stretchFactor", 0.0),
            intensity: real(system, "particleIntensity", 1.0),
            parts: (count("imageSequenceColumnCount"), count("imageSequenceRowCount")),
            ending: whole(system, "imageSequenceAnimationMode", 0),
        }
    }

    /// The part of the picture a particle shows: its left, top, width and height.
    fn part(&self, frame: f64) -> [f32; 4] {
        let (columns, rows) = self.parts;
        let count = columns * rows;
        let frame = frame.max(0.0) as usize;
        let shown = match self.ending {
            STAY_AT_END => frame.min(count - 1),
            TURN_BACK => {
                let there_and_back = frame % (2 * count);
                there_and_back.min(2 * count - 1 - there_and_back)
            }
            _ => frame % count,
        };
        let (width, height) = (1.0 / columns as f32, 1.0 / rows as f32);
        [
            (shown % columns) as f32 * width,
            (shown / columns) as f32 * height,
            width,
            height,
        ]
    }

    fn add(&self, mesh: &mut DecodedMesh, particle: &Particle, at: ScnVector3, velocity: ScnVector3) {
        let along = particle.age / particle.life;
        let one = |course: &particle_settings::Course| course.at(along).map_or(1.0, |value| value[0]);
        let half = (particle.size * one(&self.courses.size) * 0.5) as f32;
        let mut color = particle.color;
        if let Some(tint) = self.courses.color.at(along) {
            for (part, tint) in color.iter_mut().zip(tint) {
                *part *= tint as f32;
            }
        }
        color = color_in_light(color);
        for part in &mut color[..3] {
            *part *= self.intensity as f32;
        }
        color[3] *= one(&self.courses.opacity) as f32 * particle.opacity;
        let (sine, cosine) = (particle.angle.sin() as f32, particle.angle.cos() as f32);
        let (right, up) = (self.view.right, self.view.up);
        let turned = |x: f32, y: f32| vector3_add(vector3_scale(right, x), vector3_scale(up, y));
        let (mut across, mut high) = (turned(cosine, sine), turned(-sine, cosine));
        let mut half_high = half;
        if self.stretch > 0.0 && vector3_length(velocity) > 0.0 {
            // Along the way it goes, as far as that is seen from here.
            let facing = vector3_normalize(vector3_sub(self.view.eye, at));
            high = vector3_normalize(velocity);
            across = vector3_normalize(vector3_cross(high, facing));
            half_high += (f64::from(vector3_length(velocity)) * self.stretch * 0.5) as f32;
        }
        let (across, high) = (vector3_scale(across, half), vector3_scale(high, half_high));
        let [left, top, width, height] = self.part(particle.frame);
        let first = mesh.positions.len();
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let corner = vector3_add(vector3_scale(across, x), vector3_scale(high, y));
            mesh.positions.push(vector3_add(at, corner));
            mesh.texcoords
                .push([left + (x + 1.0) * 0.5 * width, top + (1.0 - y) * 0.5 * height]);
            mesh.colors.push(color);
        }
        mesh.element_triangles[0].extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
    }
}
