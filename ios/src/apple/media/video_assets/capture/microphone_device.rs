//! The `AVCaptureDevice` that stands for the phone's microphone, and the player's answer about it.
//!
//! Used by `super::devices`, which lists it beside the cameras, and `super::session`. Uses
//! `audio::microphone` for whether there is one and whether the game may hear it.
//!
//! Main parts, in order: its names, the device object, and the permission.

use std::sync::OnceLock;

use super::cameras::{ALLOWED, DENIED, NOT_ASKED};
use crate::apple::audio::microphone::{self, State};
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// The kind a game asks for a microphone by; the old name for the built-in one says the same.
pub(super) const KIND: &str = "AVCaptureDeviceTypeMicrophone";
pub(super) const NAME: &str = "iPhone Microphone";
pub(super) const UNIQUE: &str = "com.apple.avfoundation.avcapturedevice.built-in_audio:0";
/// Set on the one device object that is the microphone.
const MARK: &str = "captureMicrophone";

/// The microphone's device object; none without a microphone.
pub(super) fn device() -> Option<Id> {
    static DEVICE: OnceLock<Id> = OnceLock::new();
    microphone::present().then(|| {
        *DEVICE.get_or_init(|| {
            let device = runtime::alloc_instance(runtime::class_named("AVCaptureDevice"));
            property_set(device, MARK, 1);
            device
        })
    })
}

pub(super) fn is_it(device: Id) -> bool {
    device != 0 && property_get(device, MARK).is_some()
}

/// The game's `AVAuthorizationStatus` for the microphone.
pub(super) fn status() -> isize {
    match microphone::state() {
        State::NotAsked => NOT_ASKED,
        State::Allowed => ALLOWED,
        State::Refused | State::RefusedForGood => DENIED,
    }
}

/// Asks the player if nobody did yet; `handler` (0: none) hears whether the microphone may be used.
pub(super) fn request(handler: usize) {
    let done = match handler {
        0 => None,
        handler => DoneBlock::new(handler, &[]),
    };
    microphone::ask(move |allowed| {
        if let Some(done) = done {
            done_blocks::run(0, move || done.give(&[usize::from(allowed)]));
        }
        super::sound_output::allowed_now();
    });
}
