//! The phone's camera and microphone for games: pictures, sound, films, photos and codes.
//!
//! Both are found here, and the player asked.
//!
//! Used by `crate::apple`, which calls `register` after the classes that stand for a phone without a
//! camera, and by `loader::android_camera`. Where there is neither camera nor microphone, as on the PC,
//! `register` changes nothing and those classes go on saying so.
//!
//! Main parts, in order: `cameras` (the phone's side and the player's answer), `devices`, `session`
//! (inputs, outputs and connections), `preview`, `frames`, `codes`, `photos`, `microphone_device`,
//! `sound_output` (the microphone's sound), `movie_output` (films), `lens_facts` (for ARKit), `ownership` (which
//! session has the camera), and `register`.

mod cameras;
mod codes;
mod devices;
mod frames;
mod lens_facts;
mod microphone_device;
mod movie_output;
mod ownership;
mod photos;
mod preview;
mod session;
mod sound_output;

pub use cameras::{android_answered, has_camera, has_light, request, set_cameras};
pub use frames::{frame_came, Planes};
pub use lens_facts::{back_lens, back_picture_sizes, exposed, exposure_of, holds_camera, live_picture, Exposure, Lens};
pub use photos::photo_came;
pub use session::{failed, interrupted};

use crate::apple::audio::microphone;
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
    "AVMetadataObject",
    "AVMetadataFaceObject",
    "AVMetadataMachineReadableCodeObject",
    "AVCaptureAudioDataOutput",
    "AVCaptureAudioChannel",
];

/// Gives the capture classes the phone's cameras, if it has some.
pub fn register() {
    // The film output's defaults, connection class, and metadata classes exist on every host.
    movie_output::register();
    session::register_connection_classes();
    codes::register_metadata_classes();
    for name in [
        "AVCaptureInputPort",
        "AVCaptureConnection",
        "AVMetadataObject",
        "AVMetadataFaceObject",
        "AVMetadataMachineReadableCodeObject",
    ] {
        sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
    }
    if !cameras::cameras().is_empty() || microphone::present() {
        devices::register();
        sound_output::register();
        session::register();
        preview::register();
        frames::register();
        codes::register();
        photos::register();
        for name in ENDING {
            sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
        }
        sweeper::sweep_releasing_class(runtime::class_named("AVCaptureMovieFileOutput"), movie_output::gone);
    }
}
