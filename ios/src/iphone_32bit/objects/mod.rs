//! Objective-C boundary between 32-bit guest game code and the 64-bit host iPhone layer.
//!
//! Used by `crate::iphone_32bit` (`register_all`, `register_bridge_hooks`, and `run`) and by
//! unit tests across `apple/` and `iphone_32bit/`. Connects the 32-bit ARM translator and Mach-O
//! metadata to `crate::apple_objects` and `crate::apple`.
//!
//! Main parts, in order: public submodules for object bridging, class tables, argument conversion,
//! Grand Central Dispatch, type encodings, exceptions, forwarding, C runtime functions, host
//! mirrors, protocols, framework selector tables, test doubles, and runner wiring, followed by
//! the `game_fixes` re-export and companion test modules.

pub mod bridge;
pub mod classes;
pub mod convert;
pub mod dispatch;
pub mod encoding;
pub mod exceptions;
pub mod forward;
pub mod functions;
pub mod mirror;
#[cfg(feature = "own_tests")]
mod nib_tests;
pub mod protocols;
pub mod selectors;
#[cfg(feature = "own_tests")]
mod storyboard_tests;
#[cfg(feature = "own_tests")]
pub mod testing;
pub mod wire;

pub use super::game_fixes;

#[cfg(feature = "own_tests")]
mod classes_tests;
#[cfg(feature = "own_tests")]
mod forward_tests;
