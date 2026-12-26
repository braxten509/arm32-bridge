//! `SKEmitterNode` particle properties, spawning, and per-frame kinematic simulation.
//!
//! Used by `sprite_kit::register`, `view` (stepping emitters each frame), and `render_nodes`
//! (drawing live particles).
//!
//! Uses `super::{bridge, emitter_colors, keyframes, node, node_query, state, texture}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: particle cap constant, `step_tree_emitters`, `register`, simulation
//! stepper, and `SKEmitterNode` Objective-C accessors.

use std::collections::HashMap;
use std::sync::Arc;

use super::bridge::{color_object_or_make, read_color};
use super::keyframes::Track;
use super::node::ensure_node;
use super::node_query::world_transform;
use super::state::{EmitterState, Particle, DEFAULT_WHITE, EMITTERS, NODES};
use super::texture::texture_size;
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::{self, Point, Size, Transform, IDENTITY};
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{Id, Sel};

const MAX_EMITTED_PARTICLES: usize = 512;

/// Steps all unpaused `SKEmitterNode`s in `root`'s subtree by `delta_time` seconds.
pub(super) fn step_tree_emitters(root: Id, delta_time: f64) {
    if root == 0 || delta_time <= 0.0 {
        return;
    }
    let emitters: Vec<(Id, f64)> = {
        let nodes = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let emitter_guard = EMITTERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stack = vec![(root, 1.0)];
        let mut found = Vec::new();
        while let Some((current, inherited_speed)) = stack.pop() {
            let Some(state) = nodes.as_ref().and_then(|map| map.get(&current)) else {
                continue;
            };
            if state.paused {
                continue;
            }
            let speed = inherited_speed * state.speed.max(0.0);
            if emitter_guard.as_ref().is_some_and(|map| map.contains_key(&current)) {
                found.push((current, speed));
            }
            for &child in &state.children {
                stack.push((child, speed));
            }
        }
        found
    };
    for (emitter, speed) in emitters {
        advance_emitter(emitter, delta_time * speed);
    }
}

/// Registers `SKEmitterNode` and its particle properties and simulation controls.
pub(super) fn register() {
    let emitter_class = define_class("SKEmitterNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        emitter_class,
        &[
            ("init", emitter_init as usize),
            ("particleTexture", emitter_texture as usize),
            ("setParticleTexture:", emitter_set_texture as usize),
            ("particleBirthRate", emitter_birth_rate as usize),
            ("setParticleBirthRate:", emitter_set_birth_rate as usize),
            ("numParticlesToEmit", emitter_limit as usize),
            ("setNumParticlesToEmit:", emitter_set_limit as usize),
            ("particleLifetime", emitter_lifetime as usize),
            ("setParticleLifetime:", emitter_set_lifetime as usize),
            ("particleLifetimeRange", emitter_lifetime_range as usize),
            ("setParticleLifetimeRange:", emitter_set_lifetime_range as usize),
            ("particlePosition", emitter_position as usize),
            ("setParticlePosition:", emitter_set_position as usize),
            ("particlePositionRange", emitter_position_range as usize),
            ("setParticlePositionRange:", emitter_set_position_range as usize),
            ("particleSpeed", emitter_speed as usize),
            ("setParticleSpeed:", emitter_set_speed as usize),
            ("particleSpeedRange", emitter_speed_range as usize),
            ("setParticleSpeedRange:", emitter_set_speed_range as usize),
            ("emissionAngle", emitter_emission_angle as usize),
            ("setEmissionAngle:", emitter_set_emission_angle as usize),
            ("emissionAngleRange", emitter_emission_angle_range as usize),
            ("setEmissionAngleRange:", emitter_set_emission_angle_range as usize),
            ("xAcceleration", emitter_x_acceleration as usize),
            ("setXAcceleration:", emitter_set_x_acceleration as usize),
            ("yAcceleration", emitter_y_acceleration as usize),
            ("setYAcceleration:", emitter_set_y_acceleration as usize),
            ("particleSize", emitter_size as usize),
            ("setParticleSize:", emitter_set_size as usize),
            ("particleScale", emitter_scale as usize),
            ("setParticleScale:", emitter_set_scale as usize),
            ("particleScaleRange", emitter_scale_range as usize),
            ("setParticleScaleRange:", emitter_set_scale_range as usize),
            ("particleScaleSpeed", emitter_scale_speed as usize),
            ("setParticleScaleSpeed:", emitter_set_scale_speed as usize),
            ("particleAlpha", emitter_alpha as usize),
            ("setParticleAlpha:", emitter_set_alpha as usize),
            ("particleAlphaRange", emitter_alpha_range as usize),
            ("setParticleAlphaRange:", emitter_set_alpha_range as usize),
            ("particleAlphaSpeed", emitter_alpha_speed as usize),
            ("setParticleAlphaSpeed:", emitter_set_alpha_speed as usize),
            ("particleRotation", emitter_rotation as usize),
            ("setParticleRotation:", emitter_set_rotation as usize),
            ("particleRotationRange", emitter_rotation_range as usize),
            ("setParticleRotationRange:", emitter_set_rotation_range as usize),
            ("particleRotationSpeed", emitter_rotation_speed as usize),
            ("setParticleRotationSpeed:", emitter_set_rotation_speed as usize),
            ("particleColor", emitter_color as usize),
            ("setParticleColor:", emitter_set_color as usize),
            ("particleColorBlendFactor", emitter_color_blend as usize),
            ("setParticleColorBlendFactor:", emitter_set_color_blend as usize),
            ("particleBlendMode", emitter_blend_mode as usize),
            ("setParticleBlendMode:", emitter_set_blend_mode as usize),
            ("targetNode", emitter_target_node as usize),
            ("setTargetNode:", emitter_set_target_node as usize),
            ("advanceSimulationTime:", emitter_advance_simulation as usize),
            ("resetSimulation", emitter_reset_simulation as usize),
        ],
    );
    super::emitter_colors::register(emitter_class);
}

fn next_emitter_unit(seed: &mut u64) -> f64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    ((*seed >> 11) as f64) / ((1u64 << 53) as f64)
}

fn jitter(base: f64, range: f64, seed: &mut u64) -> f64 {
    if range == 0.0 {
        base
    } else {
        base + (next_emitter_unit(seed) - 0.5) * range
    }
}

fn advance_emitter(emitter: Id, delta_time: f64) {
    if delta_time <= 0.0 {
        return;
    }
    let to_target = way_to_target(emitter);
    let mut guard = EMITTERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&emitter)) else {
        return;
    };
    for particle in &mut state.particles {
        particle.age += delta_time;
        particle.velocity_x += state.x_acceleration * delta_time;
        particle.velocity_y += state.y_acceleration * delta_time;
        particle.x += particle.velocity_x * delta_time;
        particle.y += particle.velocity_y * delta_time;
        particle.scale = (particle.scale + state.particle_scale_speed * delta_time).max(0.0);
        particle.alpha = (particle.alpha + state.particle_alpha_speed * delta_time).clamp(0.0, 1.0);
        particle.rotation += particle.rotation_speed * delta_time;
        for (channel, speed) in particle.color.iter_mut().zip(state.color_speed) {
            *channel = (*channel + speed * delta_time).clamp(0.0, 1.0);
        }
        particle.color_blend = (particle.color_blend + state.color_blend_speed * delta_time).clamp(0.0, 1.0);
        follow_tracks(particle, &state.tracks);
    }
    state.particles.retain(|particle| particle.age < particle.lifetime);

    if state.particle_birth_rate > 0.0 {
        state.emit_accumulator += state.particle_birth_rate * delta_time;
        let to_spawn = state.emit_accumulator.floor() as usize;
        state.emit_accumulator -= to_spawn as f64;
        for _ in 0..to_spawn {
            if state.particle_emission_limit > 0 && state.emitted_count >= state.particle_emission_limit {
                break;
            }
            if state.particles.len() >= MAX_EMITTED_PARTICLES {
                break;
            }
            let lifetime = jitter(
                state.particle_lifetime,
                state.particle_lifetime_range,
                &mut state.random_seed,
            )
            .max(0.01);
            let angle = jitter(state.emission_angle, state.emission_angle_range, &mut state.random_seed);
            let speed = jitter(state.particle_speed, state.particle_speed_range, &mut state.random_seed);
            let x = jitter(
                state.particle_position.x,
                state.particle_position_range.x,
                &mut state.random_seed,
            );
            let y = jitter(
                state.particle_position.y,
                state.particle_position_range.y,
                &mut state.random_seed,
            );
            let scale = jitter(state.particle_scale, state.particle_scale_range, &mut state.random_seed).max(0.01);
            let alpha =
                jitter(state.particle_alpha, state.particle_alpha_range, &mut state.random_seed).clamp(0.0, 1.0);
            let rotation = jitter(
                state.particle_rotation,
                state.particle_rotation_range,
                &mut state.random_seed,
            );
            let mut color = state.particle_color;
            for (channel, range) in color.iter_mut().zip(state.color_range) {
                *channel = jitter(*channel, range, &mut state.random_seed).clamp(0.0, 1.0);
            }
            let color_blend = jitter(
                state.particle_color_blend_factor,
                state.color_blend_range,
                &mut state.random_seed,
            );
            // Particles of a target node move in its points from their birth on.
            let (x, y) = geometry::apply(to_target, x, y);
            let (across, up) = (angle.cos() * speed, angle.sin() * speed);
            let mut particle = Particle {
                x,
                y,
                velocity_x: across * to_target.a + up * to_target.c,
                velocity_y: across * to_target.b + up * to_target.d,
                age: 0.0,
                lifetime,
                scale,
                rotation,
                rotation_speed: state.particle_rotation_speed,
                alpha,
                color,
                color_blend: color_blend.clamp(0.0, 1.0),
            };
            follow_tracks(&mut particle, &state.tracks);
            state.particles.push(particle);
            state.emitted_count += 1;
        }
    }
}

/// Gives a particle the look its emitter's sequences have for its age.
fn follow_tracks(particle: &mut Particle, tracks: &[Option<Arc<Track>>; 4]) {
    let part = (particle.age / particle.lifetime).clamp(0.0, 1.0);
    let [color, blend, alpha, scale] = tracks;
    if let Some(color) = color {
        particle.color = color.at(part);
    }
    if let Some(blend) = blend {
        particle.color_blend = blend.at(part)[0].clamp(0.0, 1.0);
    }
    if let Some(alpha) = alpha {
        particle.alpha = alpha.at(part)[0].clamp(0.0, 1.0);
    }
    if let Some(scale) = scale {
        particle.scale = scale.at(part)[0].max(0.0);
    }
}

/// From an emitter's points to those of its target node.
pub(super) fn way_to_target(emitter: Id) -> Transform {
    let target = read_emitter(emitter, |state| state.target_node, 0);
    if target == 0 || target == emitter {
        return IDENTITY;
    }
    let from_target = geometry::invert(world_transform(target)).unwrap_or(IDENTITY);
    geometry::concat(world_transform(emitter), from_target)
}

pub(super) fn with_emitter_mut(node: Id, update: impl FnOnce(&mut EmitterState)) {
    let mut guard = EMITTERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(node).or_default();
    update(state);
}

pub(super) fn read_emitter<ResultType>(
    node: Id,
    read: impl FnOnce(&EmitterState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = EMITTERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(read)
        .unwrap_or(fallback)
}

extern "C" fn emitter_init(this: Id, _selector: Sel) -> Id {
    ensure_node(this);
    with_emitter_mut(this, |_| {});
    this
}

extern "C" fn emitter_texture(this: Id, _selector: Sel) -> Id {
    read_emitter(this, |state| state.particle_texture, 0)
}

extern "C" fn emitter_set_texture(this: Id, _selector: Sel, texture: Id) {
    let size = texture_size(texture);
    with_emitter_mut(this, |state| {
        state.particle_texture = texture;
        if size.width > 0.0 && size.height > 0.0 {
            state.particle_size = size;
        }
    });
}

extern "C" fn emitter_birth_rate(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_birth_rate, 0.0)
}

extern "C" fn emitter_set_birth_rate(this: Id, _selector: Sel, rate: f64) {
    with_emitter_mut(this, |state| state.particle_birth_rate = rate.max(0.0));
}

extern "C" fn emitter_limit(this: Id, _selector: Sel) -> usize {
    read_emitter(this, |state| state.particle_emission_limit, 0)
}

extern "C" fn emitter_set_limit(this: Id, _selector: Sel, limit: usize) {
    with_emitter_mut(this, |state| state.particle_emission_limit = limit);
}

extern "C" fn emitter_lifetime(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_lifetime, 1.0)
}

extern "C" fn emitter_set_lifetime(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_lifetime = value.max(0.0));
}

extern "C" fn emitter_lifetime_range(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_lifetime_range, 0.0)
}

extern "C" fn emitter_set_lifetime_range(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_lifetime_range = value.abs());
}

extern "C" fn emitter_position(this: Id, _selector: Sel) -> Point {
    read_emitter(this, |state| state.particle_position, Point::default())
}

extern "C" fn emitter_set_position(this: Id, _selector: Sel, point: Point) {
    with_emitter_mut(this, |state| state.particle_position = point);
}

extern "C" fn emitter_position_range(this: Id, _selector: Sel) -> Vector {
    read_emitter(this, |state| state.particle_position_range, Vector::default())
}

extern "C" fn emitter_set_position_range(this: Id, _selector: Sel, range: Vector) {
    with_emitter_mut(this, |state| state.particle_position_range = range);
}

extern "C" fn emitter_speed(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_speed, 0.0)
}

extern "C" fn emitter_set_speed(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_speed = value);
}

extern "C" fn emitter_speed_range(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_speed_range, 0.0)
}

extern "C" fn emitter_set_speed_range(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_speed_range = value.abs());
}

extern "C" fn emitter_emission_angle(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.emission_angle, 0.0)
}

extern "C" fn emitter_set_emission_angle(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.emission_angle = value);
}

extern "C" fn emitter_emission_angle_range(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.emission_angle_range, 0.0)
}

extern "C" fn emitter_set_emission_angle_range(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.emission_angle_range = value.abs());
}

extern "C" fn emitter_x_acceleration(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.x_acceleration, 0.0)
}

extern "C" fn emitter_set_x_acceleration(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.x_acceleration = value);
}

extern "C" fn emitter_y_acceleration(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.y_acceleration, 0.0)
}

extern "C" fn emitter_set_y_acceleration(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.y_acceleration = value);
}

extern "C" fn emitter_size(this: Id, _selector: Sel) -> Size {
    read_emitter(this, |state| state.particle_size, Size::default())
}

extern "C" fn emitter_set_size(this: Id, _selector: Sel, size: Size) {
    with_emitter_mut(this, |state| state.particle_size = size);
}

extern "C" fn emitter_scale(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_scale, 1.0)
}

extern "C" fn emitter_set_scale(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_scale = value);
}

extern "C" fn emitter_scale_range(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_scale_range, 0.0)
}

extern "C" fn emitter_set_scale_range(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_scale_range = value.abs());
}

extern "C" fn emitter_scale_speed(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_scale_speed, 0.0)
}

extern "C" fn emitter_set_scale_speed(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_scale_speed = value);
}

extern "C" fn emitter_alpha(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_alpha, 1.0)
}

extern "C" fn emitter_set_alpha(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_alpha = value.clamp(0.0, 1.0));
}

extern "C" fn emitter_alpha_range(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_alpha_range, 0.0)
}

extern "C" fn emitter_set_alpha_range(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_alpha_range = value.abs());
}

extern "C" fn emitter_alpha_speed(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_alpha_speed, 0.0)
}

extern "C" fn emitter_set_alpha_speed(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_alpha_speed = value);
}

extern "C" fn emitter_rotation(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_rotation, 0.0)
}

extern "C" fn emitter_set_rotation(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_rotation = value);
}

extern "C" fn emitter_rotation_range(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_rotation_range, 0.0)
}

extern "C" fn emitter_set_rotation_range(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_rotation_range = value.abs());
}

extern "C" fn emitter_rotation_speed(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_rotation_speed, 0.0)
}

extern "C" fn emitter_set_rotation_speed(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_rotation_speed = value);
}

extern "C" fn emitter_color(this: Id, _selector: Sel) -> Id {
    let (cached, rgba) = read_emitter(
        this,
        |state| (state.particle_color_object, state.particle_color),
        (0, DEFAULT_WHITE),
    );
    color_object_or_make(cached, rgba)
}

extern "C" fn emitter_set_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_WHITE);
    with_emitter_mut(this, |state| {
        state.particle_color = rgba;
        state.particle_color_object = color;
    });
}

extern "C" fn emitter_color_blend(this: Id, _selector: Sel) -> f64 {
    read_emitter(this, |state| state.particle_color_blend_factor, 0.0)
}

extern "C" fn emitter_set_color_blend(this: Id, _selector: Sel, value: f64) {
    with_emitter_mut(this, |state| state.particle_color_blend_factor = value.clamp(0.0, 1.0));
}

extern "C" fn emitter_blend_mode(this: Id, _selector: Sel) -> isize {
    read_emitter(this, |state| state.particle_blend_mode, super::BLEND_MODE_ALPHA)
}

extern "C" fn emitter_set_blend_mode(this: Id, _selector: Sel, mode: isize) {
    with_emitter_mut(this, |state| state.particle_blend_mode = mode);
}

extern "C" fn emitter_target_node(this: Id, _selector: Sel) -> Id {
    read_emitter(this, |state| state.target_node, 0)
}

extern "C" fn emitter_set_target_node(this: Id, _selector: Sel, target: Id) {
    note_named(target);
    with_emitter_mut(this, |state| state.target_node = target);
}

extern "C" fn emitter_advance_simulation(this: Id, _selector: Sel, seconds: f64) {
    let steps = ((seconds.max(0.0) / (1.0 / 60.0)).ceil() as usize).clamp(1, 180);
    let step = seconds.max(0.0) / steps as f64;
    for _ in 0..steps {
        advance_emitter(this, step);
    }
}

extern "C" fn emitter_reset_simulation(this: Id, _selector: Sel) {
    with_emitter_mut(this, |state| {
        state.particles.clear();
        state.emitted_count = 0;
        state.emit_accumulator = 0.0;
    });
}
