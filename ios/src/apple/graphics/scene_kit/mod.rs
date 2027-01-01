//! `SceneKit` 3D game framework (`SCNScene`, `SCNNode`, geometry, materials, physics, and renderer).
//!
//! Registered by `crate::apple::register` after `drawing`, `run_loop`, `glkit`, and `metal`.
//! Provides Apple ARM64 ABI math symbols, a full scene graph, procedural primitives, actions, animations,
//! transactions, 3D rigid-body physics, ray-triangle hit testing, and software 3D rendering.
//!
//! Uses `crate::loader::symbols::Registry` and sibling submodules under `scene_kit`.
//!
//! Main parts, in order: submodule declarations and `register()`.

mod action_runner;
mod actions;
mod bending;
mod body_shapes;
mod camera_controller;
mod camera_light;
mod chip;
mod clipping;
mod constraints;
mod contents;
mod extrusions;
mod force_fields;
mod frames;
mod geometry;
mod geometry_buffers;
mod held_nodes;
mod joints;
mod light_space;
mod line_hits;
mod material;
pub mod math;
mod math_symbols;
mod mirrors;
mod missing_methods;
mod newer_values;
mod node;
mod node_animations;
mod node_hierarchy;
mod node_methods;
mod node_values;
mod node_vectors;
mod node_world;
mod particle_births;
mod particle_blocks;
mod particle_settings;
mod particle_squares;
mod particle_touches;
mod particles;
mod physics;
mod physics_queries;
mod physics_world;
mod primitive_meshes;
mod primitives;
mod program_draw;
mod programs;
mod quaternion;
mod rasterizer;
mod renderer;
mod round_meshes;
mod saved_encoders;
mod saved_particles;
mod saved_scenes;
mod saved_shapes;
mod saved_values;
mod scene;
mod scene_animation;
mod scene_names;
mod scene_passes;
mod scene_queries;
mod scene_sounds;
mod scene_view;
mod shading;
mod shadows;
mod shape_pieces;
mod skies;
mod solid_bodies;
mod surface_pictures;
mod technique_draw;
mod texture;
mod transaction;
mod vehicles;
mod world_step;

use crate::apple_objects::runtime;
use crate::loader::symbols::Registry;

/// The classes whose objects take animations (`SCNAnimatable`).
const ANIMATED_CLASSES: [&str; 6] = [
    "SCNNode",
    "SCNGeometry",
    "SCNMaterial",
    "SCNMaterialProperty",
    "SCNLight",
    "SCNCamera",
];

/// Registers every `SceneKit` Objective-C class, constant, `NSValue` category, and C math symbol.
pub fn register(registry: &mut Registry) {
    math_symbols::register(registry);
    node::register();
    geometry::register(registry);
    primitives::register();
    material::register(registry);
    camera_light::register(registry);
    actions::register();
    constraints::register();
    transaction::register();
    physics::register();
    physics_world::register();
    scene::register();
    scene_view::register();
    scene_passes::register();
    scene_animation::register();
    bending::register();
    particles::register(registry);
    extrusions::register();
    joints::register();
    vehicles::register();
    scene_names::register(registry);
    force_fields::register();
    scene_sounds::register();
    newer_values::register();
    camera_controller::register();
    missing_methods::register(registry);
    saved_scenes::register();
    saved_shapes::register();
    saved_particles::register();
    for class in ANIMATED_CLASSES {
        node_animations::register_methods(runtime::class_named(class));
    }
    runtime::on_object_finished(node_animations::forget);
    runtime::on_object_finished(held_nodes::forget);
    runtime::on_object_finished(body_shapes::forget);
    runtime::on_object_finished(world_step::forget);
    runtime::on_object_finished(vehicles::forget);
    runtime::on_object_finished(programs::forget);
}
