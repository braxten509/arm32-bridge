//! Additional Core Graphics HDR headroom, color conversion, conic gradient, and provider APIs.
//!
//! Used by `super::register`. Implements `CGColorConversionInfo*`, content-headroom creators for
//! colors, gradients, shadings, and images, `CGContextDrawConicGradient`, tone-mapping helpers,
//! `CGImageGetByteOrderInfo` / `CGImageGetPixelFormatInfo`, `CGDataProviderGetInfo`, and
//! `CGErrorSetCallback`.
//!
//! Uses `super::{color_space, context_calls, image_objects, pixel_format, shading_layer}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object, properties, type_ids}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: constants and global tables, `register`, color conversion functions,
//! headroom color/gradient/shading/image functions, conic gradient and context tone-mapping, and
//! error callback / provider helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::canvas_state::Blend;
use super::color_data;
use super::color_space::{space_of, to_rgba, Gradient};
use super::context_calls::locked;
use super::image_objects::{classes, drawable, image_get_bitmap_info, make_image_shared, state};
use super::pixel_format::{layout, premultiply, scaled, Space, ORDER_MASK};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{self, Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

const HEADROOM_KEY: &str = "cgContentHeadroom";
const PIXEL_FORMAT_MASK: u32 = 0x000F_0000;
const DEFAULT_HDR_HEADROOM: f32 = 1.0;

const HDR_STRING_CONSTANTS: &[(&str, &str)] = &[
    ("kCGAdaptiveMaximumBitDepth", "kCGAdaptiveMaximumBitDepth"),
    ("kCGContentAverageLightLevel", "kCGContentAverageLightLevel"),
    ("kCGContentAverageLightLevelNits", "kCGContentAverageLightLevelNits"),
    ("kCGDynamicRangeConstrained", "kCGDynamicRangeConstrained"),
    ("kCGDynamicRangeHigh", "kCGDynamicRangeHigh"),
    ("kCGDynamicRangeStandard", "kCGDynamicRangeStandard"),
    ("kCGPreferredDynamicRange", "kCGPreferredDynamicRange"),
];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ToneMappingInfo {
    method: u32,
    options: Id,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ColorDataFormat {
    version: u32,
    colorspace_info: Id,
    bitmap_info: u32,
    bits_per_component: usize,
    bytes_per_row: usize,
    intent: i32,
    decode: *const f64,
}

static ERROR_CALLBACK: AtomicUsize = AtomicUsize::new(0);

crate::apple_system::libc::variadic!(cg_conversion_from_list, 4, cg_conversion_from_list_impl);

fn context_tone_mapping() -> &'static Mutex<HashMap<Id, ToneMappingInfo>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ToneMappingInfo>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_context_tone_mapping(object: Id) {
    let removed = context_tone_mapping()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(info) = removed {
        counted::release(info.options);
    }
}

/// Registers the additional Core Graphics HDR, conversion, conic gradient, and metadata symbols.
pub(super) fn register(registry: &mut Registry) {
    crate::apple_objects::runtime::on_object_finished(forget_context_tone_mapping);
    color_data::conversion_class();
    for &(name, value) in HDR_STRING_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
    registry.data("kCGDefaultHDRImageContentHeadroom", leak(DEFAULT_HDR_HEADROOM));

    for (name, function) in [
        ("CGColorConversionInfoGetTypeID", conversion_info_type_id as usize),
        (
            "CGColorConversionInfoCreateForToneMapping",
            conversion_info_tone_mapping as usize,
        ),
        ("CGColorConversionInfoCreateFromList", cg_conversion_from_list as usize),
        (
            "CGColorConversionInfoCreateFromListWithArguments",
            conversion_info_from_list_args as usize,
        ),
        ("CGConvertColorDataWithFormat", convert_color_data as usize),
        ("CGColorCreateWithContentHeadroom", color_create_with_headroom as usize),
        ("CGColorGetContentHeadroom", color_get_headroom as usize),
        (
            "CGColorSpaceCreateWithColorSyncProfile",
            color_space_from_profile as usize,
        ),
        ("CGContextDrawConicGradient", context_draw_conic_gradient as usize),
        ("CGContextGetContentToneMappingInfo", context_get_tone_mapping as usize),
        ("CGContextSetContentToneMappingInfo", context_set_tone_mapping as usize),
        (
            "CGContextSynchronizeAttributes",
            context_synchronize_attributes as usize,
        ),
        ("CGDataProviderGetInfo", data_provider_get_info as usize),
        (
            "CGEXRToneMappingGammaGetDefaultOptions",
            exr_gamma_default_options as usize,
        ),
        ("CGErrorSetCallback", error_set_callback as usize),
        (
            "CGGradientCreateWithContentHeadroom",
            gradient_create_with_headroom as usize,
        ),
        ("CGGradientGetContentHeadroom", gradient_get_headroom as usize),
        (
            "CGImageContainsImageSpecificToneMappingMetadata",
            image_has_tone_metadata as usize,
        ),
        (
            "CGImageCreateCopyWithCalculatedHDRStats",
            image_copy_with_hdr_stats as usize,
        ),
        ("CGImageCreateWithContentHeadroom", image_create_with_headroom as usize),
        ("CGImageGetByteOrderInfo", image_get_byte_order as usize),
        ("CGImageGetPixelFormatInfo", image_get_pixel_format as usize),
        ("CGImageShouldToneMap", image_should_tone_map as usize),
        (
            "CGShadingCreateAxialWithContentHeadroom",
            shading_axial_headroom as usize,
        ),
        (
            "CGShadingCreateRadialWithContentHeadroom",
            shading_radial_headroom as usize,
        ),
        ("CGShadingGetContentHeadroom", shading_get_headroom as usize),
    ] {
        registry.function(name, function);
    }
}

fn store_headroom(object: Id, headroom: f32) {
    if object != 0 && headroom.is_finite() && headroom >= 0.0 {
        property_set(object, HEADROOM_KEY, (headroom as f64).to_bits());
    }
}

fn read_headroom(object: Id, fallback: f32) -> f32 {
    if object == 0 {
        return 0.0;
    }
    property_get(object, HEADROOM_KEY).map_or(fallback, |bits| f64::from_bits(bits) as f32)
}

// ----- CGColorConversionInfo & Format Conversion -----

extern "C" fn conversion_info_type_id() -> usize {
    color_data::conversion_class().1
}

extern "C" fn conversion_info_tone_mapping(
    from_space: Id,
    _source_headroom: f32,
    to_space: Id,
    _target_headroom: f32,
    _method: u32,
    _options: Id,
    _error_out: *mut Id,
) -> Id {
    color_data::conversion_create(from_space, to_space)
}

#[no_mangle]
extern "C" fn cg_conversion_from_list_impl(
    _options: Id,
    first_space: Id,
    _transform: i32,
    _intent: i32,
    arguments: *const u64,
) -> Id {
    if first_space == 0 {
        return 0;
    }
    let mut last_space = first_space;
    if !arguments.is_null() {
        for step in 0..16 {
            let next_space = unsafe { *arguments.add(step * 3) } as Id;
            if next_space == 0 {
                break;
            }
            last_space = next_space;
        }
    }
    color_data::conversion_create(first_space, last_space)
}

extern "C" fn conversion_info_from_list_args(
    options: Id,
    first_space: Id,
    transform: i32,
    intent: i32,
    arguments: *const u64,
) -> Id {
    cg_conversion_from_list_impl(options, first_space, transform, intent, arguments)
}

fn resolve_data_space(info: Id) -> Space {
    if info == 0 {
        return Space::Rgb;
    }
    let direct = space_of(info);
    if direct != Space::None {
        return direct;
    }
    let resolved = color_data::from_list(info);
    let mapped = space_of(resolved);
    if mapped != Space::None {
        mapped
    } else {
        Space::Rgb
    }
}

fn format_bits_per_pixel(space: Space, format: &ColorDataFormat) -> usize {
    let bpc = if format.bits_per_component == 0 {
        8
    } else {
        format.bits_per_component
    };
    let alpha_mode = format.bitmap_info & 0x1F;
    let has_extra = alpha_mode != 0;
    let channels = super::color_space::space_components(space) + usize::from(has_extra);
    channels.max(1) * bpc
}

extern "C" fn convert_color_data(
    width: usize,
    height: usize,
    destination: *mut u8,
    destination_format: ColorDataFormat,
    source: *const u8,
    source_format: ColorDataFormat,
    _options: Id,
) -> bool {
    if destination.is_null() || source.is_null() || width == 0 || height == 0 {
        return false;
    }
    let source_space = resolve_data_space(source_format.colorspace_info);
    let destination_space = resolve_data_space(destination_format.colorspace_info);
    let source_bpc = if source_format.bits_per_component == 0 {
        8
    } else {
        source_format.bits_per_component
    };
    let destination_bpc = if destination_format.bits_per_component == 0 {
        8
    } else {
        destination_format.bits_per_component
    };
    let source_bpp = format_bits_per_pixel(source_space, &source_format);
    let destination_bpp = format_bits_per_pixel(destination_space, &destination_format);
    let (Some(read), Some(write)) = (
        layout(source_space, source_bpc, source_bpp, source_format.bitmap_info),
        layout(
            destination_space,
            destination_bpc,
            destination_bpp,
            destination_format.bitmap_info,
        ),
    ) else {
        return false;
    };
    let Some(source_row_bytes) = width.checked_mul(read.bytes) else {
        return false;
    };
    let Some(destination_row_bytes) = width.checked_mul(write.bytes) else {
        return false;
    };
    let source_stride = if source_format.bytes_per_row > 0 {
        if source_format.bytes_per_row < source_row_bytes {
            return false;
        }
        source_format.bytes_per_row
    } else {
        source_row_bytes
    };
    let destination_stride = if destination_format.bytes_per_row > 0 {
        if destination_format.bytes_per_row < destination_row_bytes {
            return false;
        }
        destination_format.bytes_per_row
    } else {
        destination_row_bytes
    };
    let Some(source_extent) = (height - 1)
        .checked_mul(source_stride)
        .and_then(|value| value.checked_add(source_row_bytes))
    else {
        return false;
    };
    let Some(destination_extent) = (height - 1)
        .checked_mul(destination_stride)
        .and_then(|value| value.checked_add(destination_row_bytes))
    else {
        return false;
    };
    if source_extent > isize::MAX as usize || destination_extent > isize::MAX as usize {
        return false;
    }
    for row in 0..height {
        let source_row_offset = row * source_stride;
        let destination_row_offset = row * destination_stride;
        for column in 0..width {
            let color = unsafe {
                let at = source.add(source_row_offset + column * read.bytes);
                read.read(std::slice::from_raw_parts(at, read.bytes))
            };
            unsafe {
                let at = destination.add(destination_row_offset + column * write.bytes);
                write.write(std::slice::from_raw_parts_mut(at, write.bytes), color);
            }
        }
    }
    true
}

// ----- Headroom Color / Space / Gradient / Shading / Image -----

extern "C" fn color_create_with_headroom(headroom: f32, space: Id, components: *const f64) -> Id {
    if components.is_null() {
        return 0;
    }
    let model = space_of(space);
    let count = super::color_space::space_components(model);
    let slice = unsafe { std::slice::from_raw_parts(components, count) };
    let color = super::color_space::make_color(to_rgba(model, slice));
    store_headroom(color, headroom);
    color
}

extern "C" fn color_get_headroom(color: Id) -> f32 {
    read_headroom(color, 1.0)
}

extern "C" fn color_space_from_profile(profile: Id, _options: Id) -> Id {
    let loaded = color_data::from_profile(profile);
    if loaded != 0 {
        loaded
    } else {
        super::color_space::space_create_rgb()
    }
}

extern "C" fn gradient_create_with_headroom(
    headroom: f32,
    space: Id,
    components: *const f64,
    locations: *const f64,
    count: usize,
) -> Id {
    let gradient = super::color_space::gradient_create_with_color_components(space, components, locations, count);
    store_headroom(gradient, headroom);
    gradient
}

extern "C" fn gradient_get_headroom(gradient: Id) -> f32 {
    read_headroom(gradient, 1.0)
}

extern "C" fn shading_axial_headroom(
    headroom: f32,
    space: Id,
    start: Point,
    end: Point,
    function: Id,
    extend_start: bool,
    extend_end: bool,
) -> Id {
    let shading = super::shading_layer::shading_create_axial(space, start, end, function, extend_start, extend_end);
    store_headroom(shading, headroom);
    shading
}

extern "C" fn shading_radial_headroom(
    headroom: f32,
    space: Id,
    start: Point,
    start_radius: f64,
    end: Point,
    end_radius: f64,
    function: Id,
    extend_start: bool,
    extend_end: bool,
) -> Id {
    let shading = super::shading_layer::shading_create_radial(
        space,
        start,
        start_radius,
        end,
        end_radius,
        function,
        extend_start,
        extend_end,
    );
    store_headroom(shading, headroom);
    shading
}

extern "C" fn shading_get_headroom(shading: Id) -> f32 {
    read_headroom(shading, 1.0)
}

extern "C" fn image_create_with_headroom(
    headroom: f32,
    width: usize,
    height: usize,
    bits_per_component: usize,
    bits_per_pixel: usize,
    bytes_per_row: usize,
    space: Id,
    bitmap_info: u32,
    provider: Id,
    decode: *const f64,
    should_interpolate: bool,
    intent: i32,
) -> Id {
    let image = super::shapes::image_create(
        width,
        height,
        bits_per_component,
        bits_per_pixel,
        bytes_per_row,
        space,
        bitmap_info,
        provider,
        decode,
        should_interpolate,
        intent,
    );
    store_headroom(image, headroom);
    image
}

extern "C" fn image_copy_with_hdr_stats(image: Id) -> Id {
    let Some(bitmap) = drawable(image) else {
        return 0;
    };
    let copy = make_image_shared(bitmap);
    store_headroom(copy, 1.0);
    copy
}

extern "C" fn image_has_tone_metadata(_image: Id) -> bool {
    false
}

extern "C" fn image_should_tone_map(image: Id) -> bool {
    read_headroom(image, 1.0) > 1.0
}

extern "C" fn image_get_byte_order(image: Id) -> u32 {
    image_get_bitmap_info(image) & ORDER_MASK
}

extern "C" fn image_get_pixel_format(image: Id) -> u32 {
    image_get_bitmap_info(image) & PIXEL_FORMAT_MASK
}

// ----- Conic Gradient, Tone Mapping, Error Callback, Provider -----

extern "C" fn context_draw_conic_gradient(context: Id, gradient: Id, center: Point, angle: f64) {
    let Some(color_gradient) = state::<Gradient>(gradient, classes().gradient) else {
        return;
    };
    if let Some(mut target) = locked(context) {
        let width = target.width;
        let height = target.height;
        let (center_x, center_y) = geometry::apply(target.state.ctm, center.x, center.y);
        let tau = std::f64::consts::TAU;
        for row in 0..height {
            for column in 0..width {
                let delta_x = column as f64 + 0.5 - center_x;
                let delta_y = row as f64 + 0.5 - center_y;
                let raw = delta_y.atan2(delta_x) - angle;
                let fraction = raw.rem_euclid(tau) / tau;
                let rgba = color_gradient.at(fraction);
                let premul = scaled(premultiply(rgba), target.state.alpha as f32);
                target.blend(column, row, premul, 1.0, &Blend::Over);
            }
        }
    }
}

extern "C" fn context_get_tone_mapping(context: Id) -> ToneMappingInfo {
    context_tone_mapping()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)
        .copied()
        .unwrap_or_default()
}

extern "C" fn context_set_tone_mapping(context: Id, info: ToneMappingInfo) {
    if context == 0 {
        return;
    }
    counted::keep(info.options);
    let previous = context_tone_mapping()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(context, info);
    if let Some(old) = previous {
        counted::release(old.options);
    }
}

extern "C" fn context_synchronize_attributes(_context: Id) {}

extern "C" fn data_provider_get_info(provider: Id) -> usize {
    property_get(provider, "cgDataProviderInfo").unwrap_or(0) as usize
}

extern "C" fn exr_gamma_default_options() -> Id {
    collections::dictionary_from(&[
        (
            string::make("kCGEXRToneMappingGammaDefog"),
            collections::number_float(0.0),
        ),
        (
            string::make("kCGEXRToneMappingGammaExposure"),
            collections::number_float(0.0),
        ),
        (
            string::make("kCGEXRToneMappingGammaKneeLow"),
            collections::number_float(0.0),
        ),
        (
            string::make("kCGEXRToneMappingGammaKneeHigh"),
            collections::number_float(5.0),
        ),
    ])
}

extern "C" fn error_set_callback(callback: usize) {
    ERROR_CALLBACK.store(callback, Ordering::Relaxed);
}

#[allow(dead_code)]
fn rect_placeholder() -> Rect {
    Rect::new(0.0, 0.0, 0.0, 0.0)
}

/// Draws laid-out text lines directly into a specific `CGContext` at `origin`.
pub(crate) fn draw_lines_in(context: Id, lines: &[super::text::Line], origin: (f64, f64)) {
    if let Some(mut surface) = super::context_calls::canvas("-[NSTextLineFragment drawAtPoint:inContext:]", context) {
        let before = std::mem::replace(&mut surface.state.fill, [0.0, 0.0, 0.0, 1.0]);
        surface.draw_letters(lines, origin, None);
        surface.state.fill = before;
    }
}
