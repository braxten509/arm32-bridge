//! The phone's camera for games: finding it, asking the player, moving pictures, photos and codes.
//!
//! Used by `crate::apple`, which calls `register` after the classes that stand for a phone without a
//! camera, and by `loader::android_camera`. Where there is no camera, as on the PC, `register`
//! changes nothing and those classes go on saying so.
//!
//! Main parts, in order: `cameras` (the phone's side and the player's answer), `devices`, `session`
//! (inputs, outputs and connections), `preview`, `frames`, `codes`, `photos`, and `register`.

mod cameras;
mod codes;
mod devices;
mod frames;
mod photos;
mod preview;
mod session;

pub use cameras::{android_answered, has_camera, has_light, request, set_cameras};
pub use frames::{frame_came, Planes};
pub use photos::photo_came;
pub use session::{failed, interrupted};

use crate::apple::shared::sweeper;
use crate::apple_objects::runtime;

/// What games make anew again and again, or let go of to be rid of the camera; the rest stays for good.
const ENDING: &[&str] = &[
    "AVCaptureSession",
    "AVCaptureDeviceInput",
    "AVCaptureInputPort",
    "AVCaptureConnection",
    "AVCaptureDeviceDiscoverySession",
    "AVCaptureVideoDataOutput",
    "AVCaptureMetadataOutput",
    "AVCapturePhotoOutput",
    "AVCaptureStillImageOutput",
    "AVCapturePhotoSettings",
    "AVCaptureResolvedPhotoSettings",
    "AVCapturePhoto",
    "AVMetadataMachineReadableCodeObject",
];

/// Gives the capture classes the phone's cameras, if it has some.
pub fn register() {
    if !cameras::cameras().is_empty() {
        devices::register();
        session::register();
        preview::register();
        frames::register();
        codes::register();
        photos::register();
        for name in ENDING {
            sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
        }
    }
}
