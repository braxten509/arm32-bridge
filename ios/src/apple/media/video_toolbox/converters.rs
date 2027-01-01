//! Pixel transfer and rotation sessions, and the settings every small Video Toolbox session keeps.
//!
//! Used by `super::register`, `super::session_properties` and `super::motion`. Uses
//! `super::pictures` and `crate::apple::shared::{held, type_ids}`.
//!
//! Main parts, in order: status codes, `Tool` and its settings, `register`, making and ending,
//! transferring and turning.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::pictures::{self, Picture};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, ALPHA_LAST};
use crate::apple::shared::held::Kind;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

pub(super) const PARAMETER_WRONG: i32 = -12902;
pub(super) const INVALID_SESSION: i32 = -12903;
const PROPERTY_NOT_SUPPORTED: i32 = -12900;
const PIXEL_TRANSFER_FAILED: i32 = -12905;

/// The settings a session holds and whether it has been ended.
#[derive(Default)]
pub(super) struct Settings {
    values: HashMap<String, Id>,
    invalid: bool,
}

/// A session that is nothing but its settings.
#[derive(Default)]
pub(super) struct Tool {
    settings: Mutex<Settings>,
}

impl Tool {
    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn is_invalid(&self) -> bool {
        self.settings().invalid
    }

    pub(super) fn end(&self) {
        self.settings().invalid = true;
    }

    /// A setting's text, or nothing.
    pub(super) fn text(&self, key: &str) -> Option<String> {
        let value = *self.settings().values.get(key)?;
        string::is_string(value).then(|| string::get(value))
    }

    pub(super) fn number(&self, key: &str) -> Option<i64> {
        let value = *self.settings().values.get(key)?;
        collections::is_number(value).then(|| collections::number_as_i64(value))
    }

    pub(super) fn is_on(&self, key: &str) -> bool {
        self.number(key).is_some_and(|value| value != 0)
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        let settings = self.settings.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        for (_, value) in settings.values.drain() {
            counted::release(value);
        }
    }
}

static TRANSFERS: Kind<Tool> = Kind::new("VTPixelTransferSession");
static ROTATIONS: Kind<Tool> = Kind::new("VTPixelRotationSession");
pub(super) static MOTIONS: Kind<Tool> = Kind::new("VTMotionEstimationSession");

fn tool(object: Id) -> Option<&'static Tool> {
    TRANSFERS
        .value(object)
        .or_else(|| ROTATIONS.value(object))
        .or_else(|| MOTIONS.value(object))
}

/// Sets a setting of one of these sessions; `None` when `object` is none of them.
pub(super) fn set_property(object: Id, key: &str, value: Id) -> Option<i32> {
    let tool = tool(object)?;
    if tool.is_invalid() {
        return Some(INVALID_SESSION);
    }
    counted::retain(value);
    let previous = {
        let mut settings = tool.settings();
        if value != 0 {
            settings.values.insert(key.to_string(), value)
        } else {
            settings.values.remove(key)
        }
    };
    if let Some(previous) = previous {
        counted::release(previous);
    }
    Some(0)
}

/// A setting with one reference for the caller; `None` when `object` is none of these sessions.
pub(super) fn copy_property(object: Id, key: &str) -> Option<Result<Id, i32>> {
    let tool = tool(object)?;
    let found = tool.settings().values.get(key).copied();
    Some(found.map(counted::retain).ok_or(PROPERTY_NOT_SUPPORTED))
}

/// Registers the converter functions.
pub(super) fn register(registry: &mut Registry) {
    for kind in [&TRANSFERS, &ROTATIONS, &MOTIONS] {
        kind.define();
    }
    for (name, function) in [
        ("VTPixelTransferSessionCreate", create_transfer as usize),
        ("VTPixelTransferSessionGetTypeID", transfer_type as usize),
        ("VTPixelTransferSessionInvalidate", invalidate as usize),
        ("VTPixelTransferSessionTransferImage", transfer as usize),
        ("VTPixelRotationSessionCreate", create_rotation as usize),
        ("VTPixelRotationSessionGetTypeID", rotation_type as usize),
        ("VTPixelRotationSessionInvalidate", invalidate as usize),
        ("VTPixelRotationSessionRotateImage", rotate as usize),
        (
            "VTCreateCGImageFromCVPixelBuffer",
            create_cg_image_from_pixel_buffer as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn transfer_type() -> usize {
    type_ids::register(TRANSFERS.class())
}

extern "C" fn rotation_type() -> usize {
    type_ids::register(ROTATIONS.class())
}

unsafe fn create(kind: &Kind<Tool>, out: *mut Id) -> i32 {
    if out.is_null() {
        return PARAMETER_WRONG;
    }
    *out = kind.make(Tool::default());
    0
}

unsafe extern "C" fn create_transfer(_allocator: usize, out: *mut Id) -> i32 {
    create(&TRANSFERS, out)
}

unsafe extern "C" fn create_rotation(_allocator: usize, out: *mut Id) -> i32 {
    create(&ROTATIONS, out)
}

extern "C" fn invalidate(session: Id) {
    if let Some(tool) = tool(session) {
        tool.end();
    }
}

/// Fits `source` into a picture of the destination's size as the scaling mode says.
fn fitted(source: &Picture, width: usize, height: usize, mode: &str) -> Picture {
    let across = width as f32 / source.width.max(1) as f32;
    let down = height as f32 / source.height.max(1) as f32;
    let scale = match mode {
        "Letterbox" => across.min(down),
        "Trim" => across.max(down),
        _ => return pictures::resized(source, width, height),
    };
    let scaled_width = ((source.width as f32 * scale).round() as usize).max(1);
    let scaled_height = ((source.height as f32 * scale).round() as usize).max(1);
    let scaled = pictures::resized(source, scaled_width, scaled_height);
    let mut result = Picture::new(width, height);
    for y in 0..height {
        for x in 0..width {
            // Both pictures share their middle.
            let from_x = (x + scaled_width / 2).checked_sub(width / 2);
            let from_y = (y + scaled_height / 2).checked_sub(height / 2);
            let color = match (from_x, from_y) {
                (Some(left), Some(top)) if left < scaled_width && top < scaled_height => scaled.pixel(left, top),
                _ => [0, 0, 0, 255],
            };
            result.set_pixel(x, y, color);
        }
    }
    result
}

extern "C" fn transfer(session: Id, source: Id, destination: Id) -> i32 {
    let Some(tool) = TRANSFERS.value(session).filter(|tool| !tool.is_invalid()) else {
        return INVALID_SESSION;
    };
    let (Some(picture), Some(target)) = (pictures::read(source), pictures::read(destination)) else {
        return PARAMETER_WRONG;
    };
    let mode = tool.text("ScalingMode").unwrap_or_default();
    let result = fitted(&picture, target.width, target.height, &mode);
    if pictures::write(&result, destination) {
        0
    } else {
        PIXEL_TRANSFER_FAILED
    }
}

extern "C" fn rotate(session: Id, source: Id, destination: Id) -> i32 {
    let Some(tool) = ROTATIONS.value(session).filter(|tool| !tool.is_invalid()) else {
        return INVALID_SESSION;
    };
    let Some(picture) = pictures::read(source) else {
        return PARAMETER_WRONG;
    };
    let quarters = match tool.text("Rotation").as_deref() {
        Some("RotationCW90") => 1,
        Some("Rotation180") => 2,
        Some("RotationCCW90") => 3,
        _ => 0,
    };
    let turned = pictures::turned(
        &picture,
        quarters,
        tool.is_on("FlipHorizontalOrientation"),
        tool.is_on("FlipVerticalOrientation"),
    );
    if pictures::write(&turned, destination) {
        0
    } else {
        PIXEL_TRANSFER_FAILED
    }
}

/// Converts a `CVPixelBuffer` to a retained `CGImageRef` (`VTCreateCGImageFromCVPixelBuffer`).
unsafe extern "C" fn create_cg_image_from_pixel_buffer(pixel_buffer: Id, _options: Id, image_out: *mut Id) -> i32 {
    if image_out.is_null() {
        return PARAMETER_WRONG;
    }
    *image_out = 0;
    if pixel_buffer == 0 {
        return PARAMETER_WRONG;
    }
    let Some(picture) = pictures::read(pixel_buffer) else {
        return PIXEL_TRANSFER_FAILED;
    };
    let bitmap = Bitmap {
        width: picture.width,
        height: picture.height,
        bits_per_pixel: 32,
        bytes_per_row: picture.width * 4,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: picture.rgba,
    };
    *image_out = drawing::make_image(bitmap);
    0
}
