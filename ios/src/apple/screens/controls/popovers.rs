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

use super::helpers::{
    get_float, get_id, later, new_view_named, pair_property, screen_rect, set_frame, tell, OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views::view_state;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_set, property_set_held, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const DEFAULT_VIDEO_MAX_DURATION: f64 = 600.0;
const DEFAULT_POPOVER_WIDTH: f64 = 320.0;
const DEFAULT_POPOVER_HEIGHT: f64 = 420.0;
const POPOVER_MARGIN: f64 = 12.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;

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
            ("gamebridgeBackdropTapped:", popover_backdrop_tapped as usize),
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
    property_set_held(this, "contentViewController", content);
    this
}

extern "C" fn popover_set_content_animated(this: Id, _: Sel, content: Id, _animated: u8) {
    property_set_held(this, "contentViewController", content);
}

extern "C" fn popover_set_size_animated(this: Id, selector: Sel, size: Size, _animated: u8) {
    popover_set_size(this, selector, size);
}

fn host_window_for(view: Id) -> Id {
    let mut current = view;
    for _ in 0..128 {
        if current == 0 {
            break;
        }
        let parent = view_state(current).superview;
        if parent == 0 {
            return current;
        }
        current = parent;
    }
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    if app == 0 {
        0
    } else {
        runtime::send(app, "keyWindow", &[])
    }
}

fn color_rgba(red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    let class = runtime::class_named("UIColor");
    let selector = runtime::sel("colorWithRed:green:blue:alpha:");
    match runtime::imp_for(class, selector) {
        Some(imp) => {
            let function: extern "C" fn(Class, Sel, f64, f64, f64, f64) -> Id = unsafe { std::mem::transmute(imp) };
            function(class, selector, red, green, blue, alpha)
        }
        None => 0,
    }
}

/// Presents the popover's content controller inside a dismissible modal overlay container.
fn popover_present(this: Id, anchor: Option<Rect>, in_view: Id) {
    popover_teardown(this);
    let content = get_id(this, "contentViewController");
    property_set(this, "visible", 1);
    let host = host_window_for(in_view);
    if host != 0 && content != 0 {
        let bounds = {
            let frame = view_state(host).frame;
            if frame.size.width > 0.0 && frame.size.height > 0.0 {
                Rect::new(0.0, 0.0, frame.size.width, frame.size.height)
            } else {
                screen_rect()
            }
        };
        let backdrop = new_view_named("UIControl", bounds);
        let dim = color_rgba(0.0, 0.0, 0.0, 0.35);
        if dim != 0 {
            runtime::send(backdrop, "setBackgroundColor:", &[dim]);
        }
        runtime::send(
            backdrop,
            "addTarget:action:forControlEvents:",
            &[this, runtime::sel("gamebridgeBackdropTapped:"), TOUCH_UP_INSIDE],
        );
        let requested_w = get_float(this, "size.w", DEFAULT_POPOVER_WIDTH);
        let requested_h = get_float(this, "size.h", DEFAULT_POPOVER_HEIGHT);
        let card_w = (if requested_w > 0.0 {
            requested_w
        } else {
            DEFAULT_POPOVER_WIDTH
        })
        .min((bounds.size.width - POPOVER_MARGIN * 2.0).max(80.0));
        let card_h = (if requested_h > 0.0 {
            requested_h
        } else {
            DEFAULT_POPOVER_HEIGHT
        })
        .min((bounds.size.height - POPOVER_MARGIN * 2.0).max(80.0));
        let (x, y) = match anchor {
            Some(rect) => (
                (rect.origin.x + (rect.size.width - card_w) * 0.5).clamp(
                    POPOVER_MARGIN,
                    (bounds.size.width - card_w - POPOVER_MARGIN).max(POPOVER_MARGIN),
                ),
                (rect.origin.y + rect.size.height + 6.0).clamp(
                    POPOVER_MARGIN,
                    (bounds.size.height - card_h - POPOVER_MARGIN).max(POPOVER_MARGIN),
                ),
            ),
            None => (
                (bounds.size.width - card_w).max(0.0) * 0.5,
                (bounds.size.height - card_h).max(0.0) * 0.5,
            ),
        };
        let card = new_view_named("UIView", Rect::new(x, y, card_w, card_h));
        let surface = color_rgba(0.97, 0.97, 0.98, 1.0);
        if surface != 0 {
            runtime::send(card, "setBackgroundColor:", &[surface]);
        }
        let content_view = runtime::send(content, "view", &[]);
        if content_view != 0 {
            set_frame(content_view, Rect::new(0.0, 0.0, card_w, card_h));
            tell(content, "viewWillAppear:", &[0]);
            runtime::send(card, "addSubview:", &[content_view]);
            tell(content, "viewDidAppear:", &[0]);
        }
        runtime::send(backdrop, "addSubview:", &[card]);
        runtime::send(host, "addSubview:", &[backdrop]);
        property_set_object(this, "popoverBackdrop", backdrop);
    }
    if content != 0 && runtime::responds(content, "gamebridgeAnswerShown") {
        later(move || {
            runtime::send(content, "gamebridgeAnswerShown", &[]);
        });
    }
}

fn popover_teardown(this: Id) {
    let backdrop = get_id(this, "popoverBackdrop");
    if backdrop != 0 {
        let content = get_id(this, "contentViewController");
        if content != 0 {
            tell(content, "viewWillDisappear:", &[0]);
        }
        runtime::send(backdrop, "removeFromSuperview", &[]);
        property_set_object(this, "popoverBackdrop", 0);
        if content != 0 {
            tell(content, "viewDidDisappear:", &[0]);
        }
    }
}

extern "C" fn popover_backdrop_tapped(this: Id, _: Sel, _sender: Id) {
    let delegate = get_id(this, "delegate");
    if let Some(allowed) = tell(delegate, "popoverControllerShouldDismissPopover:", &[this]) {
        if allowed & 0xFF == 0 {
            return;
        }
    }
    popover_teardown(this);
    property_set(this, "visible", 0);
    tell(delegate, "popoverControllerDidDismissPopover:", &[this]);
}

extern "C" fn popover_present_from_rect(this: Id, _: Sel, rect: Rect, view: Id, _arrows: usize, _animated: u8) {
    popover_present(this, Some(rect), view);
}

extern "C" fn popover_present_from_item(this: Id, _: Sel, _item: Id, _arrows: usize, _animated: u8) {
    popover_present(this, None, 0);
}

extern "C" fn popover_dismiss(this: Id, _: Sel, _animated: u8) {
    popover_teardown(this);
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
