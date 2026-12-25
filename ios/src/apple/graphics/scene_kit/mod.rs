//! `SceneKit` 3D game framework (`SCNScene`, `SCNNode`, geometry, materials, physics, and renderer).
//!
//! Registered by `crate::apple::register` after `drawing`, `run_loop`, `glkit`, and `metal`.
//! Provides Apple ARM64 ABI math symbols, a full scene graph, procedural primitives, actions,
//! transactions, 3D rigid-body physics, ray-triangle hit testing, and software 3D rendering.
//!
//! Uses `crate::loader::symbols::Registry` and sibling submodules under `scene_kit`.
//!
//! Main parts, in order: submodule declarations and `register()`.

mod action_runner;
mod actions;
mod camera_light;
mod geometry;
mod geometry_buffers;
mod material;
pub mod math;
mod math_symbols;
mod node;
mod node_hierarchy;
mod node_methods;
mod node_vectors;
mod node_world;
mod physics;
mod physics_queries;
mod physics_world;
mod primitive_meshes;
mod primitives;
mod programs;
mod quaternion;
mod renderer;
mod scene;
mod scene_passes;
mod scene_queries;
mod scene_view;
mod shading;
mod shape_pieces;
mod texture;
mod transaction;
mod tube_mesh;

use crate::loader::symbols::Registry;

/// Registers every `SceneKit` Objective-C class, constant, `NSValue` category, and C math symbol.
pub fn register(registry: &mut Registry) {
    math_symbols::register(registry);
    node::register();
    geometry::register(registry);
    primitives::register();
    material::register(registry);
    camera_light::register(registry);
    actions::register();
    transaction::register();
    physics::register();
    physics_world::register();
    scene::register();
    scene_view::register();
    scene_passes::register();
}
