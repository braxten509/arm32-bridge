//! Apple UIKit windows, views, controls, tables, storyboards, nibs, touches, gestures, and typing.
//!
//! Used by `apple::register`, `graphics::pictures`, `loader::android`, and 32-bit iOS UI bridges.
//! Uses `apple::shared`, `apple::core_data`, `apple::graphics`, `apple::services`, `apple_objects`,
//! `apple_system`, and `loader`.
//!
//! Main parts, in order: controls, `dynamics` (elements that fall and bump), `focus`, gestures, nib loading, pickers,
//! `pointer` (mouse and trackpad), `scene_windows`, `spoken` (accessibility), storyboards, tables, touch
//! delivery, text typing, core views/windows/controllers (`views`), and `register_late`.

pub mod controls;
pub mod dynamics;
pub mod focus;
pub mod gestures;
pub mod nib;
pub mod pencil_kit;
pub mod pickers;
pub mod pointer;
pub mod scene_windows;
pub mod spoken;
pub mod storyboard;
pub mod tables;
pub mod touch;
pub mod traits;
pub mod typing;
pub mod views;
pub mod web_pages;

/// Registers what builds on the classes of later systems, once those are all there.
pub fn register_late(registry: &mut crate::loader::symbols::Registry) {
    pointer::register(registry);
    scene_windows::register();
    focus::register();
    spoken::register(registry);
    controls::register_late();
    controls::modern::register_symbols(registry);
}
