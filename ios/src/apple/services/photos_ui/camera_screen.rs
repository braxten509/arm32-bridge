//! `UIImagePickerController` with the camera: the phone's own camera app takes the photo.
//!
//! Used by `super::register`; without a camera the class stays as `screens::controls::picture_picker` made
//! it. Uses `media::video_assets::capture` for the cameras and the player's permission, and
//! `super::picker` to open the app and wait for its file.
//!
//! Main parts, in order: `register`, what there is, opening, and telling the game.

use super::picker;
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::video_assets::capture;
use crate::apple::screens::controls::tell;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

/// `UIImagePickerControllerSourceTypeCamera`.
const CAMERA: isize = 1;
/// `UIImagePickerControllerCameraDeviceFront`.
const FRONT: isize = 1;
const PICTURE: &str = "public.image";

/// To be run after the phone's cameras are known.
pub fn register() {
    if !(capture::has_camera(false) || capture::has_camera(true)) {
        return;
    }
    let class = runtime::class_named("UIImagePickerController");
    class_methods(
        class,
        &[
            ("isSourceTypeAvailable:", has_source as usize),
            ("availableMediaTypesForSourceType:", kinds as usize),
            ("isCameraDeviceAvailable:", has_side as usize),
            ("isFlashAvailableForCameraDevice:", has_flash as usize),
            ("availableCaptureModesForCameraDevice:", modes as usize),
        ],
    );
    methods(class, &[("gamebridgeAnswerShown", shown as usize)]);
}

// ----- What there is -----

extern "C" fn has_source(_: Class, _: Sel, source: isize) -> bool {
    source == CAMERA
}

extern "C" fn kinds(_: Class, _: Sel, source: isize) -> Id {
    if source == CAMERA {
        collections::array_autoreleased(&[string::hand_out(PICTURE)])
    } else {
        0
    }
}

extern "C" fn has_side(_: Class, _: Sel, side: isize) -> bool {
    capture::has_camera(side == FRONT)
}

extern "C" fn has_flash(_: Class, _: Sel, side: isize) -> bool {
    capture::has_light(side == FRONT)
}

/// Photos alone.
extern "C" fn modes(_: Class, _: Sel, side: isize) -> Id {
    if !capture::has_camera(side == FRONT) {
        return 0;
    }
    collections::array_autoreleased(&[counted::autorelease(collections::number_int(0))])
}

// ----- Opening -----

extern "C" fn shown(this: Id, _: Sel) {
    if property_get(this, "sourceType").unwrap_or(0) as isize != CAMERA {
        crate::log!("photo picker shown: no photos here, telling the game the user cancelled");
        return cancelled(this);
    }
    counted::retain(this);
    let answered = answer_block(Box::new(move |words: [usize; 3]| {
        // Told on another thread.
        crate::apple::screens::controls::later(move || {
            if words[0] & 0xFF != 0 {
                let front = property_get(this, "cameraDevice").unwrap_or(0) as isize == FRONT;
                picker::open_camera(this, front);
            } else {
                cancelled(this);
            }
            counted::release(this);
        });
    }));
    capture::request(answered);
    block_release(answered as *mut BlockHeader);
}

fn delegate(screen: Id) -> Id {
    runtime::send(screen, "delegate", &[])
}

fn cancelled(screen: Id) {
    tell(delegate(screen), "imagePickerControllerDidCancel:", &[screen]);
}

// ----- Telling the game -----

/// The photo the camera app took, or none when the player went back.
pub(super) fn finish(screen: Id, file: Option<&String>) {
    // From its bytes, so that the file with the player's photo need not stay.
    let bytes = file.and_then(|file| {
        let bytes = std::fs::read(file);
        let _ = std::fs::remove_file(file);
        bytes.ok()
    });
    let picture = bytes.map_or(0, |bytes| {
        let bytes = counted::autorelease(data::make(&bytes));
        runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes])
    });
    if picture == 0 {
        return cancelled(screen);
    }
    let listener = delegate(screen);
    let message = "imagePickerController:didFinishPickingMediaWithInfo:";
    if listener != 0 && !runtime::responds(listener, message) {
        let older = "imagePickerController:didFinishPickingImage:editingInfo:";
        tell(listener, older, &[screen, picture, 0]);
        return;
    }
    let named = |key: &str, value: Id| (string::hand_out(key), value);
    let info = collections::dictionary_from(&[
        named("UIImagePickerControllerMediaType", string::hand_out(PICTURE)),
        named("UIImagePickerControllerOriginalImage", picture),
    ]);
    tell(listener, message, &[screen, info]);
    counted::release(info);
}
