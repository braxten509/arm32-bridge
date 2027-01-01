//! UIKit `-initWithCoder:` decoders, `UIStoryboard` scene loading, segues, and main storyboard launch.
//!
//! Used by `crate::apple::register` (via `register`), `crate::apple::screens::views` (via
//! `UIViewController` nib and modal transition handlers), and `crate::apple::services::app` (via
//! `load_main_interface` and `show_main_window`).
//!
//! Uses only standard `NSCoder` and `UINib` Objective-C messages to talk to `super::nib`, keeping
//! nib archive decoding decoupled from storyboard control flow.
//!
//! Main parts, in order: submodule declarations and companion test suites, public re-exports,
//! test nib stand-in constant, and `register`.

mod bar_decoders;
pub(in crate::apple::screens) mod coder;
mod collection_decoders;
mod container_decoders;
mod control_decoders;
mod extra_control_decoders;
mod launch;
mod layout_decoders;
mod references;
pub mod scenes;
mod segues;
mod showing;
mod static_tables;
pub(in crate::apple::screens) mod trait_storage;
mod unwinding;
mod view_decoders;

#[cfg(feature = "own_tests")]
mod control_decoder_tests;
#[cfg(feature = "own_tests")]
mod lifecycle_tests;
#[cfg(feature = "own_tests")]
mod scene_and_segue_tests;
#[cfg(feature = "own_tests")]
pub mod test_support;
#[cfg(feature = "own_tests")]
mod view_decoder_tests;

#[cfg(feature = "own_tests")]
use std::sync::atomic::AtomicBool;

use crate::loader::symbols::Registry;

pub(crate) use launch::window_for;
pub use launch::{load_main_interface, load_main_interface_from, main_storyboard_name, main_window, show_main_window};
pub(in crate::apple::screens) use scenes::perform_embedded;
pub use scenes::{
    controller_init_with_nib, controller_load_view, controller_modal_transition_style,
    controller_set_modal_transition_style, has_interface_file,
};
pub(in crate::apple::screens) use static_tables::perform_cell_segue;

/// Stand-in `UINib` class name registered by storyboard unit tests.
#[cfg(feature = "own_tests")]
pub(super) const TEST_NIB_CLASS: &str = "StoryboardTestNib";
/// Set once `TEST_NIB_CLASS` has both its class and instance methods attached.
#[cfg(feature = "own_tests")]
pub(super) static TEST_NIB_READY: AtomicBool = AtomicBool::new(false);

/// Registers UIKit `-initWithCoder:` handlers, `UIStoryboard`, scenes, segues, and templates.
pub fn register(_registry: &mut Registry) {
    view_decoders::register();
    layout_decoders::register();
    control_decoders::register();
    extra_control_decoders::register();
    scenes::register();
    segues::register();
    showing::register();
    static_tables::register();
    bar_decoders::register();
    references::register();
    collection_decoders::register();
    container_decoders::register();
    trait_storage::register();
}
