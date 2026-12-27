//! Apple PHASE spatial audio framework: engine, scene hierarchy, assets, mixers, and 3D playback.
//!
//! Used by `crate::apple::register` to expose all 59 PHASE classes and by
//! `crate::apple::audio::sound::mix` to render active spatialized PHASE sound events into stereo
//! output with distance attenuation and listener-relative panning.
//!
//! Objective-C classes: `assets`, `engine_mixer`, `math_and_models`, `meta_and_groups`, `mixers`,
//! `scene_objects`, `sound_events` and `sound_nodes`. Playing: `event_tree` makes an event's
//! voices with `branches`, `control` and `levels` set them from the scene (with `spatial` and `pull`), and
//! `render`, `streams` and `reverb` run on the sound thread.
//!
//! Main parts, in order: submodules, public `mix` re-export, and `register`.

mod assets;
mod branches;
mod control;
mod engine_mixer;
mod event_tree;
mod levels;
mod math_and_models;
mod meta_and_groups;
mod mixers;
mod pull;
mod render;
mod reverb;
mod scene_objects;
mod sound_events;
mod sound_nodes;
mod spatial;
mod streams;

pub use render::mix;

/// Registers all 59 PHASE framework classes.
pub fn register() {
    math_and_models::register();
    meta_and_groups::register();
    scene_objects::register();
    mixers::register();
    sound_nodes::register();
    assets::register();
    sound_events::register();
    engine_mixer::register();
}
