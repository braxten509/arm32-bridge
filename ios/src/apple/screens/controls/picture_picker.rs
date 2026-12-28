//! `UIImagePickerController` with nothing to show; `photos_ui::camera_screen` takes over on a phone.
//!
//! Used by `super::register` during UIKit control setup, so that programs hear that the user cancelled.
//!
//! Uses `super::helpers`, `core_data::string`, `shared::{object, properties, stubs}`, `apple_objects::runtime`,
//! and `loader::symbols`.
//!
//! Main parts, in order: picker key constants, `register`, and the picker's settings and cancellation.

use super::helpers::{get_id, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const DEFAULT_VIDEO_MAX_DURATION: f64 = 600.0;

const IMAGE_PICKER_KEYS: [&str; 7] = [
    "UIImagePickerControllerMediaType",
    "UIImagePickerControllerOriginalImage",
    "UIImagePickerControllerEditedImage",
    "UIImagePickerControllerCropRect",
    "UIImagePickerControllerMediaURL",
    "UIImagePickerControllerReferenceURL",
    "UIImagePickerControllerMediaMetadata",
];

/// Registers `UIImagePickerController` and the names of what it would tell.
pub(super) fn register(registry: &mut Registry) {
    let picker = define_class(
        "UIImagePickerController",
        "UINavigationController",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        picker,
        &[
            ("isSourceTypeAvailable:", class_no_with_int as usize),
            ("availableMediaTypesForSourceType:", class_nil_with_int as usize),
            ("isCameraDeviceAvailable:", class_no_with_int as usize),
            ("isFlashAvailableForCameraDevice:", class_no_with_int as usize),
            ("availableCaptureModesForCameraDevice:", class_nil_with_int as usize),
        ],
    );
    methods(
        picker,
        &[
            ("sourceType", picker_source as usize),
            ("setSourceType:", picker_set_source as usize),
            ("allowsEditing", picker_editing as usize),
            ("setAllowsEditing:", picker_set_editing as usize),
            ("allowsImageEditing", picker_editing as usize),
            ("setAllowsImageEditing:", picker_set_editing as usize),
            ("mediaTypes", picker_media_types as usize),
            ("setMediaTypes:", picker_set_media_types as usize),
            ("cameraDevice", picker_camera_device as usize),
            ("setCameraDevice:", picker_set_camera_device as usize),
            ("showsCameraControls", picker_shows_controls as usize),
            ("setShowsCameraControls:", picker_set_shows_controls as usize),
            ("cameraOverlayView", picker_overlay as usize),
            ("setCameraOverlayView:", picker_set_overlay as usize),
            ("cameraCaptureMode", picker_capture_mode as usize),
            ("setCameraCaptureMode:", picker_set_capture_mode as usize),
            ("videoQuality", picker_quality as usize),
            ("setVideoQuality:", picker_set_quality as usize),
            ("videoMaximumDuration", picker_duration as usize),
            ("setVideoMaximumDuration:", picker_set_duration as usize),
            ("takePicture", stubs::return_nothing as usize),
            ("startVideoCapture", stubs::return_false as usize),
            ("stopVideoCapture", stubs::return_nothing as usize),
            ("gamebridgeAnswerShown", picker_answer_shown as usize),
        ],
    );
    for name in IMAGE_PICKER_KEYS {
        registry.data(name, leak(string::make(name)));
    }
}

define_property!(picker_source, picker_set_source_raw, "sourceType", isize, 0);
define_property!(picker_editing, picker_set_editing, "allowsEditing", bool, false);
define_property!(picker_media_types, picker_set_media_types, "mediaTypes", id, 0);
define_property!(picker_camera_device, picker_set_camera_device, "cameraDevice", isize, 0);
define_property!(
    picker_shows_controls,
    picker_set_shows_controls,
    "showsCameraControls",
    bool,
    true
);
define_property!(picker_overlay, picker_set_overlay, "cameraOverlayView", id, 0);
define_property!(
    picker_capture_mode,
    picker_set_capture_mode,
    "cameraCaptureMode",
    isize,
    0
);
define_property!(picker_quality, picker_set_quality, "videoQuality", isize, 1);
define_property!(
    picker_duration,
    picker_set_duration,
    "videoMaximumDuration",
    f64,
    DEFAULT_VIDEO_MAX_DURATION
);

extern "C" fn picker_set_source(this: Id, selector: Sel, source: isize) {
    crate::log!("photo picker: source {source} isn't available here");
    picker_set_source_raw(this, selector, source);
}

extern "C" fn picker_answer_shown(this: Id, _: Sel) {
    crate::log!("photo picker shown: no photos or camera here, telling the game the user cancelled");
    tell(get_id(this, "delegate"), "imagePickerControllerDidCancel:", &[this]);
}

extern "C" fn class_no_with_int(_: Class, _: Sel, _value: isize) -> bool {
    false
}

extern "C" fn class_nil_with_int(_: Class, _: Sel, _value: isize) -> Id {
    0
}
