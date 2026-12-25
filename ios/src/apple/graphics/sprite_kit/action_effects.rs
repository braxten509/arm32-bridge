//! Leaf `SKAction` effect application: transforms, fading, texture animation, colorize, and blocks.
//!
//! Used by `action_engine` to capture initial node properties and apply curved progress deltas
//! during each frame without holding any mutex across Objective-C callbacks.
//!
//! Uses `super::{action, action_engine, node, state, texture}` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: angle constant, `capture_start_state`, `apply_leaf_effect`, and small
//! interpolation/mutation helpers.

use super::action::ActionKind;
use super::action_engine::ActionRunner;
use super::node::remove_node_from_parent;
use super::state::{NodeState, LABELS, NODES, SPRITES};
use super::texture::texture_size;
use crate::apple_objects::runtime::Id;

const FULL_TURN_RADIANS: f64 = std::f64::consts::TAU;

/// Records `node`'s starting transform, alpha, color, and texture when a leaf action begins.
pub(super) fn capture_start_state(runner: &mut ActionRunner, node: Id) {
    {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = guard.as_ref().and_then(|map| map.get(&node)) {
            runner.start_point = state.position;
            runner.start_angle = state.z_rotation;
            runner.start_scale_x = state.x_scale;
            runner.start_scale_y = state.y_scale;
            runner.start_alpha = state.alpha;
        }
    }
    {
        let guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(sprite) = guard.as_ref().and_then(|map| map.get(&node)) {
            runner.start_color = sprite.color;
            runner.start_blend = sprite.color_blend_factor;
            runner.saved_texture = sprite.texture;
            runner.saved_size = sprite.size;
        }
    }
    if runner.saved_texture == 0 {
        let guard = LABELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(label) = guard.as_ref().and_then(|map| map.get(&node)) {
            runner.start_color = label.color;
            runner.start_blend = label.color_blend_factor;
        }
    }
}

/// Applies one frame of a leaf `SKAction` onto `node` at curved progress `curved`.
pub(super) fn apply_leaf_effect(
    runner: &mut ActionRunner,
    node: Id,
    curved: f64,
    delta_curved: f64,
    elapsed: f64,
    finished: bool,
) {
    match &runner.spec.kind {
        ActionKind::MoveBy { delta_x, delta_y } => {
            mutate_node(node, |state| {
                state.position.x += delta_x * delta_curved;
                state.position.y += delta_y * delta_curved;
            });
        }
        ActionKind::MoveTo { target } => {
            let start = runner.start_point;
            mutate_node(node, |state| {
                state.position.x = lerp(start.x, target.x, curved);
                state.position.y = lerp(start.y, target.y, curved);
            });
        }
        ActionKind::MoveToX { target_x } => {
            let start_x = runner.start_point.x;
            mutate_node(node, |state| state.position.x = lerp(start_x, *target_x, curved));
        }
        ActionKind::MoveToY { target_y } => {
            let start_y = runner.start_point.y;
            mutate_node(node, |state| state.position.y = lerp(start_y, *target_y, curved));
        }
        ActionKind::RotateBy { delta_angle } => {
            mutate_node(node, |state| state.z_rotation += delta_angle * delta_curved);
        }
        ActionKind::RotateTo {
            target_angle,
            shortest_unit_arc,
        } => {
            // The short way ends at the very angle asked for, so it may start whole turns away.
            let difference = if *shortest_unit_arc {
                shortest_angle_delta(runner.start_angle, *target_angle)
            } else {
                *target_angle - runner.start_angle
            };
            let start = *target_angle - difference;
            mutate_node(node, |state| state.z_rotation = start + difference * curved);
        }
        ActionKind::ScaleBy { scale_x, scale_y } => {
            let start_x = runner.start_scale_x;
            let start_y = runner.start_scale_y;
            let target_x = start_x * *scale_x;
            let target_y = start_y * *scale_y;
            mutate_node(node, |state| {
                state.x_scale += (target_x - start_x) * delta_curved;
                state.y_scale += (target_y - start_y) * delta_curved;
            });
        }
        ActionKind::ScaleTo { target_x, target_y } => {
            let start_x = runner.start_scale_x;
            let start_y = runner.start_scale_y;
            mutate_node(node, |state| {
                state.x_scale = lerp(start_x, *target_x, curved);
                state.y_scale = lerp(start_y, *target_y, curved);
            });
        }
        ActionKind::ScaleXTo { target_x } => {
            let start_x = runner.start_scale_x;
            mutate_node(node, |state| state.x_scale = lerp(start_x, *target_x, curved));
        }
        ActionKind::ScaleYTo { target_y } => {
            let start_y = runner.start_scale_y;
            mutate_node(node, |state| state.y_scale = lerp(start_y, *target_y, curved));
        }
        ActionKind::FadeAlphaBy { delta_alpha } => {
            mutate_node(node, |state| {
                state.alpha = (state.alpha + delta_alpha * delta_curved).clamp(0.0, 1.0);
            });
        }
        ActionKind::FadeAlphaTo { target_alpha } => {
            let start_alpha = runner.start_alpha;
            mutate_node(node, |state| {
                state.alpha = lerp(start_alpha, *target_alpha, curved).clamp(0.0, 1.0);
            });
        }
        ActionKind::SetHidden { hidden } => {
            mutate_node(node, |state| state.hidden = *hidden);
        }
        ActionKind::SetTexture { texture, resize } => {
            apply_sprite_texture(node, *texture, *resize);
        }
        ActionKind::AnimateTextures {
            textures,
            time_per_frame,
            resize,
            restore,
        } => {
            if !textures.is_empty() {
                if finished && *restore {
                    let saved_texture = runner.saved_texture;
                    let saved_size = runner.saved_size;
                    let mut guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    if let Some(sprite) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
                        sprite.texture = saved_texture;
                        if *resize {
                            sprite.size = saved_size;
                        }
                    }
                } else {
                    let frame_index = if *time_per_frame <= 0.0 {
                        textures.len() - 1
                    } else {
                        ((elapsed / *time_per_frame).floor() as usize).min(textures.len() - 1)
                    };
                    if runner.last_frame_index != Some(frame_index) {
                        runner.last_frame_index = Some(frame_index);
                        apply_sprite_texture(node, textures[frame_index], *resize);
                    }
                }
            }
        }
        ActionKind::Colorize {
            color,
            color_object,
            blend_factor,
        } => apply_colorize(
            node,
            runner.start_color,
            runner.start_blend,
            *color,
            *color_object,
            *blend_factor,
            curved,
            finished,
        ),
        ActionKind::Wait { .. } => {}
        ActionKind::RemoveFromParent => remove_node_from_parent(node),
        ActionKind::RunBlock { block, queue } => {
            if let Some(retained) = block.as_ref() {
                if *queue != 0 {
                    crate::apple_system::mach::dispatch_async(*queue, retained.raw());
                } else {
                    retained.call_void();
                }
            }
        }
        ActionKind::CustomAction { block } => {
            if let Some(retained) = block.as_ref() {
                retained.call_custom_action(node, elapsed);
            }
        }
        ActionKind::Sequence { .. }
        | ActionKind::Group { .. }
        | ActionKind::Repeat { .. }
        | ActionKind::RunActionOnChild { .. }
        | ActionKind::More(_)
        | ActionKind::PlaySound { .. } => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_colorize(
    node: Id,
    start_color: [f64; 4],
    start_blend: f64,
    target_color: Option<[f64; 4]>,
    color_object: Id,
    blend_factor: f64,
    curved: f64,
    finished: bool,
) {
    let next_blend = lerp(start_blend, blend_factor, curved).clamp(0.0, 1.0);
    let next_color = target_color.map(|target| {
        [
            lerp(start_color[0], target[0], curved),
            lerp(start_color[1], target[1], curved),
            lerp(start_color[2], target[2], curved),
            lerp(start_color[3], target[3], curved),
        ]
    });
    let mut updated_sprite = false;
    {
        let mut guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(sprite) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
            sprite.color_blend_factor = next_blend;
            if let Some(rgba) = next_color {
                sprite.color = rgba;
                // Zero means "make one when asked", so animating does not allocate.
                sprite.color_object = if finished { color_object } else { 0 };
            }
            updated_sprite = true;
        }
    }
    if !updated_sprite {
        let mut guard = LABELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(label) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
            label.color_blend_factor = next_blend;
            if let Some(rgba) = next_color {
                label.color = rgba;
                label.color_object = if finished { color_object } else { 0 };
            }
        }
    }
}

fn mutate_node(node: Id, update: impl FnOnce(&mut NodeState)) {
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        update(state);
    }
}

fn apply_sprite_texture(node: Id, texture: Id, resize: bool) {
    let next_size = if resize && texture != 0 {
        Some(texture_size(texture))
    } else {
        None
    };
    let mut guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(sprite) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        sprite.texture = texture;
        if let Some(size) = next_size {
            sprite.size = size;
        }
    }
}

fn lerp(start: f64, end: f64, progress: f64) -> f64 {
    start + (end - start) * progress
}

fn shortest_angle_delta(from_angle: f64, to_angle: f64) -> f64 {
    let mut delta = (to_angle - from_angle) % FULL_TURN_RADIANS;
    if delta > std::f64::consts::PI {
        delta -= FULL_TURN_RADIANS;
    } else if delta < -std::f64::consts::PI {
        delta += FULL_TURN_RADIANS;
    }
    delta
}
