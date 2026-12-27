//! Core Graphics `CGFont` creation, SFNT table access, metrics, glyph lookups, and subsets.
//!
//! Used by `drawing::register` and `context_extras` to expose all 29 `CGFont*` C functions over
//! the same reference-counted `CGFont` class shared with `core_text`.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::graphics::core_text`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::counted`, `super::{shapes, text}`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: fallback metric constants, `register()`, shared font-face lookup helper,
//! and all 29 `CGFont*` C entry points.

use ttf_parser::GlyphId;

use super::shapes::provider_bytes;
use super::text::{
    load_face_from_bytes, loaded_face_named, stand_in_shape, system_loaded_face, weight_of, LetterShape, LoadedFace,
    REGULAR,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::core_text::{
    ensure_graphics_font_class, graphics_font_state, make_graphics_font, postscript_name_to_character, sfnt_tables,
    GraphicsFontState,
};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const DEFAULT_UNITS_PER_EM: i32 = 1000;
const DEFAULT_ASCENT: i32 = 800;
const DEFAULT_DESCENT: i32 = -200;
const DEFAULT_CAP_HEIGHT: i32 = 700;
const DEFAULT_X_HEIGHT: i32 = 500;
const DEFAULT_GLYPH_ADVANCE: i32 = 600;
const DEFAULT_VERTICAL_STEM: f64 = 80.0;
const NAME_ID_FULL_NAME: u16 = 4;
const NAME_ID_POSTSCRIPT_NAME: u16 = 6;
const NAME_ID_FAMILY_NAME: u16 = 1;
const POSTSCRIPT_ENCODING_SLOTS: usize = 256;
const HEX_RADIX: u32 = 16;

/// Registers all 29 `CGFont*` C functions in the symbol registry.
pub(super) fn register(registry: &mut Registry) {
    ensure_graphics_font_class();
    for (name, function) in [
        ("CGFontGetTypeID", font_get_type_id as usize),
        ("CGFontRetain", font_retain as usize),
        ("CGFontRelease", font_release as usize),
        ("CGFontCreateWithDataProvider", font_create_with_data_provider as usize),
        ("CGFontCreateWithFontName", font_create_with_font_name as usize),
        (
            "CGFontCreateCopyWithVariations",
            font_create_copy_with_variations as usize,
        ),
        ("CGFontGetNumberOfGlyphs", font_get_number_of_glyphs as usize),
        ("CGFontGetUnitsPerEm", font_get_units_per_em as usize),
        ("CGFontCopyPostScriptName", font_copy_postscript_name as usize),
        ("CGFontCopyFullName", font_copy_full_name as usize),
        ("CGFontGetAscent", font_get_ascent as usize),
        ("CGFontGetDescent", font_get_descent as usize),
        ("CGFontGetLeading", font_get_leading as usize),
        ("CGFontGetCapHeight", font_get_cap_height as usize),
        ("CGFontGetXHeight", font_get_x_height as usize),
        ("CGFontGetFontBBox", font_get_font_bbox as usize),
        ("CGFontGetItalicAngle", font_get_italic_angle as usize),
        ("CGFontGetStemV", font_get_vertical_stem as usize),
        ("CGFontCopyVariationAxes", font_copy_variation_axes as usize),
        ("CGFontCopyVariations", font_copy_variations as usize),
        ("CGFontGetGlyphAdvances", font_get_glyph_advances as usize),
        ("CGFontGetGlyphBBoxes", font_get_glyph_bboxes as usize),
        ("CGFontGetGlyphWithGlyphName", font_get_glyph_with_glyph_name as usize),
        ("CGFontCopyGlyphNameForGlyph", font_copy_glyph_name_for_glyph as usize),
        (
            "CGFontCanCreatePostScriptSubset",
            font_can_create_postscript_subset as usize,
        ),
        ("CGFontCreatePostScriptSubset", font_create_postscript_subset as usize),
        (
            "CGFontCreatePostScriptEncoding",
            font_create_postscript_encoding as usize,
        ),
        ("CGFontCopyTableTags", font_copy_table_tags as usize),
        ("CGFontCopyTableForTag", font_copy_table_for_tag as usize),
    ] {
        registry.function(name, function);
    }
}

/// Resolves a `CGFontRef` to its underlying `LoadedFace`, falling back to the system font.
pub(super) fn font_loaded_face(font: Id) -> Option<LoadedFace> {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .or_else(|| system_loaded_face(REGULAR))
}

/// How the letters of this `CGFontRef` are reshaped, when its face stands in for the named font.
pub(super) fn font_shape(font: Id) -> LetterShape {
    graphics_font_state(font).map_or(LetterShape::PLAIN, shape_of)
}

fn shape_of(state: &GraphicsFontState) -> LetterShape {
    let loaded = state.loaded;
    loaded.map_or(LetterShape::PLAIN, |loaded| stand_in_shape(&state.name, loaded))
}

/// A length across in font units, as wide as the letters are drawn.
fn across(units: i32, shape: LetterShape) -> f64 {
    f64::from(units) * shape.stretch
}

/// Creates a `CGFontRef` by PostScript or family name (used by `CGContextSelectFont`).
pub(super) fn create_graphics_font_named(name: &str) -> Id {
    let loaded = loaded_face_named(name).or_else(|| system_loaded_face(weight_of(name)));
    let resolved_name = if name.is_empty() {
        "Helvetica".to_string()
    } else {
        name.to_string()
    };
    make_graphics_font(resolved_name, loaded)
}

fn retained(object: Id) -> Id {
    if object != 0 {
        counted::retain(object);
    }
    object
}

fn face_name_for_id(loaded: LoadedFace, name_id: u16) -> Option<String> {
    loaded
        .face
        .names()
        .into_iter()
        .find(|record| record.name_id == name_id)
        .and_then(|record| record.to_string())
        .filter(|text| !text.is_empty())
}

fn glyph_for_char_in_face(loaded: Option<LoadedFace>, character: char) -> u16 {
    if let Some(face_info) = loaded {
        face_info.face.glyph_index(character).map_or(0, |glyph| glyph.0)
    } else if character.is_control() {
        0
    } else {
        (character as u32).min(u16::MAX as u32) as u16
    }
}

extern "C" fn font_get_type_id() -> usize {
    ensure_graphics_font_class().1
}

extern "C" fn font_retain(font: Id) -> Id {
    counted::retain(font)
}

extern "C" fn font_release(font: Id) {
    counted::release(font);
}

extern "C" fn font_create_with_data_provider(provider: Id) -> Id {
    let Some(bytes) = provider_bytes(provider) else {
        return 0;
    };
    let Some(loaded) = load_face_from_bytes(&bytes) else {
        return 0;
    };
    let name = face_name_for_id(loaded, NAME_ID_POSTSCRIPT_NAME)
        .or_else(|| face_name_for_id(loaded, NAME_ID_FULL_NAME))
        .or_else(|| face_name_for_id(loaded, NAME_ID_FAMILY_NAME))
        .unwrap_or_else(|| "CustomFont".to_string());
    make_graphics_font(name, Some(loaded))
}

extern "C" fn font_create_with_font_name(name: Id) -> Id {
    if name == 0 || !string::is_string(name) {
        return 0;
    }
    let requested = string::get(name);
    if requested.is_empty() {
        return 0;
    }
    create_graphics_font_named(&requested)
}

extern "C" fn font_create_copy_with_variations(font: Id, _variations: Id) -> Id {
    let Some(state) = graphics_font_state(font) else {
        return 0;
    };
    make_graphics_font(state.name.clone(), state.loaded)
}

extern "C" fn font_get_number_of_glyphs(font: Id) -> usize {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(0, |loaded| usize::from(loaded.face.number_of_glyphs()))
}

extern "C" fn font_get_units_per_em(font: Id) -> i32 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(DEFAULT_UNITS_PER_EM, |loaded| i32::from(loaded.face.units_per_em()))
}

extern "C" fn font_copy_postscript_name(font: Id) -> Id {
    let Some(state) = graphics_font_state(font) else {
        return 0;
    };
    let name = state
        .loaded
        .and_then(|loaded| face_name_for_id(loaded, NAME_ID_POSTSCRIPT_NAME))
        .unwrap_or_else(|| state.name.clone());
    retained(string::make(&name))
}

extern "C" fn font_copy_full_name(font: Id) -> Id {
    let Some(state) = graphics_font_state(font) else {
        return 0;
    };
    let name = state
        .loaded
        .and_then(|loaded| face_name_for_id(loaded, NAME_ID_FULL_NAME))
        .unwrap_or_else(|| state.name.clone());
    retained(string::make(&name))
}

extern "C" fn font_get_ascent(font: Id) -> i32 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(DEFAULT_ASCENT, |loaded| i32::from(loaded.face.ascender()))
}

extern "C" fn font_get_descent(font: Id) -> i32 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(DEFAULT_DESCENT, |loaded| i32::from(loaded.face.descender()))
}

extern "C" fn font_get_leading(font: Id) -> i32 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(0, |loaded| i32::from(loaded.face.line_gap()))
}

extern "C" fn font_get_cap_height(font: Id) -> i32 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .and_then(|loaded| loaded.face.capital_height().map(i32::from))
        .unwrap_or(DEFAULT_CAP_HEIGHT)
}

extern "C" fn font_get_x_height(font: Id) -> i32 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .and_then(|loaded| loaded.face.x_height().map(i32::from))
        .unwrap_or(DEFAULT_X_HEIGHT)
}

extern "C" fn font_get_font_bbox(font: Id) -> Rect {
    let Some(loaded) = graphics_font_state(font).and_then(|state| state.loaded) else {
        return Rect::new(
            0.0,
            f64::from(DEFAULT_DESCENT),
            f64::from(DEFAULT_UNITS_PER_EM),
            f64::from(DEFAULT_ASCENT - DEFAULT_DESCENT),
        );
    };
    let bbox = loaded.face.global_bounding_box();
    Rect::new(
        f64::from(bbox.x_min),
        f64::from(bbox.y_min),
        f64::from(i32::from(bbox.x_max) - i32::from(bbox.x_min)),
        f64::from(i32::from(bbox.y_max) - i32::from(bbox.y_min)),
    )
}

extern "C" fn font_get_italic_angle(font: Id) -> f64 {
    graphics_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(0.0, |loaded| f64::from(loaded.face.italic_angle()))
}

extern "C" fn font_get_vertical_stem(_font: Id) -> f64 {
    DEFAULT_VERTICAL_STEM
}

extern "C" fn font_copy_variation_axes(_font: Id) -> Id {
    retained(collections::array_from(&[]))
}

extern "C" fn font_copy_variations(_font: Id) -> Id {
    retained(collections::dictionary_from(&[]))
}

extern "C" fn font_get_glyph_advances(font: Id, glyphs: *const u16, count: usize, advances: *mut i32) -> bool {
    if count == 0 {
        return true;
    }
    if glyphs.is_null() || advances.is_null() {
        return false;
    }
    let Some(state) = graphics_font_state(font) else {
        return false;
    };
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count) };
    let out_slice = unsafe { std::slice::from_raw_parts_mut(advances, count) };
    let shape = shape_of(state);
    for (index, &glyph) in glyph_slice.iter().enumerate() {
        out_slice[index] = state
            .loaded
            .and_then(|loaded| loaded.face.glyph_hor_advance(GlyphId(glyph)))
            .map_or(DEFAULT_GLYPH_ADVANCE, |advance| {
                across(i32::from(advance), shape).round() as i32
            });
    }
    true
}

extern "C" fn font_get_glyph_bboxes(font: Id, glyphs: *const u16, count: usize, bboxes: *mut Rect) -> bool {
    if count == 0 {
        return true;
    }
    if glyphs.is_null() || bboxes.is_null() {
        return false;
    }
    let Some(state) = graphics_font_state(font) else {
        return false;
    };
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count) };
    let out_slice = unsafe { std::slice::from_raw_parts_mut(bboxes, count) };
    let shape = shape_of(state);
    for (index, &glyph) in glyph_slice.iter().enumerate() {
        out_slice[index] = state
            .loaded
            .and_then(|loaded| loaded.face.glyph_bounding_box(GlyphId(glyph)))
            .map_or_else(Rect::default, |box_rect| {
                Rect::new(
                    across(i32::from(box_rect.x_min), shape),
                    f64::from(box_rect.y_min),
                    across(i32::from(box_rect.x_max) - i32::from(box_rect.x_min), shape),
                    f64::from(i32::from(box_rect.y_max) - i32::from(box_rect.y_min)),
                )
            });
    }
    true
}

extern "C" fn font_get_glyph_with_glyph_name(font: Id, name: Id) -> u16 {
    if name == 0 || !string::is_string(name) {
        return 0;
    }
    let Some(state) = graphics_font_state(font) else {
        return 0;
    };
    let glyph_name = string::get(name);
    if let Some(character) = postscript_name_to_character(&glyph_name) {
        return glyph_for_char_in_face(state.loaded, character);
    }
    if let Some(hex) = glyph_name.strip_prefix("uni").or_else(|| glyph_name.strip_prefix("u")) {
        if let Ok(codepoint) = u32::from_str_radix(hex, HEX_RADIX) {
            if let Some(character) = char::from_u32(codepoint) {
                return glyph_for_char_in_face(state.loaded, character);
            }
        }
    }
    0
}

extern "C" fn font_copy_glyph_name_for_glyph(font: Id, glyph: u16) -> Id {
    let Some(state) = graphics_font_state(font) else {
        return 0;
    };
    if glyph == 0 {
        return retained(string::make(".notdef"));
    }
    if let Some(loaded) = state.loaded {
        for codepoint in 0x20u32..=0x7Eu32 {
            if let Some(character) = char::from_u32(codepoint) {
                if loaded.face.glyph_index(character).is_some_and(|found| found.0 == glyph) {
                    let name = match character {
                        ' ' => "space".to_string(),
                        _ if character.is_ascii_alphanumeric() => character.to_string(),
                        _ => format!("uni{codepoint:04X}"),
                    };
                    return retained(string::make(&name));
                }
            }
        }
    }
    retained(string::make(&format!("glyph{glyph}")))
}

extern "C" fn font_can_create_postscript_subset(font: Id, _format: i32) -> bool {
    graphics_font_state(font).is_some_and(|state| state.loaded.is_some())
}

extern "C" fn font_create_postscript_subset(
    font: Id,
    _subset_name: Id,
    _format: i32,
    _glyphs: *const u16,
    _count: usize,
    _encoding: *const u16,
) -> Id {
    let Some(loaded) = graphics_font_state(font).and_then(|state| state.loaded) else {
        return 0;
    };
    retained(data::make(loaded.bytes))
}

extern "C" fn font_create_postscript_encoding(font: Id, encoding: *const u16) -> Id {
    if graphics_font_state(font).is_none() || encoding.is_null() {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(encoding, POSTSCRIPT_ENCODING_SLOTS) };
    let mut output = String::from("/Encoding [\n");
    for &glyph in slice {
        if glyph == 0 {
            output.push_str("/.notdef\n");
        } else {
            output.push_str(&format!("/glyph{glyph}\n"));
        }
    }
    output.push_str("] def\n");
    retained(data::make(output.as_bytes()))
}

extern "C" fn font_copy_table_tags(font: Id) -> Id {
    let Some(loaded) = graphics_font_state(font).and_then(|state| state.loaded) else {
        return retained(collections::array_from_raw(&[]));
    };
    let tags: Vec<Id> = sfnt_tables(loaded.bytes)
        .into_iter()
        .map(|(tag, _, _)| tag as usize)
        .collect();
    retained(collections::array_from_raw(&tags))
}

extern "C" fn font_copy_table_for_tag(font: Id, tag: u32) -> Id {
    let Some(loaded) = graphics_font_state(font).and_then(|state| state.loaded) else {
        return 0;
    };
    for (entry_tag, offset, length) in sfnt_tables(loaded.bytes) {
        if entry_tag == tag {
            return retained(data::make(&loaded.bytes[offset..offset + length]));
        }
    }
    0
}
