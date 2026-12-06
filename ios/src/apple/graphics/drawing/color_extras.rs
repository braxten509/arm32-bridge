//! Extended Core Graphics color space, color, gradient, and `CFTypeID` C APIs.
//!
//! Used by `drawing::register`, `color_space`, `shapes::context_state`, and `context_extras` to
//! provide CMYK, Lab, calibrated, ICC, named, indexed-table, and pattern color spaces, pattern
//! colors, color comparison/copying, and `CFTypeID` queries for core graphics classes.
//!
//! Uses `super::{color_space, constants, image_objects, pixel_format}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{counted, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: color-space model constants, metadata structs and tables, `register()`,
//! sibling metadata helpers (`register_indexed_palette`, `color_space_component_count`,
//! `convert_space_to_rgba`), and `CGColor*`/`CGColorSpace*`/`CGGradient*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::color_space::{color_rgba, make_color, space_components, space_object, space_of, to_rgba};
use super::constants::{
    KEY_COLOR_SPACE_ADOBE_RGB, KEY_COLOR_SPACE_DISPLAY_RGB, KEY_COLOR_SPACE_GENERIC_CMYK, KEY_COLOR_SPACE_GENERIC_GRAY,
    KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22, KEY_COLOR_SPACE_GENERIC_RGB, KEY_COLOR_SPACE_GENERIC_RGB_LINEAR,
    KEY_COLOR_SPACE_SRGB,
};
use super::image_objects::{classes, wrap};
use super::pixel_format::Space;
use crate::apple::core_data::string;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const MODEL_UNKNOWN: i32 = -1;
const MODEL_MONOCHROME: i32 = 0;
const MODEL_RGB: i32 = 1;
const MODEL_CMYK: i32 = 2;
const MODEL_LAB: i32 = 3;
const MODEL_INDEXED: i32 = 5;
const MODEL_PATTERN: i32 = 6;

const CMYK_COMPONENT_COUNT: usize = 4;
const LAB_COMPONENT_COUNT: usize = 3;
const RGB_COMPONENT_COUNT: usize = 3;
const GRAY_COMPONENT_COUNT: usize = 1;
const DEFAULT_INDEXED_TABLE_COUNT: usize = 256;
const RGB_BYTES_PER_ENTRY: usize = 3;
const COLOR_EQUAL_EPSILON: f64 = 1e-6;
const LAB_LIGHTNESS_SCALE: f64 = 100.0;

#[derive(Clone)]
struct ColorSpaceMeta {
    model: i32,
    components: usize,
    base_space: Id,
    table_count: usize,
    table_bytes: Vec<u8>,
}

#[derive(Clone, Copy)]
struct ColorMeta {
    space: Id,
    pattern: Id,
    ref_count: usize,
}

static COLOR_SPACE_META: Mutex<Option<HashMap<Id, ColorSpaceMeta>>> = Mutex::new(None);
static COLOR_META: Mutex<Option<HashMap<Id, ColorMeta>>> = Mutex::new(None);
static DEVICE_CMYK_SPACE: OnceLock<Id> = OnceLock::new();
static TYPE_IDS: OnceLock<CoreTypeIds> = OnceLock::new();

struct CoreTypeIds {
    color: usize,
    color_space: usize,
    gradient: usize,
    context: usize,
    image: usize,
    path: usize,
    provider: usize,
}

/// Registers extended `CGColor*`, `CGColorSpace*`, `CGGradient*`, and CoreGraphics `GetTypeID` APIs.
pub(super) fn register(registry: &mut Registry) {
    ensure_type_ids();
    for (name, function) in [
        ("CGColorGetTypeID", color_get_type_id as usize),
        ("CGColorRetain", color_retain as usize),
        ("CGColorCreateCopy", color_create_copy as usize),
        ("CGColorCreateCopyWithAlpha", color_create_copy_with_alpha as usize),
        ("CGColorEqualToColor", color_equal_to_color as usize),
        ("CGColorGetColorSpace", color_get_color_space as usize),
        ("CGColorCreateWithPattern", color_create_with_pattern as usize),
        ("CGColorGetPattern", color_get_pattern as usize),
        ("CGColorSpaceGetTypeID", space_get_type_id as usize),
        ("CGColorSpaceRetain", space_retain as usize),
        ("CGColorSpaceCreateDeviceCMYK", space_create_device_cmyk as usize),
        (
            "CGColorSpaceCreateCalibratedGray",
            space_create_calibrated_gray as usize,
        ),
        ("CGColorSpaceCreateCalibratedRGB", space_create_calibrated_rgb as usize),
        ("CGColorSpaceCreateLab", space_create_lab as usize),
        ("CGColorSpaceCreateICCBased", space_create_icc_based as usize),
        (
            "CGColorSpaceCreateWithICCProfile",
            space_create_with_icc_profile as usize,
        ),
        ("CGColorSpaceCreatePattern", space_create_pattern as usize),
        ("CGColorSpaceCreateWithName", space_create_with_name as usize),
        ("CGColorSpaceGetModel", space_get_model as usize),
        ("CGColorSpaceGetBaseColorSpace", space_get_base_color_space as usize),
        ("CGColorSpaceGetColorTableCount", space_get_color_table_count as usize),
        ("CGColorSpaceGetColorTable", space_get_color_table as usize),
        ("CGGradientGetTypeID", gradient_get_type_id as usize),
        ("CGGradientRetain", gradient_retain as usize),
        ("CGContextGetTypeID", context_get_type_id as usize),
        ("CGImageGetTypeID", image_get_type_id as usize),
        ("CGPathGetTypeID", path_get_type_id as usize),
        ("CGDataProviderGetTypeID", data_provider_get_type_id as usize),
    ] {
        registry.function(name, function);
    }
}

/// Records the raw palette entries and base space for an indexed `CGColorSpace`.
pub(super) fn register_indexed_palette(space: Id, base_space: Id, count: usize, bytes: Vec<u8>) {
    COLOR_SPACE_META
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            space,
            ColorSpaceMeta {
                model: MODEL_INDEXED,
                components: GRAY_COMPONENT_COUNT,
                base_space,
                table_count: count,
                table_bytes: bytes,
            },
        );
}

/// Returns the component count (excluding alpha) for any `CGColorSpace`, including extended spaces.
pub(super) fn color_space_component_count(space: Id) -> usize {
    if let Some(meta) = space_meta(space) {
        return meta.components;
    }
    space_components(space_of(space))
}

/// Converts components (plus trailing alpha) in `space` to straight RGBA.
pub(super) fn convert_space_to_rgba(space: Id, values: &[f64]) -> Option<[f64; 4]> {
    if let Some(meta) = space_meta(space) {
        return match meta.model {
            MODEL_CMYK if values.len() > CMYK_COMPONENT_COUNT => {
                Some(cmyk_to_rgba(values[0], values[1], values[2], values[3], values[4]))
            }
            MODEL_LAB if values.len() > LAB_COMPONENT_COUNT => {
                let gray = (values[0] / LAB_LIGHTNESS_SCALE).clamp(0.0, 1.0);
                Some([gray, gray, gray, values[3]])
            }
            MODEL_PATTERN => {
                if meta.base_space != 0 {
                    convert_space_to_rgba(meta.base_space, values)
                } else {
                    Some([0.0, 0.0, 0.0, values.first().copied().unwrap_or(1.0)])
                }
            }
            MODEL_MONOCHROME if values.len() > GRAY_COMPONENT_COUNT => {
                Some([values[0], values[0], values[0], values[1]])
            }
            MODEL_RGB if values.len() > RGB_COMPONENT_COUNT => Some([values[0], values[1], values[2], values[3]]),
            _ => None,
        };
    }
    let built_in = space_of(space);
    if built_in == Space::None {
        return None;
    }
    let needed = space_components(built_in) + 1;
    if values.len() < needed {
        return None;
    }
    Some(to_rgba(built_in, values))
}

/// Converts CMYK + alpha components in `0..=1` into straight RGBA.
pub(super) fn cmyk_to_rgba(cyan: f64, magenta: f64, yellow: f64, black: f64, alpha: f64) -> [f64; 4] {
    let key = 1.0 - black.clamp(0.0, 1.0);
    [
        (1.0 - cyan.clamp(0.0, 1.0)) * key,
        (1.0 - magenta.clamp(0.0, 1.0)) * key,
        (1.0 - yellow.clamp(0.0, 1.0)) * key,
        alpha.clamp(0.0, 1.0),
    ]
}

/// Records the owning `CGColorSpace` for a newly created `CGColor`.
pub(super) fn record_color_space(color: Id, space: Id) {
    if color == 0 || space == 0 {
        return;
    }
    COLOR_META
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            color,
            ColorMeta {
                space,
                pattern: 0,
                ref_count: 1,
            },
        );
}

/// Decrements a `CGColor`'s metadata refcount and releases any retained `CGPattern` at zero.
pub(super) extern "C" fn color_release(color: Id) {
    if color == 0 {
        return;
    }
    let released_pattern = {
        let mut table = COLOR_META.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(map) = table.as_mut() else {
            return;
        };
        match map.get_mut(&color) {
            Some(meta) if meta.ref_count > 1 => {
                meta.ref_count -= 1;
                0
            }
            Some(_) => map.remove(&color).map_or(0, |meta| meta.pattern),
            None => 0,
        }
    };
    if released_pattern != 0 {
        counted::release(released_pattern);
    }
}

fn ensure_type_ids() -> &'static CoreTypeIds {
    TYPE_IDS.get_or_init(|| {
        let graphics_classes = classes();
        CoreTypeIds {
            color: type_ids::register(runtime::class_named("UIColor")),
            color_space: type_ids::register(graphics_classes.space),
            gradient: type_ids::register(graphics_classes.gradient),
            context: type_ids::register(graphics_classes.context),
            image: type_ids::register(graphics_classes.image),
            path: type_ids::register(graphics_classes.path),
            provider: type_ids::register(graphics_classes.provider),
        }
    })
}

fn space_meta(space: Id) -> Option<ColorSpaceMeta> {
    if space == 0 {
        return None;
    }
    COLOR_SPACE_META
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&space).cloned())
}

fn color_meta(color: Id) -> Option<ColorMeta> {
    if color == 0 {
        return None;
    }
    COLOR_META
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&color).copied())
}

fn make_extended_space(backing: Space, meta: ColorSpaceMeta) -> Id {
    let space = wrap(classes().space, backing);
    COLOR_SPACE_META
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(space, meta);
    space
}

extern "C" fn color_get_type_id() -> usize {
    ensure_type_ids().color
}

extern "C" fn space_get_type_id() -> usize {
    ensure_type_ids().color_space
}

extern "C" fn gradient_get_type_id() -> usize {
    ensure_type_ids().gradient
}

extern "C" fn context_get_type_id() -> usize {
    ensure_type_ids().context
}

extern "C" fn image_get_type_id() -> usize {
    ensure_type_ids().image
}

extern "C" fn path_get_type_id() -> usize {
    ensure_type_ids().path
}

extern "C" fn data_provider_get_type_id() -> usize {
    ensure_type_ids().provider
}

extern "C" fn color_retain(color: Id) -> Id {
    if color != 0 {
        if let Some(meta) = COLOR_META
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.get_mut(&color))
        {
            meta.ref_count = meta.ref_count.saturating_add(1);
        }
    }
    color
}

extern "C" fn space_retain(space: Id) -> Id {
    space
}

extern "C" fn gradient_retain(gradient: Id) -> Id {
    gradient
}

extern "C" fn color_create_copy(color: Id) -> Id {
    let Some(rgba) = color_rgba(color) else {
        return 0;
    };
    let copy = make_color(rgba);
    if let Some(mut meta) = color_meta(color) {
        if meta.pattern != 0 {
            counted::retain(meta.pattern);
        }
        meta.ref_count = 1;
        COLOR_META
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(copy, meta);
    }
    copy
}

extern "C" fn color_create_copy_with_alpha(color: Id, alpha: f64) -> Id {
    let Some(mut rgba) = color_rgba(color) else {
        return 0;
    };
    rgba[3] = alpha.clamp(0.0, 1.0);
    let copy = make_color(rgba);
    if let Some(mut meta) = color_meta(color) {
        if meta.pattern != 0 {
            counted::retain(meta.pattern);
        }
        meta.ref_count = 1;
        COLOR_META
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(copy, meta);
    }
    copy
}

extern "C" fn color_equal_to_color(first: Id, second: Id) -> bool {
    if first == second {
        return first != 0;
    }
    let (Some(left), Some(right)) = (color_rgba(first), color_rgba(second)) else {
        return false;
    };
    left.iter()
        .zip(right.iter())
        .all(|(a, b)| (a - b).abs() <= COLOR_EQUAL_EPSILON)
}

extern "C" fn color_get_color_space(color: Id) -> Id {
    if color == 0 {
        return 0;
    }
    color_meta(color).map_or_else(|| space_object(Space::Rgb), |meta| meta.space)
}

extern "C" fn color_create_with_pattern(space: Id, pattern: Id, components: *const f64) -> Id {
    if space == 0 || pattern == 0 {
        return 0;
    }
    let base_space = space_meta(space).map_or(0, |meta| meta.base_space);
    let rgba = if !components.is_null() {
        let count = if base_space != 0 {
            color_space_component_count(base_space) + 1
        } else {
            1
        };
        let values = unsafe { std::slice::from_raw_parts(components, count) };
        convert_space_to_rgba(space, values).unwrap_or([0.0, 0.0, 0.0, 1.0])
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    let color = make_color(rgba);
    counted::retain(pattern);
    COLOR_META
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            color,
            ColorMeta {
                space,
                pattern,
                ref_count: 1,
            },
        );
    color
}

extern "C" fn color_get_pattern(color: Id) -> Id {
    color_meta(color).map_or(0, |meta| meta.pattern)
}

extern "C" fn space_create_device_cmyk() -> Id {
    *DEVICE_CMYK_SPACE.get_or_init(|| {
        make_extended_space(
            Space::Rgb,
            ColorSpaceMeta {
                model: MODEL_CMYK,
                components: CMYK_COMPONENT_COUNT,
                base_space: 0,
                table_count: 0,
                table_bytes: Vec::new(),
            },
        )
    })
}

extern "C" fn space_create_calibrated_gray(white_point: *const f64, _black_point: *const f64, _gamma: f64) -> Id {
    if white_point.is_null() {
        return 0;
    }
    space_object(Space::Gray)
}

extern "C" fn space_create_calibrated_rgb(
    white_point: *const f64,
    _black_point: *const f64,
    _gamma: *const f64,
    _matrix: *const f64,
) -> Id {
    if white_point.is_null() {
        return 0;
    }
    space_object(Space::Rgb)
}

extern "C" fn space_create_lab(white_point: *const f64, _black_point: *const f64, _range: *const f64) -> Id {
    if white_point.is_null() {
        return 0;
    }
    make_extended_space(
        Space::Rgb,
        ColorSpaceMeta {
            model: MODEL_LAB,
            components: LAB_COMPONENT_COUNT,
            base_space: 0,
            table_count: 0,
            table_bytes: Vec::new(),
        },
    )
}

extern "C" fn space_create_icc_based(component_count: usize, _range: *const f64, _profile: Id, alternate: Id) -> Id {
    match component_count {
        GRAY_COMPONENT_COUNT => space_object(Space::Gray),
        RGB_COMPONENT_COUNT => space_object(Space::Rgb),
        CMYK_COMPONENT_COUNT => space_create_device_cmyk(),
        _ if alternate != 0 => alternate,
        _ => 0,
    }
}

extern "C" fn space_create_with_icc_profile(profile_data: Id) -> Id {
    if profile_data == 0 {
        return 0;
    }
    space_object(Space::Rgb)
}

extern "C" fn space_create_pattern(base_space: Id) -> Id {
    let components = if base_space != 0 {
        color_space_component_count(base_space)
    } else {
        0
    };
    make_extended_space(
        Space::Rgb,
        ColorSpaceMeta {
            model: MODEL_PATTERN,
            components,
            base_space,
            table_count: 0,
            table_bytes: Vec::new(),
        },
    )
}

extern "C" fn space_create_with_name(name: Id) -> Id {
    if name == 0 || !string::is_string(name) {
        return 0;
    }
    match string::get(name).as_str() {
        KEY_COLOR_SPACE_SRGB
        | KEY_COLOR_SPACE_GENERIC_RGB
        | KEY_COLOR_SPACE_GENERIC_RGB_LINEAR
        | KEY_COLOR_SPACE_ADOBE_RGB
        | KEY_COLOR_SPACE_DISPLAY_RGB => space_object(Space::Rgb),
        KEY_COLOR_SPACE_GENERIC_GRAY | KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22 => space_object(Space::Gray),
        KEY_COLOR_SPACE_GENERIC_CMYK => space_create_device_cmyk(),
        _ => 0,
    }
}

extern "C" fn space_get_model(space: Id) -> i32 {
    if let Some(meta) = space_meta(space) {
        return meta.model;
    }
    match space_of(space) {
        Space::Gray => MODEL_MONOCHROME,
        Space::Rgb => MODEL_RGB,
        Space::Indexed(_) => MODEL_INDEXED,
        Space::None => MODEL_UNKNOWN,
    }
}

extern "C" fn space_get_base_color_space(space: Id) -> Id {
    if let Some(meta) = space_meta(space) {
        return meta.base_space;
    }
    match space_of(space) {
        Space::Indexed(_) => space_object(Space::Rgb),
        _ => 0,
    }
}

extern "C" fn space_get_color_table_count(space: Id) -> usize {
    if let Some(meta) = space_meta(space) {
        return meta.table_count;
    }
    match space_of(space) {
        Space::Indexed(_) => DEFAULT_INDEXED_TABLE_COUNT,
        _ => 0,
    }
}

extern "C" fn space_get_color_table(space: Id, table: *mut u8) {
    if table.is_null() {
        return;
    }
    if let Some(meta) = space_meta(space) {
        if !meta.table_bytes.is_empty() {
            unsafe { std::ptr::copy_nonoverlapping(meta.table_bytes.as_ptr(), table, meta.table_bytes.len()) };
        }
        return;
    }
    if let Space::Indexed(palette) = space_of(space) {
        for (index, rgb) in palette.iter().enumerate() {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    rgb.as_ptr(),
                    table.add(index * RGB_BYTES_PER_ENTRY),
                    RGB_BYTES_PER_ENTRY,
                )
            };
        }
    }
}
