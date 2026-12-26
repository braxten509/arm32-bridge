//! Apple's `GLKit`: game views, textures from files, ready-made effects, and matrix math.
//!
//! Registered by `crate::apple::register` after `eagl`, `opengl` and the screens. `view::display_instead`
//! is used by `crate::apple::screens::views`, `deliver_texture_async` by MetalKit's loader, and `math`
//! by SceneKit and the 32-bit layer. Uses `crate::apple::{graphics, screens, shared}`.
//!
//! Main parts, in order: `view`, `controller`, `textures` with `upload`, the effects (`effect`,
//! `effect_parts`, `numbers`, `shading`, `skybox`), `math` and `stack`, then `register`.

mod controller;
mod effect;
mod effect_parts;
pub mod math;
mod numbers;
mod shading;
mod skybox;
mod stack;
mod textures;
mod upload;
mod view;

use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(crate) use textures::deliver_texture_async;
pub(crate) use view::display_instead;

/// Registers GLKit's classes and its math functions.
pub fn register(registry: &mut Registry) {
    view::register();
    controller::register();
    textures::register();
    effect_parts::register();
    effect::register();
    skybox::register();
    math::register_math_symbols(registry);
    stack::register(registry);
}

/// Runs a parent class's own version of a method without arguments, as `[super …]` does.
fn call_parent(object: Id, parent: &str, method: &str) {
    let (class, selector) = (runtime::class_named(parent), runtime::sel(method));
    let implementation = runtime::lock().lookup(class, selector);
    if let Some(implementation) = implementation {
        let function: extern "C" fn(Id, runtime::Sel) = unsafe { std::mem::transmute(implementation) };
        function(object, selector);
    }
}
