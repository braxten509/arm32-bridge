//! `ARError`s: their numbers and words.
//!
//! Used by `session` and `small_values`. The numbers are the documented `ARErrorCode`s; the
//! words are an iPhone's usual ones.
//!
//! Main parts, in order: the numbers, their words, and `error`.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

pub(super) const DOMAIN: &str = "com.apple.arkit.error";

pub(super) const UNSUPPORTED_CONFIGURATION: isize = 100;
pub(super) const SENSOR_FAILED: isize = 102;
pub(super) const CAMERA_UNAUTHORIZED: isize = 103;
pub(super) const HIGH_RESOLUTION_CAPTURE_FAILED: isize = 107;
pub(super) const INVALID_REFERENCE_OBJECT: isize = 301;
pub(super) const OBJECT_MERGE_FAILED: isize = 401;
pub(super) const FILE_FAILED: isize = 500;
pub(super) const REQUEST_FAILED: isize = 501;

/// What an iPhone says and why, for an error of this number.
fn words(code: isize) -> (&'static str, &'static str) {
    match code {
        UNSUPPORTED_CONFIGURATION => (
            "Unsupported configuration.",
            "The provided configuration is not supported on this device.",
        ),
        SENSOR_FAILED => (
            "Required sensor failed.",
            "A sensor failed to deliver the required input.",
        ),
        CAMERA_UNAUTHORIZED => ("Camera access not authorized.", "Camera access has been denied."),
        HIGH_RESOLUTION_CAPTURE_FAILED => (
            "High resolution frame capture failed.",
            "A high resolution frame could not be captured.",
        ),
        INVALID_REFERENCE_OBJECT => ("Invalid reference object.", "The reference object could not be read."),
        OBJECT_MERGE_FAILED => ("Object merge failed.", "The reference objects could not be merged."),
        FILE_FAILED => ("File access failed.", "The file could not be read or written."),
        _ => ("Request failed.", "The request could not be fulfilled."),
    }
}

/// An `NSError` of ARKit's, which whoever gets it holds only if they keep it.
pub(super) fn error(code: isize) -> Id {
    let (description, reason) = words(code);
    let pairs = [
        ("NSLocalizedDescription", description),
        ("NSLocalizedFailureReason", reason),
    ]
    .map(|(key, value)| (string::hand_out(key), string::hand_out(value)));
    let information = collections::dictionary_from(&pairs);
    let made = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::hand_out(DOMAIN), code as usize, information],
    );
    counted::release(information);
    made
}
