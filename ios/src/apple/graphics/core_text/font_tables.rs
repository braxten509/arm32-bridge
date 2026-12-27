//! CoreText `CTFont` SFNT table access, character sets, features, variations, and `CGFont` bridge.
//!
//! Used by `core_text::register` and `core_text::font` to expose `CTFontCopyTable`,
//! `CTFontCopyAvailableTables`, `CTFontCopyCharacterSet`, `CTFontCopyGraphicsFont`,
//! `CTFontCreateWithGraphicsFont`, variation/feature queries, and default cascade lists.
//!
//! Uses `super::{constants, descriptor, font}`, `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::graphics::geometry`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: encoding and bitmap constants, `register()`, SFNT directory parser, and
//! `CTFont*` C entry points.

use super::constants::{KEY_FONT_FEATURE_SETTINGS, KEY_FONT_NAME, KEY_FONT_VARIATION};
use super::descriptor::make_descriptor_from_pairs;
use super::font::{
    apply_descriptor_to_font, build_font_state, create_font_object, default_font_state, descriptor_for_font_state,
    read_optional_matrix, resolve_font_state, TRAIT_BOLD,
};
use super::font_names::even_digit_settings;
use super::kept_attributes::KeptAttributes;
use super::{graphics_font_state, make_graphics_font, retained_copy};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::plain_name;
use crate::apple::graphics::geometry::{Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const MAC_ROMAN_ENCODING: u32 = 0;
const BMP_BITMAP_BYTES: usize = 8192;
const TTC_SIGNATURE: &[u8; 4] = b"ttcf";
const SFNT_HEADER_BYTES: usize = 12;
const TTC_HEADER_BYTES: usize = 16;
const SFNT_TABLE_COUNT_OFFSET: usize = 4;
const SFNT_RECORD_BYTES: usize = 16;
const SFNT_RECORD_OFFSET_FIELD: usize = 8;
const SFNT_RECORD_LENGTH_FIELD: usize = 12;
const SFNT_INITIAL_TABLE_CAPACITY: usize = 64;

/// Registers the 12 `CTFont` table, character-set, variation, feature, cascade, and `CGFont` APIs.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CTFontCopyCharacterSet", font_copy_character_set as usize),
        ("CTFontGetStringEncoding", font_get_string_encoding as usize),
        ("CTFontCopySupportedLanguages", font_copy_supported_languages as usize),
        ("CTFontCopyVariationAxes", font_copy_variation_axes as usize),
        ("CTFontCopyVariation", font_copy_variation as usize),
        ("CTFontCopyFeatures", font_copy_features as usize),
        ("CTFontCopyFeatureSettings", font_copy_feature_settings as usize),
        ("CTFontCopyGraphicsFont", font_copy_graphics_font as usize),
        ("CTFontCreateWithGraphicsFont", font_create_with_graphics_font as usize),
        ("CTFontCopyAvailableTables", font_copy_available_tables as usize),
        ("CTFontCopyTable", font_copy_table as usize),
        ("CTFontHasTable", font_has_table as usize),
        (
            "CTFontCopyDefaultCascadeListForLanguages",
            font_copy_default_cascade_list as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

pub(super) extern "C" fn font_copy_character_set(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let mut bitmap = vec![0u8; BMP_BITMAP_BYTES];
    if let Some(loaded) = state.loaded {
        if let Some(cmap) = loaded.face.tables().cmap {
            for subtable in cmap.subtables {
                if subtable.is_unicode() {
                    subtable.codepoints(|codepoint| {
                        if codepoint < 0x1_0000 {
                            let byte_index = (codepoint >> 3) as usize;
                            bitmap[byte_index] |= 1u8 << (codepoint & 7);
                        }
                    });
                }
            }
        }
    } else {
        for codepoint in 0x20u32..0x7Fu32 {
            bitmap[(codepoint >> 3) as usize] |= 1u8 << (codepoint & 7);
        }
    }
    let bitmap_data = data::make(&bitmap);
    let set = runtime::send(
        runtime::class_named("NSCharacterSet"),
        "characterSetWithBitmapRepresentation:",
        &[bitmap_data],
    );
    retained_copy(set)
}

pub(super) extern "C" fn font_copy_supported_languages(_font: Id) -> Id {
    retained_copy(collections::array_from(&[string::hand_out("en")]))
}

pub(super) extern "C" fn font_copy_variation(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    state
        .extra_attributes
        .iter()
        .find(|(key, _)| key == KEY_FONT_VARIATION)
        .map_or(0, |(_, value)| retained_copy(*value))
}

pub(super) extern "C" fn font_copy_features(_font: Id) -> Id {
    retained_copy(collections::array_from(&[]))
}

pub(super) extern "C" fn font_copy_feature_settings(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    state
        .extra_attributes
        .iter()
        .find(|(key, _)| key == KEY_FONT_FEATURE_SETTINGS)
        .map_or_else(
            || match state.has_even_digits() {
                true => retained_copy(even_digit_settings()),
                false => retained_copy(collections::array_from(&[])),
            },
            |(_, value)| retained_copy(*value),
        )
}

pub(super) extern "C" fn font_copy_default_cascade_list(font: Id, _languages: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let fallback_name = if state.traits & TRAIT_BOLD != 0 {
        "Helvetica-Bold"
    } else {
        "Helvetica"
    };
    let descriptor = make_descriptor_from_pairs(&[(string::hand_out(KEY_FONT_NAME), string::hand_out(fallback_name))]);
    let array = collections::array_from(&[descriptor]);
    counted::release(descriptor);
    retained_copy(array)
}

pub(crate) fn sfnt_tables(bytes: &[u8]) -> Vec<(u32, usize, usize)> {
    if bytes.len() < SFNT_HEADER_BYTES {
        return Vec::new();
    }
    let font_offset = if bytes.starts_with(TTC_SIGNATURE) {
        if bytes.len() < TTC_HEADER_BYTES {
            return Vec::new();
        }
        u32::from_be_bytes([
            bytes[SFNT_HEADER_BYTES],
            bytes[SFNT_HEADER_BYTES + 1],
            bytes[SFNT_HEADER_BYTES + 2],
            bytes[SFNT_HEADER_BYTES + 3],
        ]) as usize
    } else {
        0
    };
    if font_offset + SFNT_HEADER_BYTES > bytes.len() {
        return Vec::new();
    }
    let table_count = u16::from_be_bytes([
        bytes[font_offset + SFNT_TABLE_COUNT_OFFSET],
        bytes[font_offset + SFNT_TABLE_COUNT_OFFSET + 1],
    ]) as usize;
    let directory_start = font_offset + SFNT_HEADER_BYTES;
    let mut tables = Vec::with_capacity(table_count.min(SFNT_INITIAL_TABLE_CAPACITY));
    for i in 0..table_count {
        let entry = directory_start + i * SFNT_RECORD_BYTES;
        if entry + SFNT_RECORD_BYTES > bytes.len() {
            break;
        }
        let tag = u32::from_be_bytes([bytes[entry], bytes[entry + 1], bytes[entry + 2], bytes[entry + 3]]);
        let offset_index = entry + SFNT_RECORD_OFFSET_FIELD;
        let offset = u32::from_be_bytes([
            bytes[offset_index],
            bytes[offset_index + 1],
            bytes[offset_index + 2],
            bytes[offset_index + 3],
        ]) as usize;
        let length_index = entry + SFNT_RECORD_LENGTH_FIELD;
        let length = u32::from_be_bytes([
            bytes[length_index],
            bytes[length_index + 1],
            bytes[length_index + 2],
            bytes[length_index + 3],
        ]) as usize;
        if offset.checked_add(length).is_some_and(|end| end <= bytes.len()) {
            tables.push((tag, offset, length));
        }
    }
    tables
}

extern "C" fn font_get_string_encoding(_font: Id) -> u32 {
    MAC_ROMAN_ENCODING
}

extern "C" fn font_copy_variation_axes(_font: Id) -> Id {
    retained_copy(collections::array_from(&[]))
}

extern "C" fn font_copy_graphics_font(font: Id, out_attributes: *mut Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    if !out_attributes.is_null() {
        unsafe { *out_attributes = descriptor_for_font_state(&state) };
    }
    make_graphics_font(plain_name(&state.name).to_string(), state.loaded)
}

extern "C" fn font_create_with_graphics_font(
    graphics_font: Id,
    size: f64,
    matrix: *const Transform,
    attributes: Id,
) -> Id {
    let (name, loaded) = graphics_font_state(graphics_font)
        .map(|entry| (entry.name.clone(), entry.loaded))
        .unwrap_or_else(|| ("Helvetica".to_string(), None));
    let matrix = read_optional_matrix(matrix, IDENTITY);
    let mut state = build_font_state(&name, size, matrix, loaded, KeptAttributes::default());
    if attributes != 0 {
        let updated = apply_descriptor_to_font(&state, attributes);
        state.extra_attributes = updated.extra_attributes;
        if size <= 0.0 {
            state.size = updated.size;
        }
    }
    create_font_object(state)
}

extern "C" fn font_copy_available_tables(font: Id, _options: u32) -> Id {
    let Some(state) = resolve_font_state(font) else {
        return retained_copy(collections::array_from(&[]));
    };
    let Some(loaded) = state.loaded else {
        return retained_copy(collections::array_from(&[]));
    };
    let items: Vec<Id> = sfnt_tables(loaded.bytes)
        .into_iter()
        .map(|(tag, _, _)| tag as usize)
        .collect();
    let array = collections::array_from_raw(&items);
    retained_copy(array)
}

extern "C" fn font_has_table(font: Id, table_tag: u32, _options: u32) -> u8 {
    let Some(state) = resolve_font_state(font) else {
        return 0;
    };
    let Some(loaded) = state.loaded else {
        return 0;
    };
    u8::from(sfnt_tables(loaded.bytes).iter().any(|&(tag, _, _)| tag == table_tag))
}

extern "C" fn font_copy_table(font: Id, table_tag: u32, _options: u32) -> Id {
    let Some(state) = resolve_font_state(font) else {
        return 0;
    };
    let Some(loaded) = state.loaded else {
        return 0;
    };
    let Some((_, offset, length)) = sfnt_tables(loaded.bytes)
        .into_iter()
        .find(|&(tag, _, _)| tag == table_tag)
    else {
        return 0;
    };
    let created = data::make(&loaded.bytes[offset..offset + length]);
    counted::retain(created);
    created
}
