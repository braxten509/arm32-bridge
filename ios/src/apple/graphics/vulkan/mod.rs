//! Vulkan underneath Metal, for what OpenGL ES cannot do: the parts that know nothing about Metal.
//!
//! Used by `crate::apple::graphics::metal`'s `vulkan_*` files, which translate Metal's work into
//! these. Uses `ash` and `libc`; libvulkan is loaded while running, so a system without it loses nothing.
//!
//! Main parts, in order: `loader` (the library), `device` (the chip and what it can do), `memory`,
//! `big_set` (every texture and sampler in one descriptor set), `timeline` (who has finished what),
//! `recorder` (command buffers and what waits to be destroyed), `transient` (short-lived bytes) and
//! `pipeline_store` (compiled pipelines kept on disk).

pub(crate) mod big_set;
pub(crate) mod device;
mod device_features;
mod loader;
pub(crate) mod memory;
pub(crate) mod pipeline_store;
pub(crate) mod recorder;
pub(crate) mod timeline;
pub(crate) mod transient;
