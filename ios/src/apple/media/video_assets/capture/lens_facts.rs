//! What other parts ask about the camera: its sizes, its lens, its exposure and its live picture.
//!
//! Used by `services::augmented_reality`, which runs a session of its own for ARKit, and by
//! `loader::android_camera`, which brings the exposure. Uses `super::cameras` and `super::session`.
//!
//! Main parts, in order: the back camera's sizes and lens, the exposure, and the live picture.

use std::sync::{Mutex, PoisonError};

use super::cameras::cameras;
use super::session::{has_camera_now, number_of};

/// How a camera sees: how wide, in degrees across its sensor's longer side, and how far its pictures are
/// turned against what an iPhone's camera gives.
pub struct Lens {
    pub field_of_view: f64,
    pub turned: i32,
}

/// What the camera's last picture was taken with.
#[derive(Clone, Copy)]
pub struct Exposure {
    pub seconds: f64,
    pub sensitivity: f64,
    pub aperture: f64,
}

/// The session the exposure was told for, and the exposure.
static EXPOSURE: Mutex<Option<(u64, Exposure)>> = Mutex::new(None);

fn back() -> Option<&'static super::cameras::Camera> {
    cameras().iter().find(|camera| !camera.front)
}

/// The sizes of the back camera's moving pictures, largest first; none without one.
pub fn back_picture_sizes() -> Vec<(u32, u32)> {
    back().map_or_else(Vec::new, |camera| camera.sizes.clone())
}

pub fn back_lens() -> Option<Lens> {
    back().map(|camera| Lens {
        field_of_view: f64::from(camera.field_of_view),
        turned: camera.turned - 90,
    })
}

/// Android's camera of session `number` changed how it exposes.
pub fn exposed(number: u64, exposure: Exposure) {
    *EXPOSURE.lock().unwrap_or_else(PoisonError::into_inner) = Some((number, exposure));
}

/// How the camera of a session exposes, if Android has told.
pub fn exposure_of(session: crate::apple_objects::runtime::Id) -> Option<Exposure> {
    let number = number_of(session);
    let kept = *EXPOSURE.lock().unwrap_or_else(PoisonError::into_inner);
    kept.filter(|&(of, _)| of == number).map(|(_, exposure)| exposure)
}

/// The words that have the phone draw a running session's picture, filling a layer and turned by `angle`
/// (see `preview`); none while it does not run or another session has the camera.
pub fn live_picture(session: crate::apple_objects::runtime::Id, angle: i32) -> Option<String> {
    holds_camera(session).then(|| format!("camera:{}:fill:{angle}:0", number_of(session)))
}

/// Whether a session runs and has the phone's camera.
pub fn holds_camera(session: crate::apple_objects::runtime::Id) -> bool {
    has_camera_now(session)
}
