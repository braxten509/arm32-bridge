//! Named color spaces, their variants, and colors made straight in one of them.
//!
//! Used by `super::register` and `super::color_extras` (`named_space`). Uses
//! `super::{color_space, color_extras, constants, image_objects}`,
//! `crate::apple::core_data::string`, and `crate::loader::symbols`.
//!
//! Main parts, in order: the table of names, `register`, spaces by name, and the C functions.
//! Spaces whose numbers differ from sRGB get their conversions from `color_models`.

use std::collections::HashMap;
use std::sync::Mutex;

use super::color_extras::{record_color_space, record_numbers};
use super::color_models::named_model;
use super::color_space::{make_color, space_object, space_of};
use super::constants::{
    KEY_COLOR_SPACE_ADOBE_RGB, KEY_COLOR_SPACE_GENERIC_GRAY, KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22,
    KEY_COLOR_SPACE_GENERIC_RGB, KEY_COLOR_SPACE_SRGB,
};
use super::image_objects::{classes, wrap};
use super::pixel_format::Space;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const DEVICE_RGB: &str = "kCGColorSpaceDeviceRGB";
const DEVICE_GRAY: &str = "kCGColorSpaceDeviceGray";
const PREFIX: &str = "kCGColorSpace";
const EXTENDED: &str = "Extended";
const LINEAR: &str = "Linear";
/// Spaces that show more colors than sRGB, besides the extended ones.
const WIDE: [&str; 11] = [
    KEY_COLOR_SPACE_ADOBE_RGB,
    "kCGColorSpaceACESCGLinear",
    "kCGColorSpaceDCIP3",
    "kCGColorSpaceDisplayP3",
    "kCGColorSpaceDisplayP3_HLG",
    "kCGColorSpaceDisplayP3_PQ",
    "kCGColorSpaceITUR_2020",
    "kCGColorSpaceITUR_2100_HLG",
    "kCGColorSpaceITUR_2100_PQ",
    "kCGColorSpaceLinearDisplayP3",
    "kCGColorSpaceROMMRGB",
];

/// The one object of every name asked for, kept for good.
static SPACES: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// Registers the named-space and named-color functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGColorCreateSRGB", color_srgb as usize),
        ("CGColorCreateGenericRGB", color_generic_rgb as usize),
        ("CGColorCreateGenericGray", color_generic_gray as usize),
        ("CGColorCreateGenericGrayGamma2_2", color_generic_gray_gamma as usize),
        ("CGColorSpaceGetName", space_name as usize),
        ("CGColorSpaceCopyName", space_name as usize),
        ("CGColorSpaceCreateExtended", space_extended as usize),
        ("CGColorSpaceCreateLinearized", space_linear as usize),
        ("CGColorSpaceCreateExtendedLinearized", space_extended_linear as usize),
        ("CGColorSpaceCreateCopyWithStandardRange", space_standard_range as usize),
        ("CGColorSpaceIsWideGamutRGB", space_is_wide as usize),
        ("CGColorSpaceSupportsOutput", space_supports_output as usize),
        ("CGColorSpaceUsesExtendedRange", space_uses_extended_range as usize),
        ("CGColorSpaceIsHDR", space_is_bright as usize),
        ("CGColorSpaceIsHLGBased", space_is_hybrid_log as usize),
        ("CGColorSpaceIsPQBased", space_is_quantized as usize),
        ("CGColorSpaceUsesITUR_2100TF", space_is_bright as usize),
        ("CGColorSpaceCopyBaseColorSpace", space_itself as usize),
        ("CGColorCreateCopyByMatchingToColorSpace", color_matched as usize),
    ] {
        registry.function(name, function);
    }
}

/// The RGB or gray space called `name`; 0 for a name that isn't one of Core Graphics' own.
pub(super) fn named_space(name: &str) -> Id {
    if !name.starts_with(PREFIX) {
        return 0;
    }
    match name {
        DEVICE_RGB => return space_object(Space::Rgb),
        DEVICE_GRAY => return space_object(Space::Gray),
        _ => {}
    }
    let mut spaces = SPACES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *spaces
        .get_or_insert_with(HashMap::new)
        .entry(name.to_string())
        .or_insert_with(|| match named_model(name) {
            // The one object of a converted space, which its pictures hand back too.
            Some(model) => space_object(Space::Managed(model)),
            None => {
                let kind = if name.contains("Gray") { Space::Gray } else { Space::Rgb };
                wrap(classes().space, kind)
            }
        })
}

/// The name of a color space that Core Graphics names; none for any other object.
pub(crate) fn name_of(space: Id) -> Option<String> {
    if space == 0 {
        return None;
    }
    if space == space_object(Space::Rgb) {
        return Some(DEVICE_RGB.into());
    }
    if space == space_object(Space::Gray) {
        return Some(DEVICE_GRAY.into());
    }
    let spaces = SPACES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (name, _) = spaces.as_ref()?.iter().find(|(_, &known)| known == space)?;
    Some(name.clone())
}

fn named_color(name: &str, rgba: [f64; 4]) -> Id {
    let color = make_color(rgba);
    record_color_space(color, named_space(name));
    color
}

extern "C" fn color_srgb(red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    named_color(KEY_COLOR_SPACE_SRGB, [red, green, blue, alpha])
}

extern "C" fn color_generic_rgb(red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    named_color(KEY_COLOR_SPACE_GENERIC_RGB, [red, green, blue, alpha])
}

extern "C" fn color_generic_gray(gray: f64, alpha: f64) -> Id {
    named_color(KEY_COLOR_SPACE_GENERIC_GRAY, [gray, gray, gray, alpha])
}

extern "C" fn color_generic_gray_gamma(gray: f64, alpha: f64) -> Id {
    named_color(KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22, [gray, gray, gray, alpha])
}

fn srgb_to_linear(signal: f64) -> f64 {
    let size = signal.abs();
    let linear = if size <= 0.04045 {
        size / 12.92
    } else {
        ((size + 0.055) / 1.055).powf(2.4)
    };
    linear.copysign(signal)
}

/// The same color told in the numbers of another space.
extern "C" fn color_matched(space: Id, _intent: i32, color: Id, _options: Id) -> Id {
    let Some(mut rgba) = super::color_space::color_rgba(color) else {
        return 0;
    };
    let target = space_of(space);
    let mut numbers = None;
    match target {
        // Convert linear sRGB light via ICC D50 luminance and the target gray gamma curve.
        Space::Gray => {
            let light = [
                srgb_to_linear(rgba[0]),
                srgb_to_linear(rgba[1]),
                srgb_to_linear(rgba[2]),
            ];
            let luminance = (0.2225045 * light[0] + 0.7168786 * light[1] + 0.0606169 * light[2]).clamp(0.0, 1.0);
            let gamma = match name_of(space).as_deref() {
                Some(KEY_COLOR_SPACE_GENERIC_GRAY) => 1.8,
                _ => 2.2,
            };
            let bright = luminance.powf(1.0 / gamma);
            rgba = [bright, bright, bright, rgba[3]];
        }
        Space::Managed(model) => {
            let own = model.encode_srgb([rgba[0], rgba[1], rgba[2]]);
            let [red, green, blue] = model.to_srgb(&own[..model.components()]);
            rgba = [red, green, blue, rgba[3]];
            let mut listed = own[..model.components()].to_vec();
            listed.push(rgba[3]);
            numbers = Some(listed);
        }
        _ => {}
    }
    let copy = make_color(rgba);
    record_color_space(copy, space);
    if let Some(numbers) = numbers {
        record_numbers(copy, &numbers);
    }
    copy
}

extern "C" fn space_name(space: Id) -> Id {
    name_of(space).map_or(0, |name| string::make(&name))
}

/// The variant of `space` whose name has or lacks the two words; the space itself if it has no name.
fn variant(space: Id, extended: bool, linear: bool) -> Id {
    let Some(name) = name_of(space) else {
        return space;
    };
    let plain = match name.as_str() {
        DEVICE_RGB => "SRGB".to_string(),
        DEVICE_GRAY | KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22 => "Gray".to_string(),
        other => other[PREFIX.len()..].replace(EXTENDED, "").replace(LINEAR, ""),
    };
    if plain == "Gray" && !extended && !linear {
        return named_space(KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22);
    }
    let words = [(extended, EXTENDED), (linear, LINEAR)];
    let start: String = words.iter().filter(|(on, _)| *on).map(|(_, word)| *word).collect();
    named_space(&format!("{PREFIX}{start}{plain}"))
}

fn has(space: Id, word: &str) -> bool {
    name_of(space).is_some_and(|name| name.contains(word))
}

extern "C" fn space_extended(space: Id) -> Id {
    variant(space, true, has(space, LINEAR))
}

extern "C" fn space_linear(space: Id) -> Id {
    variant(space, has(space, EXTENDED), true)
}

extern "C" fn space_extended_linear(space: Id) -> Id {
    variant(space, true, true)
}

extern "C" fn space_standard_range(space: Id) -> Id {
    if has(space, EXTENDED) {
        variant(space, false, has(space, LINEAR))
    } else {
        space
    }
}

extern "C" fn space_itself(space: Id) -> Id {
    space
}

extern "C" fn space_is_wide(space: Id) -> bool {
    name_of(space).is_some_and(|name| {
        let extended_color = name.contains(EXTENDED) && !name.contains("Gray");
        extended_color || WIDE.contains(&name.as_str())
    })
}

extern "C" fn space_supports_output(space: Id) -> bool {
    space != 0
}

extern "C" fn space_uses_extended_range(space: Id) -> bool {
    has(space, EXTENDED)
}

extern "C" fn space_is_hybrid_log(space: Id) -> bool {
    has(space, "HLG")
}

extern "C" fn space_is_quantized(space: Id) -> bool {
    has(space, "_PQ")
}

extern "C" fn space_is_bright(space: Id) -> bool {
    space_is_hybrid_log(space) || space_is_quantized(space)
}
