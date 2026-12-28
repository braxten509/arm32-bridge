//! Apple 2D drawing, layers, animations, pictures, OpenGL ES, EAGL, textures, and vsync.
//!
//! Used by `fw::register`, `screens/`, `media/`, and `loader::android` for rendering surfaces,
//! picture lists, CoreGraphics bitmaps, CoreAnimation, and OpenGL ES calls. Uses `apple::shared`,
//! `apple::core_data`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: animation and layers, 2D drawing and geometry (`drawing`, `bezier`,
//! `geometry`, `image_files`), image filtering (`core_image`), OpenGL ES, Metal, and textures
//! (`eagl`, `metal`, `opengl`, `pvrtc`, `texture_cache`, `frame_slots`, `frame_power`, `vsync`, `vulkan`), and UIKit
//! picture list encoding (`pictures`, `png`).

pub use gamebridge_base::apple::graphics::{geometry, vsync};

pub mod animation;
pub mod asset_packs;
pub mod bezier;
pub mod core_image;
pub mod core_text;
pub mod drawing;
pub mod eagl;
mod frame_power;
pub mod frame_slots;
pub mod glkit;
#[cfg(feature = "own_tests")]
mod glkit_tests;
pub mod image_files;
pub mod io_surface;
pub mod layers;
pub mod metal;
pub mod metal_fx;
pub mod metal_shaders;
pub mod model_io;
pub mod opengl;
pub mod performance_shaders;
pub mod pictures;
pub mod png;
pub mod pvrtc;
pub mod scene_kit;
mod soft_corners;
pub mod sprite_kit;
pub mod texture_cache;
pub mod vision;
pub mod vulkan;
