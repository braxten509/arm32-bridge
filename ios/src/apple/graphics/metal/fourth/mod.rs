//! Metal 4 command queue, encoders, argument tables, compiler, and descriptors on top of Metal.
//!
//! Used by `super::register`. Uses `super` (the Metal classes it builds on) and `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules and `register`.

mod arguments;
mod compiler;
mod compiler_tasks;
mod descriptors;
mod encoders;
mod queue;

use super::define_metal_class;

/// Registers Metal 4; Metal's own classes must be there already.
pub(super) fn register() {
    descriptors::register();
    define_metal_class("MTL4RenderPassDescriptor", "MTLRenderPassDescriptor", &[]);
    arguments::register();
    encoders::register();
    queue::register();
    compiler::register();
}
