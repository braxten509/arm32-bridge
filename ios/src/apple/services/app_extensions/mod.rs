//! App extensions: share and action extensions in the share sheet, notification screens, and running them.
//!
//! Used by `crate::apple::register`; the share sheet asks `sheet_activities` through the screens part's door.
//! Uses the phone service "extensions" (`IosExtensions.kt`).
//!
//! As on an iPhone an extension runs in a process of its own. What is shared and what comes back pass through a
//! folder both processes can read (`hand_off`). Without the phone app no extension is offered.
//!
//! Main parts, in order: submodules, the names both halves use, and `register`.

mod activation;
mod compose_sheet;
mod hand_off;
mod running;
mod sheet_activities;

pub use sheet_activities::sheet_activities;

use crate::loader::symbols::Registry;

/// The phone service's name.
const SERVICE: &str = "extensions";
/// Names the folder of the request this process's extension was started for.
const REQUEST_SETTING: &str = "IOS_EXTENSION_REQUEST";

/// Registers `NSExtensionMain`, the share sheet's extension rows and the standard compose screen.
pub fn register(registry: &mut Registry) {
    registry.function("NSExtensionMain", running::extension_main as usize);
    sheet_activities::register();
    compose_sheet::register();
}
