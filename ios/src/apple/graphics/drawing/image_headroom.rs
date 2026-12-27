//! How bright a `CGImage`'s content is above ordinary white, and tone mapping it onto a context.
//!
//! Used by `drawing::register`. The contexts here show ordinary white at most, so content that says
//! it goes brighter is drawn as it is, clipped there.
//!
//! Main parts, in order: the values kept for images, their C functions, then the context calls.

use std::collections::HashMap;
use std::sync::Mutex;

use super::context_calls::context_draw_image;
use super::image_objects::{drawable, make_image_shared, set_image_release};
use super::pixel_format::Bitmap;
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// The content headroom and average light level an image was given; 0 means not known.
#[derive(Clone, Copy, Default)]
struct Light {
    headroom: f32,
    average: f32,
}

static LIGHT: Mutex<Option<HashMap<Id, Light>>> = Mutex::new(None);

fn light_of(image: Id) -> Light {
    let table = LIGHT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .as_ref()
        .and_then(|map| map.get(&image))
        .copied()
        .unwrap_or_default()
}

fn forget(image: Id) {
    let mut table = LIGHT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.as_mut().and_then(|map| map.remove(&image));
}

/// A new image of the same pixels that says `light` of itself.
fn copy_with(image: Id, light: Light) -> Id {
    let Some(bitmap) = drawable(image) else { return 0 };
    let copy = make_image_shared(bitmap);
    if copy != 0 {
        LIGHT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(copy, light);
        set_image_release(copy, Box::new(move || forget(copy)));
    }
    copy
}

extern "C" fn get_headroom(image: Id) -> f32 {
    light_of(image).headroom
}

extern "C" fn copy_with_headroom(headroom: f32, image: Id) -> Id {
    // Zero takes the knowledge away; anything else is at least ordinary white.
    if headroom != 0.0 && !(headroom >= 1.0 && headroom.is_finite()) {
        return 0;
    }
    copy_with(
        image,
        Light {
            headroom,
            ..light_of(image)
        },
    )
}

extern "C" fn get_average_light_level(image: Id) -> f32 {
    light_of(image).average
}

extern "C" fn copy_with_average_light_level(image: Id, average: f32) -> Id {
    if !(average >= 0.0 && average.is_finite()) {
        return 0;
    }
    copy_with(
        image,
        Light {
            average,
            ..light_of(image)
        },
    )
}

/// The linear light of each pixel, where ordinary white is 1.
fn lights(bitmap: &Bitmap) -> Vec<f32> {
    let linear = |byte: u8| {
        let part = f32::from(byte) / 255.0;
        if part <= 0.040_45 {
            part / 12.92
        } else {
            ((part + 0.055) / 1.055).powf(2.4)
        }
    };
    let pixels = bitmap.straight_rgba().unwrap_or_default();
    pixels
        .chunks_exact(4)
        .map(|pixel| 0.2126 * linear(pixel[0]) + 0.7152 * linear(pixel[1]) + 0.0722 * linear(pixel[2]))
        .collect()
}

/// `CGImageCalculateContentHeadroom`: 8-bit and deeper integer pictures end at ordinary white.
extern "C" fn calculate_headroom(image: Id) -> f32 {
    drawable(image).map_or(0.0, |_| 1.0)
}

extern "C" fn calculate_average_light_level(image: Id) -> f32 {
    let Some(bitmap) = drawable(image) else { return 0.0 };
    let lights = lights(&bitmap);
    lights.iter().sum::<f32>() / lights.len().max(1) as f32
}

/// `CGContextDrawImageApplyingToneMapping`: nothing here is above white to be mapped down.
extern "C" fn draw_tone_mapped(context: Id, rect: Rect, image: Id, _method: u32, _options: Id) -> bool {
    if context == 0 || drawable(image).is_none() {
        return false;
    }
    context_draw_image(context, rect, image);
    true
}

/// The contexts draw up to ordinary white only, so no other target can be had.
extern "C" fn set_headroom(_context: Id, headroom: f32) -> bool {
    headroom == 1.0
}

extern "C" fn context_headroom(context: Id) -> f32 {
    if context == 0 {
        0.0
    } else {
        1.0
    }
}

pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGImageGetContentHeadroom", get_headroom as usize),
        ("CGImageCreateCopyWithContentHeadroom", copy_with_headroom as usize),
        ("CGImageGetContentAverageLightLevel", get_average_light_level as usize),
        (
            "CGImageCreateCopyWithContentAverageLightLevel",
            copy_with_average_light_level as usize,
        ),
        ("CGImageCalculateContentHeadroom", calculate_headroom as usize),
        (
            "CGImageCalculateContentAverageLightLevel",
            calculate_average_light_level as usize,
        ),
        ("CGContextDrawImageApplyingToneMapping", draw_tone_mapped as usize),
        ("CGContextSetEDRTargetHeadroom", set_headroom as usize),
        ("CGContextGetEDRTargetHeadroom", context_headroom as usize),
    ] {
        registry.function(name, function);
    }
}
