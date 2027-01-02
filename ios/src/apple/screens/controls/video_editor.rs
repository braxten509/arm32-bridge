//! `UIVideoEditorController`: checks video files and presents a save/cancel video editor overlay.
//!
//! Used by `super::register_late`. Uses `super::{control, fonts, helpers}`, `screens::{traits, views}`,
//! `services::extras`, `core_data::{run_loop, string}`, `graphics::{geometry, layers}`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, file checking, properties, overlay presentation, and
//! save/cancel actions.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::control::TOUCH_UP_INSIDE;
use super::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use super::helpers::{
    colored, copied, frame_of, get_id, new_view_named, tell, text_of, view_class, OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::{allows_cross_shape, key_window, place_upright};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OVERLAY_CLASS: &str = "GameBridgeVideoEditorOverlayView";
const DEFAULT_MAX_DURATION: f64 = 600.0;
/// `UIImagePickerControllerQualityTypeMedium`.
const DEFAULT_QUALITY: isize = 1;
const HEADER_HEIGHT: f64 = 52.0;
const BUTTON_TEXT_SIZE: f64 = 17.0;
const CORNER_RADIUS: f64 = 13.0;
/// `UIViewAutoresizingFlexibleLeftMargin`.
const PIN_RIGHT: usize = 1;
/// `UIViewAutoresizingFlexibleWidth`.
const STRETCH_WIDTH: usize = 2;
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_PARENT: usize = 2 | 16;

const SURFACE_FILL: Shade = ([0.10, 0.10, 0.12, 0.98], [0.08, 0.08, 0.10, 0.98]);
const TINT_COLOR: Shade = ([0.04, 0.518, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);

static EXPORT_SEQUENCE: AtomicUsize = AtomicUsize::new(1);

/// Registers `UIVideoEditorController` and its overlay view.
pub(super) fn register() {
    let controller = define_class(
        "UIVideoEditorController",
        "UINavigationController",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(controller, &[("canEditVideoAtPath:", can_edit_at_path as usize)]);
    methods(
        controller,
        &[
            ("videoPath", video_path as usize),
            ("setVideoPath:", set_video_path as usize),
            ("videoMaximumDuration", video_maximum_duration as usize),
            ("setVideoMaximumDuration:", set_video_maximum_duration as usize),
            ("videoQuality", video_quality as usize),
            ("setVideoQuality:", set_video_quality as usize),
            ("gamebridgeShowOverlay", show_overlay as usize),
            ("gamebridgeHideOverlay", hide_overlay as usize),
        ],
    );
    let overlay = view_class(OVERLAY_CLASS, "UIView");
    methods(
        overlay,
        &[
            ("_videoEditorSave:", save_tapped as usize),
            ("_videoEditorCancel:", cancel_tapped as usize),
        ],
    );
}

// ----- File checking -----

fn is_editable_file(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let file_path = Path::new(path);
    let Ok(metadata) = std::fs::metadata(file_path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return false;
    }
    let extension = file_path
        .extension()
        .and_then(|part| part.to_str())
        .map(|part| part.to_ascii_lowercase());
    if matches!(
        extension.as_deref(),
        Some("mp4") | Some("mov") | Some("m4v") | Some("3gp") | Some("mkv") | Some("avi") | Some("webm")
    ) {
        return true;
    }
    let mut header = [0u8; 12];
    let Ok(mut file) = File::open(file_path) else {
        return false;
    };
    file.read_exact(&mut header).is_ok() && matches!(&header[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide")
}

extern "C" fn can_edit_at_path(_class: Class, _: Sel, path: Id) -> bool {
    is_editable_file(&text_of(path))
}

// ----- Properties -----

extern "C" fn video_path(this: Id, _: Sel) -> Id {
    get_id(this, "videoPath")
}

extern "C" fn set_video_path(this: Id, _: Sel, value: Id) {
    property_set_object(this, "videoPath", copied(value));
}

extern "C" fn video_maximum_duration(this: Id, _: Sel) -> f64 {
    property_get(this, "videoMaximumDuration").map_or(DEFAULT_MAX_DURATION, f64::from_bits)
}

extern "C" fn set_video_maximum_duration(this: Id, _: Sel, value: f64) {
    let valid = if value.is_finite() && value >= 0.0 {
        value
    } else {
        DEFAULT_MAX_DURATION
    };
    property_set(this, "videoMaximumDuration", valid.to_bits());
}

extern "C" fn video_quality(this: Id, _: Sel) -> isize {
    property_get(this, "videoQuality").map_or(DEFAULT_QUALITY, |value| value as isize)
}

extern "C" fn set_video_quality(this: Id, _: Sel, value: isize) {
    property_set(this, "videoQuality", value as u64);
}

// ----- Overlay presentation -----

extern "C" fn show_overlay(this: Id, _: Sel) {
    property_set(this, "videoEditorFinished", 0);
    let path = text_of(get_id(this, "videoPath"));
    let editable = is_editable_file(&path);
    let window = key_window();
    if !editable {
        counted::retain(this);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            fail_controller(this, "The video file could not be opened for editing.");
            counted::release(this);
        })));
        return;
    }
    if window == 0 {
        counted::retain(this);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            cancel_controller(this);
            counted::release(this);
        })));
        return;
    }

    let overlay = new_view_named(OVERLAY_CLASS, Rect::default());
    place_upright(window, overlay);
    let turns = allows_cross_shape();
    if turns {
        runtime::send(overlay, "setAutoresizingMask:", &[FILLS_PARENT]);
        property_set(overlay, "gamebridgeOverlay", 1);
    }
    runtime::send(overlay, "setBackgroundColor:", &[shade_color(SURFACE_FILL)]);
    property_set(overlay, "videoEditorOwner", this as u64);
    let bounds = frame_of(overlay);

    let cancel_button = new_view_named("UIButton", Rect::new(12.0, 4.0, 76.0, HEADER_HEIGHT - 8.0));
    runtime::send(cancel_button, "setTitle:forState:", &[string::hand_out("Cancel"), 0]);
    runtime::send(cancel_button, "setTitleColor:forState:", &[shade_color(TINT_COLOR), 0]);
    runtime::send(
        cancel_button,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_videoEditorCancel:"), TOUCH_UP_INSIDE],
    );
    runtime::send(overlay, "addSubview:", &[cancel_button]);
    counted::release(cancel_button);

    let save_button = new_view_named(
        "UIButton",
        Rect::new(bounds.size.width - 84.0, 4.0, 72.0, HEADER_HEIGHT - 8.0),
    );
    if turns {
        runtime::send(save_button, "setAutoresizingMask:", &[PIN_RIGHT]);
    }
    runtime::send(save_button, "setTitle:forState:", &[string::hand_out("Save"), 0]);
    runtime::send(save_button, "setTitleColor:forState:", &[shade_color(TINT_COLOR), 0]);
    let save_label = runtime::send(save_button, "titleLabel", &[]);
    if save_label != 0 {
        runtime::send(save_label, "setFont:", &[font(BOLD_FONT, BUTTON_TEXT_SIZE)]);
    }
    runtime::send(
        save_button,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_videoEditorSave:"), TOUCH_UP_INSIDE],
    );
    runtime::send(overlay, "addSubview:", &[save_button]);
    counted::release(save_button);

    let file_name = Path::new(&path)
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or("Video");
    let center_card = new_view_named(
        "UIView",
        Rect::new(
            24.0,
            HEADER_HEIGHT + 24.0,
            (bounds.size.width - 48.0).max(120.0),
            (bounds.size.height - HEADER_HEIGHT - 64.0).max(80.0),
        ),
    );
    if turns {
        runtime::send(center_card, "setAutoresizingMask:", &[FILLS_PARENT]);
    }
    runtime::send(center_card, "setBackgroundColor:", &[colored([0.16, 0.16, 0.20, 1.0])]);
    let layer = runtime::send(center_card, "layer", &[]);
    send_struct(layer, "setCornerRadius:", CORNER_RADIUS);

    let label = new_view_named(
        "UILabel",
        Rect::new(16.0, 20.0, (bounds.size.width - 80.0).max(80.0), 40.0),
    );
    if turns {
        runtime::send(label, "setAutoresizingMask:", &[STRETCH_WIDTH]);
    }
    runtime::send(label, "setText:", &[string::hand_out(file_name)]);
    runtime::send(label, "setFont:", &[font(SYSTEM_FONT, BUTTON_TEXT_SIZE)]);
    runtime::send(label, "setTextColor:", &[colored([1.0, 1.0, 1.0, 1.0])]);
    runtime::send(label, "setTextAlignment:", &[1]);
    runtime::send(center_card, "addSubview:", &[label]);
    counted::release(label);
    runtime::send(overlay, "addSubview:", &[center_card]);
    counted::release(center_card);

    runtime::send(window, "addSubview:", &[overlay]);
    property_set_object(this, "videoEditorOverlay", overlay);
    counted::release(overlay);
}

extern "C" fn hide_overlay(this: Id, _: Sel) {
    let overlay = get_id(this, "videoEditorOverlay");
    if overlay != 0 {
        runtime::send(overlay, "removeFromSuperview", &[]);
        property_set_object(this, "videoEditorOverlay", 0);
    }
}

// ----- Save and cancel -----

fn delegate_of(controller: Id) -> Id {
    runtime::send(controller, "delegate", &[])
}

fn export_copy(source: &str) -> Result<String, String> {
    let extension = Path::new(source)
        .extension()
        .and_then(|part| part.to_str())
        .filter(|part| !part.is_empty())
        .unwrap_or("mov");
    let sequence = EXPORT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let output = std::env::temp_dir().join(format!(
        "gamebridge-video-edited-{}-{sequence}.{extension}",
        std::process::id()
    ));
    std::fs::copy(source, &output).map_err(|error| format!("Could not save edited video: {error}"))?;
    Ok(output.to_string_lossy().into_owned())
}

extern "C" fn save_tapped(overlay: Id, _: Sel, _sender: Id) {
    let controller = property_get(overlay, "videoEditorOwner").unwrap_or(0) as Id;
    if controller == 0 || property_get(controller, "videoEditorFinished").unwrap_or(0) != 0 {
        return;
    }
    let source = text_of(get_id(controller, "videoPath"));
    match export_copy(&source) {
        Ok(saved_path) => {
            property_set(controller, "videoEditorFinished", 1);
            counted::retain(controller);
            runtime::send(controller, "dismissViewControllerAnimated:completion:", &[0, 0]);
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                let listener = delegate_of(controller);
                tell(
                    listener,
                    "videoEditorController:didSaveEditedVideoToPath:",
                    &[controller, string::hand_out(&saved_path)],
                );
                counted::release(controller);
            })));
        }
        Err(message) => fail_controller(controller, &message),
    }
}

extern "C" fn cancel_tapped(overlay: Id, _: Sel, _sender: Id) {
    let controller = property_get(overlay, "videoEditorOwner").unwrap_or(0) as Id;
    if controller != 0 {
        cancel_controller(controller);
    }
}

fn cancel_controller(controller: Id) {
    if property_get(controller, "videoEditorFinished").unwrap_or(0) != 0 {
        return;
    }
    property_set(controller, "videoEditorFinished", 1);
    counted::retain(controller);
    runtime::send(controller, "dismissViewControllerAnimated:completion:", &[0, 0]);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        tell(
            delegate_of(controller),
            "videoEditorControllerDidCancel:",
            &[controller],
        );
        counted::release(controller);
    })));
}

fn fail_controller(controller: Id, message: &str) {
    if property_get(controller, "videoEditorFinished").unwrap_or(0) != 0 {
        return;
    }
    property_set(controller, "videoEditorFinished", 1);
    let message = message.to_string();
    counted::retain(controller);
    runtime::send(controller, "dismissViewControllerAnimated:completion:", &[0, 0]);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let problem = counted::autorelease(extras::error("NSCocoaErrorDomain", 260, &message));
        tell(
            delegate_of(controller),
            "videoEditorController:didFailWithError:",
            &[controller, problem],
        );
        counted::release(controller);
    })));
}
