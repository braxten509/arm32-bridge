//! SpriteKit 2D game framework: scene graph, sprites, textures, actions, physics, and rendering.
//!
//! Used by `crate::apple::register` to expose Apple's `SpriteKit` Objective-C classes and frame
//! loop to 64-bit iPhone games. Uses `crate::apple::{core_data, graphics, screens, services,
//! shared}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: modular job submodules, shared ABI geometry and mode constants, and
//! `register` wiring every SpriteKit class in dependency order.

mod action;
mod action_effects;
mod action_engine;
mod bridge;
mod chip;
mod constraints;
mod effects;
mod emitter_colors;
mod emitters;
mod extra_nodes;
mod keyframes;
mod lights;
mod missing_methods;
mod more_actions;
mod newer_calls;
mod newer_nodes;
mod node;
mod node_actions;
mod node_copy;
mod node_pictures;
mod node_query;
mod overlay;
mod physics;
mod physics_engine;
mod physics_fields;
mod physics_joints;
mod physics_queries;
mod physics_shapes;
mod physics_world;
mod piece_makers;
mod pieces;
mod pushes;
mod render;
mod renderer;
mod reversed_actions;
pub(crate) mod rigid_bodies;
mod saved_actions;
mod saved_files;
mod saved_nodes;
mod saved_tiles;
mod scene;
mod shader_values;
mod shading;
mod shape_pieces;
mod shapes_and_labels;
mod sound_nodes;
mod sprites;
mod state;
mod texture;
mod texture_atlas;
mod tile_choosing;
mod tile_maps;
mod tile_sets;
mod touches;
mod transition;
mod video_nodes;
mod view;
mod warp_and_reach;

pub(crate) use overlay::{change_overlay, draw_overlay, step_overlay, touch_overlay};
pub(crate) use physics::PIXELS_PER_METER;
pub(crate) use physics_fields::swirl_at;
pub(crate) use physics_shapes::{edges_of, metres, solid_of, BodyShape};
pub(crate) use saved_files::{open_scene, scene_file};
pub(crate) use texture::picture_of_texture;

use crate::apple_objects::runtime;
use crate::loader::symbols::Registry;

pub(super) const OBJECT_INSTANCE_SIZE: usize = 8;
pub(super) const VIEW_INSTANCE_SIZE: usize = 16;

pub(super) const BLEND_MODE_ALPHA: isize = 0;
pub(super) const BLEND_MODE_ADD: isize = 1;
pub(super) const BLEND_MODE_SUBTRACT: isize = 2;
pub(super) const BLEND_MODE_MULTIPLY: isize = 3;
pub(super) const BLEND_MODE_MULTIPLY_X2: isize = 4;
pub(super) const BLEND_MODE_SCREEN: isize = 5;
pub(super) const BLEND_MODE_REPLACE: isize = 6;
pub(super) const BLEND_MODE_MULTIPLY_ALPHA: isize = 7;

pub(super) const SCALE_MODE_ASPECT_FILL: isize = 1;
pub(super) const SCALE_MODE_ASPECT_FIT: isize = 2;
pub(super) const SCALE_MODE_RESIZE_FILL: isize = 3;

pub(super) const TIMING_LINEAR: isize = 0;
pub(super) const TIMING_EASE_IN: isize = 1;
pub(super) const TIMING_EASE_OUT: isize = 2;
pub(super) const TIMING_EASE_IN_OUT: isize = 3;

pub(super) const FILTERING_NEAREST: isize = 0;
pub(super) const FILTERING_LINEAR: isize = 1;

pub(super) const LABEL_ALIGN_VERTICAL_BASELINE: isize = 0;
pub(super) const LABEL_ALIGN_VERTICAL_CENTER: isize = 1;
pub(super) const LABEL_ALIGN_VERTICAL_TOP: isize = 2;
pub(super) const LABEL_ALIGN_VERTICAL_BOTTOM: isize = 3;

pub(super) const LABEL_ALIGN_HORIZONTAL_CENTER: isize = 0;
pub(super) const LABEL_ALIGN_HORIZONTAL_LEFT: isize = 1;
pub(super) const LABEL_ALIGN_HORIZONTAL_RIGHT: isize = 2;

/// `value` held between `lower` and `upper` without the panic `f64::clamp` has for bad bounds.
pub(super) fn bounded(value: f64, lower: f64, upper: f64) -> f64 {
    value.max(lower).min(upper)
}

/// A 2D vector matching Apple's `CGVector` ABI (`{ CGFloat dx; CGFloat dy; }`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector {
    pub x: f64,
    pub y: f64,
}

/// Registers every SpriteKit Objective-C class, category method, and cleanup listener.
pub fn register(registry: &mut Registry) {
    let _ = registry;
    bridge::ensure_protocols();
    texture::register();
    texture_atlas::register();
    action::register();
    more_actions::register();
    physics::register();
    physics_world::register();
    node::register();
    node_actions::register();
    node_copy::register();
    touches::register();
    sprites::register();
    shapes_and_labels::register();
    keyframes::register();
    emitters::register();
    extra_nodes::register();
    lights::register();
    shader_values::register();
    sound_nodes::register();
    video_nodes::register();
    tile_sets::register();
    tile_maps::register();
    physics_fields::register();
    constraints::register();
    scene::register();
    transition::register();
    view::register();
    renderer::register();
    newer_nodes::register();
    saved_nodes::register();
    saved_actions::register();
    saved_tiles::register();
    saved_files::register();
    newer_calls::register();
    missing_methods::register();
    runtime::on_object_finished(state::cleanup_object);
}
