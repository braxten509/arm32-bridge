//! `UIPopoverController` and `UIImagePickerController` stand-ins for unavailable pickers.
//!
//! Used by `super::register` during UIKit control setup so iPad popover presentations and camera
//! or photo-library pickers report unavailability cleanly as user cancellations.
//!
//! Uses `super::helpers`, `core_data::string`, `graphics::geometry`,
//! `shared::{object, properties, stubs}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: picker key constants, `register`, popover handlers, and photo-picker
//! property/cancellation handlers.

use super::helpers::{get_id, later, pair_property, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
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

/// Registers `UIPopoverController`, `UIImagePickerController`, and image picker info key symbols.
pub(super) fn register(registry: &mut Registry) {
    let popover = define_class("UIPopoverController", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        popover,
        &[
            ("initWithContentViewController:", popover_init as usize),
            ("contentViewController", popover_content as usize),
            ("setContentViewController:", popover_set_content as usize),
            (
                "setContentViewController:animated:",
                popover_set_content_animated as usize,
            ),
            ("delegate", popover_delegate as usize),
            ("setDelegate:", popover_set_delegate as usize),
            ("isPopoverVisible", popover_visible as usize),
            ("popoverArrowDirection", popover_arrow as usize),
            ("passthroughViews", popover_passthrough as usize),
            ("setPassthroughViews:", popover_set_passthrough as usize),
            ("popoverContentSize", popover_size as usize),
            ("setPopoverContentSize:", popover_set_size as usize),
            ("setPopoverContentSize:animated:", popover_set_size_animated as usize),
            (
                "presentPopoverFromRect:inView:permittedArrowDirections:animated:",
                popover_present_from_rect as usize,
            ),
            (
                "presentPopoverFromBarButtonItem:permittedArrowDirections:animated:",
                popover_present_from_item as usize,
            ),
            ("dismissPopoverAnimated:", popover_dismiss as usize),
        ],
    );
    let _ = (popover_set_visible_unused, popover_set_arrow_unused);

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

define_property!(popover_content, popover_set_content, "contentViewController", id, 0);
define_property!(popover_delegate, popover_set_delegate, "delegate", assign, 0);
define_property!(popover_visible, popover_set_visible_unused, "visible", bool, false);
define_property!(popover_passthrough, popover_set_passthrough, "passthroughViews", id, 0);
define_property!(popover_arrow, popover_set_arrow_unused, "arrowDirection", isize, -1);
pair_property!(popover_size, popover_set_size, Size, width, height, "size.w", "size.h");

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
define_property!(picker_quality, picker_set_quality, "videoQuality", isize, 1);
define_property!(
    picker_duration,
    picker_set_duration,
    "videoMaximumDuration",
    f64,
    DEFAULT_VIDEO_MAX_DURATION
);

extern "C" fn popover_init(this: Id, _: Sel, content: Id) -> Id {
    property_set(this, "contentViewController", content as u64);
    this
}

extern "C" fn popover_set_content_animated(this: Id, _: Sel, content: Id, _animated: u8) {
    property_set(this, "contentViewController", content as u64);
}

extern "C" fn popover_set_size_animated(this: Id, selector: Sel, size: Size, _animated: u8) {
    popover_set_size(this, selector, size);
}

/// Marks the popover visible and defers `gamebridgeAnswerShown` on its content controller if present.
fn popover_present(this: Id) {
    let content = get_id(this, "contentViewController");
    crate::log!("popover shows {} (not drawn yet)", string::describe_class_of(content));
    property_set(this, "visible", 1);
    if content != 0 && runtime::responds(content, "gamebridgeAnswerShown") {
        later(move || {
            runtime::send(content, "gamebridgeAnswerShown", &[]);
        });
    }
}

extern "C" fn popover_present_from_rect(this: Id, _: Sel, _rect: Rect, _view: Id, _arrows: usize, _animated: u8) {
    popover_present(this);
}

extern "C" fn popover_present_from_item(this: Id, _: Sel, _item: Id, _arrows: usize, _animated: u8) {
    popover_present(this);
}

extern "C" fn popover_dismiss(this: Id, _: Sel, _animated: u8) {
    property_set(this, "visible", 0);
}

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
