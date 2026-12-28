//! Shared Apple framework base classes, reference counting, properties, and stubs.
//!
//! Used across all Apple framework folders so object roots, reference counts, property storage,
//! common no-op method handlers, and 32-bit bridge hooks live in one place. Uses `apple_objects`,
//! `apple_system`, and `loader`.
//!
//! Main parts, in order: 32-bit bridge hooks (`bridge_hooks`), reference counting (`counted`),
//! simple classes written as tables (`described`), blocks called on another thread (`done_blocks`), the counts of the game's own objects
//! (`game_objects`), copied handler blocks (`handler_blocks`), shared rotating simplex noise (`noise_field`), and the
//! `NSObject` root (`object`).
//!
//! Then shared property storage (`properties`), auto-generated SDK constants (`sdk_constants`),
//! classes that count their own references (`self_counted`), remembered settings (`stored_settings`), no-op stubs (`stubs`),
//! dynamic CoreFoundation type IDs (`type_ids`) whether the owner can be checked (`user_check`)
//! and groups of vectors in registers (`vector_groups`).
//!
//! For tests only: how they wait for another thread (`test_gate`).

pub(crate) mod answer_blocks;
pub(crate) mod asking;
pub mod bridge_hooks;
pub mod counted;
#[cfg(feature = "own_tests")]
mod counted_tests;
pub mod described;
pub mod done_blocks;
pub mod game_objects;
pub mod handler_blocks;
pub mod held;
pub(crate) mod noise_field;
pub mod object;
pub mod object_tally;
pub(crate) mod per_object;
mod process_memory;
pub mod properties;
mod release_turns;
pub mod sdk_constants;
#[cfg(feature = "own_tests")]
mod sdk_constants_tests;
pub mod self_counted;
pub mod stored_settings;
pub mod stubs;
pub mod sweeper;
#[cfg(feature = "own_tests")]
pub mod test_gate;
pub mod type_ids;
pub(crate) mod user_check;
pub(crate) mod vector_groups;
