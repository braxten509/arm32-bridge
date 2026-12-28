//! What the screens part (views, controls, tables, touches) needs from the parts above it.
//!
//! Used by `apple::screens`. Opened by `crate::open_doors`.
//!
//! Main parts, in order: extensions in the share sheet, the app's own life, game controllers, web pages, and tests.

use crate::apple_objects::runtime::Id;

gamebridge_base::doors! {
    /// New share sheet rows for the installed apps' extensions.
    fn extension_activities() -> Vec<Id>;

    /// `UIApplicationState`: 0 in use, 1 in front but not in use, 2 in the background.
    fn app_state() -> usize;
    /// Whether the game has started its `UIApplication`.
    fn app_is_running() -> bool;

    /// Presses or lets go of a button of a controller on the screen.
    fn update_button(controller: Id, input: &str, value: f32, pressed: bool);
    /// Moves a stick or cross of a controller on the screen.
    fn update_dpad(controller: Id, input: &str, x: f32, y: f32);

    /// The cookies of a store that belong to an address.
    fn matching_cookies(store: Id, address: Id) -> Vec<Id>;

    /// Types `text` the way the phone app does; whether every string handed out came back.
    #[cfg(feature = "own_tests")]
    fn type_through_jni(text: &str) -> bool;
}
