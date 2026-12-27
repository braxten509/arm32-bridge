//! Apple UIKit windows, views, controls, tables, storyboards, nibs, touches, gestures, and typing.
//!
//! Used by `apple::register`, `graphics::pictures`, `loader::android`, and 32-bit iOS UI bridges.
//! Uses `apple::shared`, `apple::core_data`, `apple::graphics`, `apple::services`, `apple_objects`,
//! `apple_system`, and `loader`.
//!
//! Main parts, in order: controls, `dynamics` (elements that fall and bump), gestures, nib loading, pickers, storyboards, tables, touch
//! delivery, text typing, and core views/windows/controllers (`views`).

pub mod controls;
pub mod dynamics;
pub mod gestures;
pub mod nib;
pub mod pickers;
pub mod storyboard;
pub mod tables;
pub mod touch;
pub(crate) mod traits;
pub mod typing;
pub mod views;
