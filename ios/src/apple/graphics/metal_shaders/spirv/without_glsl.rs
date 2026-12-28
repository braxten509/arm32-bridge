//! Whether a library none of whose functions has GLSL still loads.
//!
//! Used by the library's reading of `.metallib` files. The chip side says when Vulkan draws; it
//! then makes such functions from their SPIR-V as the game asks for them.
//!
//! Main parts, in order: the switch, turning it on, and reading it.

use std::sync::atomic::{AtomicBool, Ordering};

static VULKAN_DRAWS: AtomicBool = AtomicBool::new(false);

/// Called by the chip side when Vulkan draws, before the game's libraries are read.
pub fn keep_shaders_without_glsl() {
    VULKAN_DRAWS.store(true, Ordering::Relaxed);
}

/// Whether to keep a library in which only SPIR-V has any function.
pub(in crate::apple::graphics::metal_shaders) fn keeps_shaders_without_glsl() -> bool {
    VULKAN_DRAWS.load(Ordering::Relaxed)
}
