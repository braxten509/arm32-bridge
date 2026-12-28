//! `ReplayKit`: recording the game's own drawn pictures and sound, never another app's.
//!
//! Used by `apple::register`, after the stand-ins that answer for a phone that can't record the screen
//! (`services::unavailable`, `services::newer`), whose answers it replaces. The phone's side is
//! `IosScreenRecording.kt` through `services::phone_services`. Where there is no phone nothing here is
//! registered.
//!
//! Main parts, in order: `recorder` (`RPScreenRecorder`), `frames` (the pictures and sound that come in),
//! `preview` (`RPPreviewViewController`) and `register`.

mod frames;
mod preview;
mod recorder;

use crate::apple::services::phone_services;

const SERVICE: &str = "screen";

pub fn register() {
    if !phone_services::offers(SERVICE) {
        return;
    }
    recorder::register();
    preview::register();
    frames::register();
}
