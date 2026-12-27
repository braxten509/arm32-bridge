//! CoreML `MLFeatureValue`, `MLSequence`, feature/batch providers, and `MLState`.
//!
//! Used by `super::{engine, inference, model, register}`. Uses `super::multi_array`,
//! `super::ML_ERROR_DOMAIN`, `core_data::{collections, string}`, `graphics::drawing`,
//! `media::core_video`, `services::extras`, `shared::{counted, object, properties, type_ids}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: feature type constants, `register`, engine conversion helpers,
//! `MLSequence` and `MLFeatureValue` handlers, and providers/`MLState`.

use super::multi_array::{self, make_multi_array_f32, read_multi_array_f32};
pub(super) use super::providers::make_dictionary_provider;
use super::ML_ERROR_DOMAIN;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{decode, image_bitmap};
use crate::apple::media::core_video::{self, PixelBuffer, FORMAT_BGRA};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) use multi_array::{
    FEATURE_TYPE_DICTIONARY, FEATURE_TYPE_DOUBLE, FEATURE_TYPE_IMAGE, FEATURE_TYPE_INT64, FEATURE_TYPE_INVALID,
    FEATURE_TYPE_MULTI_ARRAY, FEATURE_TYPE_SEQUENCE, FEATURE_TYPE_STRING,
};

/// Registers `MLMultiArray`, `MLSequence`, `MLFeatureValue`, providers, and `MLState`.
pub(super) fn register() {
    multi_array::register_multi_array();
    register_sequence();
    register_feature_value();
    super::providers::register_providers_and_state();
}

fn register_sequence() {
    let class = define_class("MLSequence", "NSObject", 8);
    class_methods(
        class,
        &[
            ("emptySequenceWithType:", sequence_empty as usize),
            ("sequenceWithInt64Array:", sequence_int64 as usize),
            ("sequenceWithStringArray:", sequence_string as usize),
        ],
    );
    methods(
        class,
        &[
            ("type", sequence_type as usize),
            ("int64Values", sequence_int64_values as usize),
            ("stringValues", sequence_string_values as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn register_feature_value() {
    let class = define_class("MLFeatureValue", "NSObject", 8);
    class_methods(
        class,
        &[
            ("featureValueWithInt64:", feature_with_int64 as usize),
            ("featureValueWithDouble:", feature_with_double as usize),
            ("featureValueWithString:", feature_with_string as usize),
            ("featureValueWithMultiArray:", feature_with_multi_array as usize),
            ("featureValueWithPixelBuffer:", feature_with_pixel_buffer as usize),
            ("featureValueWithSequence:", feature_with_sequence as usize),
            ("featureValueWithDictionary:error:", feature_with_dictionary as usize),
            ("undefinedFeatureValueWithType:", feature_undefined as usize),
            (
                "featureValueWithCGImage:pixelsWide:pixelsHigh:pixelFormatType:options:error:",
                feature_with_cgimage_size as usize,
            ),
            (
                "featureValueWithCGImage:orientation:pixelsWide:pixelsHigh:pixelFormatType:options:error:",
                feature_with_cgimage_orient_size as usize,
            ),
            (
                "featureValueWithCGImage:constraint:options:error:",
                feature_with_cgimage_constraint as usize,
            ),
            (
                "featureValueWithCGImage:orientation:constraint:options:error:",
                feature_with_cgimage_orient_constraint as usize,
            ),
            (
                "featureValueWithImageAtURL:pixelsWide:pixelsHigh:pixelFormatType:options:error:",
                feature_with_url_size as usize,
            ),
            (
                "featureValueWithImageAtURL:orientation:pixelsWide:pixelsHigh:pixelFormatType:options:error:",
                feature_with_url_orient_size as usize,
            ),
            (
                "featureValueWithImageAtURL:constraint:options:error:",
                feature_with_url_constraint as usize,
            ),
            (
                "featureValueWithImageAtURL:orientation:constraint:options:error:",
                feature_with_url_orient_constraint as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("type", feature_type as usize),
            ("isUndefined", feature_is_undefined as usize),
            ("int64Value", feature_int64_value as usize),
            ("doubleValue", feature_double_value as usize),
            ("stringValue", feature_string_value as usize),
            ("multiArrayValue", feature_multi_array_value as usize),
            ("dictionaryValue", feature_dictionary_value as usize),
            ("imageBufferValue", feature_image_buffer_value as usize),
            ("sequenceValue", feature_sequence_value as usize),
            ("isEqualToFeatureValue:", feature_is_equal as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

pub(super) fn read_feature_as_floats(feature: Id) -> Vec<f32> {
    if feature == 0 {
        return Vec::new();
    }
    let kind = property_get(feature, "type").unwrap_or(0) as isize;
    match kind {
        FEATURE_TYPE_INT64 => vec![property_get(feature, "int64Value").unwrap_or(0) as i64 as f32],
        FEATURE_TYPE_DOUBLE => vec![property_get(feature, "doubleValue").map_or(0.0, f64::from_bits) as f32],
        FEATURE_TYPE_MULTI_ARRAY => {
            let multi = property_get(feature, "multiArrayValue").unwrap_or(0) as Id;
            read_multi_array_f32(multi).map_or_else(Vec::new, |(_, values)| values)
        }
        FEATURE_TYPE_IMAGE => {
            let pixel_buffer = property_get(feature, "imageBufferValue").unwrap_or(0) as Id;
            if let Some(buffer) = core_video::buffer_of(pixel_buffer) {
                let guard = buffer.lock().unwrap();
                let plane = guard.planes[0];
                let raw = guard.bytes();
                let mut out = Vec::with_capacity(guard.width * guard.height * 3);
                for y in 0..guard.height {
                    let row_start = plane.offset + y * plane.stride;
                    for x in 0..guard.width {
                        let offset = row_start + x * 4;
                        if offset + 2 < raw.len() {
                            out.push(raw[offset + 2] as f32 / 255.0);
                            out.push(raw[offset + 1] as f32 / 255.0);
                            out.push(raw[offset] as f32 / 255.0);
                        }
                    }
                }
                out
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

pub(super) fn make_feature_multi_array(shape: &[usize], values: &[f32]) -> Id {
    let array = make_multi_array_f32(shape, values);
    feature_with_multi_array(runtime::class_named("MLFeatureValue"), 0, array)
}

pub(super) fn make_feature_double(number: f64) -> Id {
    feature_with_double(runtime::class_named("MLFeatureValue"), 0, number)
}

pub(super) fn make_feature_string(text: &str) -> Id {
    let text_object = counted::autorelease(string::make(text));
    feature_with_string(runtime::class_named("MLFeatureValue"), 0, text_object)
}

pub(super) fn make_feature_probabilities(pairs: &[(String, f64)]) -> Id {
    let entries: Vec<(Id, Id)> = pairs
        .iter()
        .map(|(label, score)| {
            (
                counted::autorelease(string::make(label)),
                counted::autorelease(collections::number_float(*score)),
            )
        })
        .collect();
    let dictionary = counted::autorelease(collections::dictionary_from(&entries));
    feature_with_dictionary(
        runtime::class_named("MLFeatureValue"),
        0,
        dictionary,
        std::ptr::null_mut(),
    )
}

// ----- MLSequence & MLFeatureValue -----

extern "C" fn sequence_empty(class: Class, _: Sel, kind: isize) -> Id {
    let instance = counted::autorelease(runtime::alloc_instance(class));
    property_set(instance, "type", kind as u64);
    property_set_object(
        instance,
        "int64Values",
        counted::autorelease(collections::array_from(&[])),
    );
    property_set_object(
        instance,
        "stringValues",
        counted::autorelease(collections::array_from(&[])),
    );
    instance
}

extern "C" fn sequence_int64(class: Class, _: Sel, values: Id) -> Id {
    let instance = sequence_empty(class, 0, FEATURE_TYPE_INT64);
    property_set_object(instance, "int64Values", values);
    instance
}

extern "C" fn sequence_string(class: Class, _: Sel, values: Id) -> Id {
    let instance = sequence_empty(class, 0, FEATURE_TYPE_STRING);
    property_set_object(instance, "stringValues", values);
    instance
}

extern "C" fn sequence_type(this: Id, _: Sel) -> isize {
    property_get(this, "type").unwrap_or(0) as isize
}
extern "C" fn sequence_int64_values(this: Id, _: Sel) -> Id {
    property_get(this, "int64Values").unwrap_or(0) as Id
}
extern "C" fn sequence_string_values(this: Id, _: Sel) -> Id {
    property_get(this, "stringValues").unwrap_or(0) as Id
}

fn new_feature(class: Class, kind: isize) -> Id {
    let instance = counted::autorelease(runtime::alloc_instance(class));
    property_set(instance, "type", kind as u64);
    property_set(instance, "isUndefined", 0);
    instance
}

extern "C" fn feature_with_int64(class: Class, _: Sel, number: i64) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_INT64);
    property_set(instance, "int64Value", number as u64);
    instance
}

pub(super) extern "C" fn feature_with_double(class: Class, _: Sel, number: f64) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_DOUBLE);
    property_set(instance, "doubleValue", number.to_bits());
    instance
}

pub(super) extern "C" fn feature_with_string(class: Class, _: Sel, text: Id) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_STRING);
    property_set_object(instance, "stringValue", text);
    instance
}

pub(super) extern "C" fn feature_with_multi_array(class: Class, _: Sel, array: Id) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_MULTI_ARRAY);
    property_set_object(instance, "multiArrayValue", array);
    instance
}

extern "C" fn feature_with_pixel_buffer(class: Class, _: Sel, buffer: Id) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_IMAGE);
    property_set_object(instance, "imageBufferValue", buffer);
    instance
}

extern "C" fn feature_with_sequence(class: Class, _: Sel, sequence: Id) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_SEQUENCE);
    property_set_object(instance, "sequenceValue", sequence);
    instance
}

extern "C" fn feature_with_dictionary(class: Class, _: Sel, dictionary: Id, _error_out: *mut Id) -> Id {
    let instance = new_feature(class, FEATURE_TYPE_DICTIONARY);
    property_set_object(instance, "dictionaryValue", dictionary);
    instance
}

extern "C" fn feature_undefined(class: Class, _: Sel, kind: isize) -> Id {
    let instance = new_feature(class, kind);
    property_set(instance, "isUndefined", 1);
    instance
}

fn pixel_buffer_from_rgba(
    source: &[u8],
    source_w: usize,
    source_h: usize,
    source_stride: usize,
    target_w: usize,
    target_h: usize,
) -> Id {
    let width = target_w.max(1);
    let height = target_h.max(1);
    let Some(mut buffer) = PixelBuffer::new(FORMAT_BGRA, width, height) else {
        return 0;
    };
    let plane = buffer.planes[0];
    let dest_bytes = buffer.bytes_mut();
    for y in 0..height {
        let sy = (y * source_h / height).min(source_h.saturating_sub(1));
        for x in 0..width {
            let sx = (x * source_w / width).min(source_w.saturating_sub(1));
            let source_offset = sy * source_stride + sx * 4;
            let dest_offset = plane.offset + y * plane.stride + x * 4;
            if source_offset + 3 < source.len() && dest_offset + 3 < dest_bytes.len() {
                dest_bytes[dest_offset] = source[source_offset + 2];
                dest_bytes[dest_offset + 1] = source[source_offset + 1];
                dest_bytes[dest_offset + 2] = source[source_offset];
                dest_bytes[dest_offset + 3] = source[source_offset + 3];
            }
        }
    }
    counted::autorelease(core_video::make_buffer(buffer))
}

extern "C" fn feature_with_cgimage_size(
    class: Class,
    _: Sel,
    cg_image: Id,
    wide: isize,
    high: isize,
    _format: u32,
    _options: Id,
    error_out: *mut Id,
) -> Id {
    let Some(bitmap) = image_bitmap(cg_image) else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 1, "Invalid CGImage"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    let buffer = pixel_buffer_from_rgba(
        &bitmap.data,
        bitmap.width,
        bitmap.height,
        bitmap.bytes_per_row,
        wide.max(1) as usize,
        high.max(1) as usize,
    );
    feature_with_pixel_buffer(class, 0, buffer)
}

extern "C" fn feature_with_cgimage_orient_size(
    class: Class,
    _: Sel,
    cg_image: Id,
    _orientation: u32,
    wide: isize,
    high: isize,
    format: u32,
    options: Id,
    error_out: *mut Id,
) -> Id {
    feature_with_cgimage_size(class, 0, cg_image, wide, high, format, options, error_out)
}

extern "C" fn feature_with_cgimage_constraint(
    class: Class,
    _: Sel,
    cg_image: Id,
    constraint: Id,
    options: Id,
    error_out: *mut Id,
) -> Id {
    let wide = if constraint != 0 {
        property_get(constraint, "pixelsWide").unwrap_or(224) as isize
    } else {
        224
    };
    let high = if constraint != 0 {
        property_get(constraint, "pixelsHigh").unwrap_or(224) as isize
    } else {
        224
    };
    feature_with_cgimage_size(class, 0, cg_image, wide, high, FORMAT_BGRA, options, error_out)
}

extern "C" fn feature_with_cgimage_orient_constraint(
    class: Class,
    _: Sel,
    cg_image: Id,
    _orientation: u32,
    constraint: Id,
    options: Id,
    error_out: *mut Id,
) -> Id {
    feature_with_cgimage_constraint(class, 0, cg_image, constraint, options, error_out)
}

extern "C" fn feature_with_url_size(
    class: Class,
    _: Sel,
    url: Id,
    wide: isize,
    high: isize,
    _format: u32,
    _options: Id,
    error_out: *mut Id,
) -> Id {
    let path = if url != 0 {
        string::get(runtime::send(url, "path", &[]))
    } else {
        String::new()
    };
    let Ok(raw) = std::fs::read(&path) else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 1, "Could not read image URL"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    let Some((bitmap, _)) = decode(&raw) else {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, 1, "Could not decode image URL"));
            unsafe { *error_out = error };
        }
        return 0;
    };
    let buffer = pixel_buffer_from_rgba(
        &bitmap.data,
        bitmap.width,
        bitmap.height,
        bitmap.bytes_per_row,
        wide.max(1) as usize,
        high.max(1) as usize,
    );
    feature_with_pixel_buffer(class, 0, buffer)
}

extern "C" fn feature_with_url_orient_size(
    class: Class,
    _: Sel,
    url: Id,
    _orientation: u32,
    wide: isize,
    high: isize,
    format: u32,
    options: Id,
    error_out: *mut Id,
) -> Id {
    feature_with_url_size(class, 0, url, wide, high, format, options, error_out)
}

extern "C" fn feature_with_url_constraint(
    class: Class,
    _: Sel,
    url: Id,
    constraint: Id,
    options: Id,
    error_out: *mut Id,
) -> Id {
    let wide = if constraint != 0 {
        property_get(constraint, "pixelsWide").unwrap_or(224) as isize
    } else {
        224
    };
    let high = if constraint != 0 {
        property_get(constraint, "pixelsHigh").unwrap_or(224) as isize
    } else {
        224
    };
    feature_with_url_size(class, 0, url, wide, high, FORMAT_BGRA, options, error_out)
}

extern "C" fn feature_with_url_orient_constraint(
    class: Class,
    _: Sel,
    url: Id,
    _orientation: u32,
    constraint: Id,
    options: Id,
    error_out: *mut Id,
) -> Id {
    feature_with_url_constraint(class, 0, url, constraint, options, error_out)
}

extern "C" fn feature_type(this: Id, _: Sel) -> isize {
    property_get(this, "type").unwrap_or(FEATURE_TYPE_INVALID as u64) as isize
}
extern "C" fn feature_is_undefined(this: Id, _: Sel) -> bool {
    property_get(this, "isUndefined").unwrap_or(0) != 0
}
extern "C" fn feature_int64_value(this: Id, _: Sel) -> i64 {
    property_get(this, "int64Value").unwrap_or(0) as i64
}
extern "C" fn feature_double_value(this: Id, _: Sel) -> f64 {
    property_get(this, "doubleValue").map_or(0.0, f64::from_bits)
}
extern "C" fn feature_string_value(this: Id, _: Sel) -> Id {
    property_get(this, "stringValue").unwrap_or(0) as Id
}
extern "C" fn feature_multi_array_value(this: Id, _: Sel) -> Id {
    property_get(this, "multiArrayValue").unwrap_or(0) as Id
}
extern "C" fn feature_dictionary_value(this: Id, _: Sel) -> Id {
    property_get(this, "dictionaryValue").unwrap_or(0) as Id
}
extern "C" fn feature_image_buffer_value(this: Id, _: Sel) -> Id {
    property_get(this, "imageBufferValue").unwrap_or(0) as Id
}
extern "C" fn feature_sequence_value(this: Id, _: Sel) -> Id {
    property_get(this, "sequenceValue").unwrap_or(0) as Id
}

extern "C" fn feature_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 {
        return false;
    }
    let kind = feature_type(this, 0);
    if kind != feature_type(other, 0) || feature_is_undefined(this, 0) != feature_is_undefined(other, 0) {
        return false;
    }
    match kind {
        FEATURE_TYPE_INT64 => feature_int64_value(this, 0) == feature_int64_value(other, 0),
        FEATURE_TYPE_DOUBLE => feature_double_value(this, 0) == feature_double_value(other, 0),
        FEATURE_TYPE_STRING => {
            string::get(feature_string_value(this, 0)) == string::get(feature_string_value(other, 0))
        }
        _ => false,
    }
}
