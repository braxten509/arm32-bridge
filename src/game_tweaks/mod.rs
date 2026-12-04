//! Optional per-game enhancements isolated from the general bridge engine.
//!
//! Loaded through function-wrap hooks (`wraps`) only when a matching game library
//! is opened, keeping game-specific tweaks out of core translation and runtime code.
//! Main parts, in order: Flash menu helpers, Monster Life store, Rule the Kingdom helpers, texture packs, and hooks.

pub mod gameswf_blend;
pub mod gameswf_menus;
pub mod monster_life_store;
pub mod rule_the_kingdom_textures;
pub mod rule_the_kingdom_zoom;
pub mod texture_pack;
pub mod wraps;
