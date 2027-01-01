//! CoreText `CTFont` creation, copying, descriptors, traits, attributes, and name queries.
//!
//! Used by `core_text::register`, `core_text::font_tables`, `core_text::font_metrics`,
//! `core_text::run`, and `core_text::line` to create and inspect `CTFontRef` instances (including
//! toll-free bridging from `UIFont`).
//!
//! Uses `super::{constants, descriptor, font_faces, font_names, font_tables, kept_attributes}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::{drawing, geometry}`, `crate::apple::screens::controls`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: font trait/size constants, `FontState` type, `register()`, sibling
//! font-construction helpers, private descriptor builders, and 22 `CTFont*` C entry points.

use std::sync::OnceLock;

use super::constants::{
    KEY_FONT_CASCADE_LIST, KEY_FONT_CHARACTER_SET, KEY_FONT_DISPLAY_NAME, KEY_FONT_FAMILY_NAME, KEY_FONT_FEATURES,
    KEY_FONT_FEATURE_SETTINGS, KEY_FONT_FIXED_ADVANCE, KEY_FONT_LANGUAGES, KEY_FONT_MATRIX, KEY_FONT_NAME,
    KEY_FONT_ORIENTATION, KEY_FONT_SIZE, KEY_FONT_STYLE_NAME, KEY_FONT_SYMBOLIC_TRAIT, KEY_FONT_TRAITS,
    KEY_FONT_VARIATION, KEY_FONT_WEIGHT_TRAIT,
};
use super::descriptor::{descriptor_attributes, descriptor_pairs, make_descriptor_from_pairs};
use super::font_faces::{face_of_weight, face_with_symbolic_traits, is_own_font, traits_dictionary, traits_of_face};
use super::font_names::{even_digit_settings, names_of, wants_even_digits};
use super::font_tables::{
    font_copy_character_set, font_copy_default_cascade_list, font_copy_feature_settings, font_copy_features,
    font_copy_supported_languages, font_copy_variation,
};
use super::kept_attributes::KeptAttributes;
use super::{
    clamp_range, define_counted_class, dictionary_entry, dictionary_f64, dictionary_string, make_counted_object,
    object_state, retained_copy, CfRange,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    has_even_digits, helping_face, loaded_face_named, plain_name, stand_in_shape, stand_in_widths, with_even_digits,
    LetterShape, LetterWidths, LoadedFace, SystemFace, BOLD, BOLD_TRAIT, COMPOSITE_TRAIT, ITALIC_TRAIT,
    LOOSE_LINES_TRAIT, REGULAR, TIGHT_LINES_TRAIT,
};
use crate::apple::graphics::geometry::{Transform, IDENTITY};
use crate::apple::screens::controls;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::loader::symbols::Registry;

pub(super) const TRAIT_BOLD: u32 = 1 << 1;

const DEFAULT_FONT_SIZE: f64 = 12.0;
const UI_FONT_FIXED_PITCH: u32 = 1;
const UI_FONT_SYSTEM: u32 = 2;
const UI_FONT_EMPHASIZED_SYSTEM: u32 = 3;
const UI_FONT_SMALL_SYSTEM: u32 = 4;
const UI_FONT_SMALL_EMPHASIZED: u32 = 5;
const UI_FONT_MINI_SYSTEM: u32 = 6;
const UI_FONT_MINI_EMPHASIZED: u32 = 7;
const SMALL_SYSTEM_SIZE: f64 = 11.0;
const MINI_SYSTEM_SIZE: f64 = 9.0;

/// Backing state of a counted `CTFontRef` instance.
#[derive(Clone)]
pub(super) struct FontState {
    pub(super) name: String,
    pub(super) family: String,
    pub(super) size: f64,
    pub(super) matrix: Transform,
    pub(super) traits: u32,
    pub(super) loaded: Option<LoadedFace>,
    /// How the letters of `loaded` are reshaped when it stands in for the named font.
    pub(super) shape: LetterShape,
    /// How wide the named font's letters are, likewise.
    pub(super) widths: Option<LetterWidths>,
    pub(super) extra_attributes: KeptAttributes,
}

impl FontState {
    /// Scales font units into point coordinates for this font's point size.
    pub(super) fn scale(&self) -> f64 {
        let units = self
            .loaded
            .map_or(1000.0, |entry| f64::from(entry.face.units_per_em().max(1)));
        self.size / units
    }

    /// Whether all digits are as wide as each other by a setting.
    pub fn has_even_digits(&self) -> bool {
        has_even_digits(&self.name)
    }

    /// The same font with letters from `loaded`, another face than the one it was asked for.
    pub(super) fn with_letters_of(&self, loaded: LoadedFace) -> FontState {
        FontState {
            loaded: Some(loaded),
            shape: LetterShape::PLAIN,
            widths: None,
            ..self.clone()
        }
    }
}

static FONT_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers the 22 `CTFont` lifecycle, descriptor, trait, attribute, and name functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_font_class();
    for (name, function) in [
        ("CTFontGetTypeID", font_get_type_id as usize),
        ("CTFontCreateWithName", font_create_with_name as usize),
        (
            "CTFontCreateWithNameAndOptions",
            font_create_with_name_and_options as usize,
        ),
        ("CTFontCreateWithFontDescriptor", font_create_with_descriptor as usize),
        (
            "CTFontCreateWithFontDescriptorAndOptions",
            font_create_with_descriptor_and_options as usize,
        ),
        ("CTFontCreateUIFontForLanguage", font_create_ui_font as usize),
        (
            "CTFontCreateCopyWithAttributes",
            font_create_copy_with_attributes as usize,
        ),
        (
            "CTFontCreateCopyWithSymbolicTraits",
            font_create_copy_with_symbolic_traits as usize,
        ),
        ("CTFontCreateCopyWithFamily", font_create_copy_with_family as usize),
        ("CTFontCreateForString", font_create_for_string as usize),
        ("CTFontCopyFontDescriptor", font_copy_descriptor as usize),
        ("CTFontCopyAttribute", font_copy_attribute as usize),
        ("CTFontGetSize", font_get_size as usize),
        ("CTFontGetMatrix", font_get_matrix as usize),
        ("CTFontGetSymbolicTraits", font_get_symbolic_traits as usize),
        ("CTFontCopyTraits", font_copy_traits as usize),
        ("CTFontCopyPostScriptName", font_copy_postscript_name as usize),
        ("CTFontCopyFamilyName", font_copy_family_name as usize),
        ("CTFontCopyFullName", font_copy_full_name as usize),
        ("CTFontCopyDisplayName", font_copy_display_name as usize),
        ("CTFontCopyName", font_copy_name as usize),
        ("CTFontCopyLocalizedName", font_copy_localized_name as usize),
    ] {
        registry.function(name, function);
    }
}

/// Resolves a `CTFontRef` or toll-free bridged `UIFont` into a `FontState`.
pub(super) fn resolve_font_state(font: Id) -> Option<FontState> {
    if font == 0 {
        return None;
    }
    let (class, _) = ensure_font_class();
    if let Some(state) = object_state::<FontState>(font, class) {
        return Some(state.clone());
    }
    let (name, size) = controls::font_name_and_size(font);
    Some(build_font_state(&name, size, IDENTITY, None, KeptAttributes::default()))
}

/// Returns a default Helvetica 12pt `FontState` when no font attribute was provided.
pub(super) fn default_font_state() -> FontState {
    build_font_state(
        "Helvetica",
        DEFAULT_FONT_SIZE,
        IDENTITY,
        None,
        KeptAttributes::default(),
    )
}

/// Builds a `FontState` from `name`, `size`, `matrix`, optional override `loaded`, and attributes.
pub(super) fn build_font_state(
    name: &str,
    size: f64,
    matrix: Transform,
    loaded_override: Option<LoadedFace>,
    extra_attributes: KeptAttributes,
) -> FontState {
    let resolved_name = if name.is_empty() { "Helvetica" } else { name };
    let resolved_size = if size > 0.0 && size.is_finite() {
        size
    } else {
        DEFAULT_FONT_SIZE
    };
    let loaded = loaded_override.or_else(|| loaded_face_named(resolved_name));
    let family = names_of(resolved_name, loaded)
        .map(|names| names.family)
        .or_else(|| face_name_record(loaded, 1))
        .unwrap_or_else(|| resolved_name.split('-').next().unwrap_or(resolved_name).to_string());
    let traits = traits_of_face(resolved_name, loaded);
    FontState {
        name: resolved_name.to_string(),
        family,
        size: resolved_size,
        matrix,
        traits,
        loaded,
        shape: loaded.map_or(LetterShape::PLAIN, |loaded| stand_in_shape(resolved_name, loaded)),
        widths: loaded.and_then(|loaded| stand_in_widths(resolved_name, loaded)),
        extra_attributes,
    }
}

/// Allocates a new counted `CTFontRef` wrapping `state`.
pub(super) fn create_font_object(state: FontState) -> Id {
    let (class, _) = ensure_font_class();
    make_counted_object(class, state)
}

/// Dereferences an optional `CGAffineTransform` pointer, falling back to `fallback`.
pub(super) fn read_optional_matrix(matrix: *const Transform, fallback: Transform) -> Transform {
    if matrix.is_null() {
        fallback
    } else {
        unsafe { *matrix }
    }
}

fn style_name(state: &FontState) -> String {
    if let Some(names) = names_of(&state.name, state.loaded) {
        return names.style;
    }
    let style = match (state.traits & TRAIT_BOLD != 0, state.traits & ITALIC_TRAIT != 0) {
        (true, true) => "Bold Italic",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (false, false) => "Regular",
    };
    style.to_string()
}

/// Builds a `CTFontDescriptorRef` summarizing `state`.
pub(super) fn descriptor_for_font_state(state: &FontState) -> Id {
    let mut pairs = vec![
        (
            string::hand_out(KEY_FONT_NAME),
            string::hand_out(plain_name(&state.name)),
        ),
        (string::hand_out(KEY_FONT_FAMILY_NAME), string::hand_out(&state.family)),
        (
            string::hand_out(KEY_FONT_DISPLAY_NAME),
            string::hand_out(plain_name(&state.name)),
        ),
        (
            string::hand_out(KEY_FONT_STYLE_NAME),
            string::hand_out(&style_name(state)),
        ),
        (string::hand_out(KEY_FONT_SIZE), collections::number_float(state.size)),
        (
            string::hand_out(KEY_FONT_TRAITS),
            counted::autorelease(traits_dictionary(&state.name, state.traits, state.loaded)),
        ),
    ];
    for (key, value) in state.extra_attributes.iter() {
        pairs.push((string::hand_out(key), *value));
    }
    if state.has_even_digits()
        && !state
            .extra_attributes
            .iter()
            .any(|(key, _)| key == KEY_FONT_FEATURE_SETTINGS)
    {
        pairs.push((string::hand_out(KEY_FONT_FEATURE_SETTINGS), even_digit_settings()));
    }
    make_descriptor_from_pairs(&pairs)
}

/// Applies attributes from `descriptor` onto a copy of `base`.
pub(super) fn apply_descriptor_to_font(base: &FontState, descriptor: Id) -> FontState {
    let Some(attributes) = descriptor_attributes(descriptor) else {
        return base.clone();
    };
    let outright = dictionary_string(attributes, KEY_FONT_NAME);
    let is_named = outright.is_some();
    let name = outright
        .or_else(|| dictionary_string(attributes, KEY_FONT_FAMILY_NAME))
        .unwrap_or_else(|| base.name.clone());
    let traits_dictionary = dictionary_entry(attributes, KEY_FONT_TRAITS);
    let told = |key: &str| {
        (traits_dictionary != 0)
            .then(|| dictionary_f64(traits_dictionary, key))
            .flatten()
    };
    let symbolic = told(KEY_FONT_SYMBOLIC_TRAIT).map(|traits| traits as u32);
    // A wanted weight or trait picks the face when no font is named outright: a name wins over both.
    let name = match told(KEY_FONT_WEIGHT_TRAIT) {
        Some(weight) if !is_named => face_of_weight(name, weight),
        _ => name,
    };
    let name = match symbolic {
        Some(traits) if !is_named => {
            let own = traits_of_face(&name, None);
            let found = face_with_symbolic_traits(&name, own, traits, BOLD_TRAIT | ITALIC_TRAIT);
            found.map_or(name, |(face, _)| face)
        }
        _ => name,
    };
    // Only the system's fonts have digits of two kinds.
    let name = match wants_even_digits(attributes) {
        Some(even) => with_even_digits(&name, even && name.starts_with('.')),
        None => name,
    };
    let size = dictionary_f64(attributes, KEY_FONT_SIZE).unwrap_or(base.size);
    let mut extras = base.extra_attributes.clone();
    for (key, value) in descriptor_pairs(descriptor) {
        if string::is_string(key) {
            let key_name = string::get(key);
            if !matches!(key_name.as_str(), KEY_FONT_NAME | KEY_FONT_FAMILY_NAME | KEY_FONT_SIZE) {
                extras.set(key_name, value);
            }
        }
    }
    // The same face keeps the letters it came with: they may be from another font (`font_create_for_string`).
    let kept = base.loaded.filter(|_| name == base.name);
    let mut next = build_font_state(&name, size, base.matrix, kept, extras);
    if kept.is_some() {
        next.shape = base.shape;
        next.widths = base.widths;
    }
    if let Some(symbolic) = symbolic {
        // An app's own font tells the traits asked for; the others tell their face's, and how close lines lie.
        if is_own_font(&next.name) {
            next.traits = symbolic;
        } else {
            next.traits |= symbolic & (TIGHT_LINES_TRAIT | LOOSE_LINES_TRAIT);
        }
    }
    next
}

fn ensure_font_class() -> (Class, usize) {
    *FONT_CLASS.get_or_init(|| define_counted_class("CTFont"))
}

pub(super) fn face_name_record(loaded: Option<LoadedFace>, name_id: u16) -> Option<String> {
    let face = loaded?.face;
    face.names()
        .into_iter()
        .filter(|record| record.name_id == name_id)
        .find_map(|record| record.to_string())
        .filter(|text| !text.is_empty())
}

fn name_id_for_key(key: &str) -> Option<u16> {
    match key {
        "CTFontCopyrightName" => Some(0),
        "CTFontFamilyName" => Some(1),
        "CTFontSubFamilyName" => Some(2),
        "CTFontUniqueName" => Some(3),
        "CTFontFullName" => Some(4),
        "CTFontVersionName" => Some(5),
        "CTFontPostScriptName" => Some(6),
        "CTFontTrademarkName" => Some(7),
        "CTFontManufacturerName" => Some(8),
        "CTFontDesignerName" => Some(9),
        "CTFontDescriptionName" => Some(10),
        "CTFontVendorURLName" => Some(11),
        "CTFontDesignerURLName" => Some(12),
        "CTFontLicenseNameName" => Some(13),
        "CTFontLicenseURLName" => Some(14),
        "CTFontSampleTextName" => Some(19),
        "CTFontPostScriptCIDName" => Some(20),
        _ => None,
    }
}

extern "C" fn font_get_type_id() -> usize {
    ensure_font_class().1
}

extern "C" fn font_create_with_name(name: Id, size: f64, matrix: *const Transform) -> Id {
    font_create_with_name_and_options(name, size, matrix, 0)
}

extern "C" fn font_create_with_name_and_options(name: Id, size: f64, matrix: *const Transform, _options: usize) -> Id {
    let font_name = if name != 0 && string::is_string(name) {
        string::get(name)
    } else {
        "Helvetica".to_string()
    };
    let state = build_font_state(
        &font_name,
        size,
        read_optional_matrix(matrix, IDENTITY),
        None,
        KeptAttributes::default(),
    );
    create_font_object(state)
}

extern "C" fn font_create_with_descriptor(descriptor: Id, size: f64, matrix: *const Transform) -> Id {
    font_create_with_descriptor_and_options(descriptor, size, matrix, 0)
}

extern "C" fn font_create_with_descriptor_and_options(
    descriptor: Id,
    size: f64,
    matrix: *const Transform,
    _options: usize,
) -> Id {
    let base = default_font_state();
    let mut state = apply_descriptor_to_font(&base, descriptor);
    if size > 0.0 && size.is_finite() {
        state.size = size;
    }
    state.matrix = read_optional_matrix(matrix, state.matrix);
    create_font_object(state)
}

extern "C" fn font_create_ui_font(interface_type: u32, size: f64, _language: Id) -> Id {
    let (plain, bold) = controls::system_font_names();
    let (name, default_size) = match interface_type {
        UI_FONT_FIXED_PITCH => ("Courier", DEFAULT_FONT_SIZE),
        UI_FONT_SYSTEM => (plain, DEFAULT_FONT_SIZE),
        UI_FONT_EMPHASIZED_SYSTEM => (bold, DEFAULT_FONT_SIZE),
        UI_FONT_SMALL_SYSTEM => (plain, SMALL_SYSTEM_SIZE),
        UI_FONT_SMALL_EMPHASIZED => (bold, SMALL_SYSTEM_SIZE),
        UI_FONT_MINI_SYSTEM => (plain, MINI_SYSTEM_SIZE),
        UI_FONT_MINI_EMPHASIZED => (bold, MINI_SYSTEM_SIZE),
        _ => ("Helvetica", DEFAULT_FONT_SIZE),
    };
    let resolved_size = if size > 0.0 { size } else { default_size };
    let state = build_font_state(name, resolved_size, IDENTITY, None, KeptAttributes::default());
    create_font_object(state)
}

extern "C" fn font_create_copy_with_attributes(font: Id, size: f64, matrix: *const Transform, attributes: Id) -> Id {
    let base = resolve_font_state(font).unwrap_or_else(default_font_state);
    let mut state = apply_descriptor_to_font(&base, attributes);
    if size > 0.0 && size.is_finite() {
        state.size = size;
    }
    state.matrix = read_optional_matrix(matrix, base.matrix);
    create_font_object(state)
}

extern "C" fn font_create_copy_with_symbolic_traits(
    font: Id,
    size: f64,
    matrix: *const Transform,
    trait_value: u32,
    trait_mask: u32,
) -> Id {
    let base = resolve_font_state(font).unwrap_or_else(default_font_state);
    let Some((name, letters)) = face_with_symbolic_traits(&base.name, base.traits, trait_value, trait_mask) else {
        return 0;
    };
    let resolved_size = if size > 0.0 { size } else { base.size };
    // The same face keeps the letters it came with.
    let loaded = letters.or(base.loaded.filter(|_| name == base.name));
    let state = build_font_state(
        &name,
        resolved_size,
        read_optional_matrix(matrix, base.matrix),
        loaded,
        base.extra_attributes,
    );
    create_font_object(state)
}

extern "C" fn font_create_copy_with_family(font: Id, size: f64, matrix: *const Transform, family: Id) -> Id {
    let base = resolve_font_state(font).unwrap_or_else(default_font_state);
    let family_name = if family != 0 && string::is_string(family) {
        string::get(family)
    } else {
        base.family.clone()
    };
    let resolved_size = if size > 0.0 { size } else { base.size };
    let mut state = build_font_state(
        &family_name,
        resolved_size,
        read_optional_matrix(matrix, base.matrix),
        None,
        base.extra_attributes,
    );
    state.family = family_name;
    create_font_object(state)
}

pub(super) extern "C" fn font_create_for_string(current_font: Id, text: Id, range: CfRange) -> Id {
    let base = resolve_font_state(current_font).unwrap_or_else(default_font_state);
    if text != 0 && string::is_string(text) {
        let units: Vec<u16> = string::get(text).encode_utf16().collect();
        let (start, end) = clamp_range(range, units.len(), false);
        let slice = String::from_utf16_lossy(&units[start..end]);
        let weight = if base.traits & TRAIT_BOLD != 0 { BOLD } else { REGULAR };
        if let Some(helper) = helping_face(&slice, base.loaded, weight) {
            return create_font_object(base.with_letters_of(helper));
        }
    }
    create_font_object(base)
}

extern "C" fn font_copy_descriptor(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    descriptor_for_font_state(&state)
}

extern "C" fn font_copy_attribute(font: Id, attribute: Id) -> Id {
    if attribute == 0 || !string::is_string(attribute) {
        return 0;
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let key = string::get(attribute);
    match key.as_str() {
        KEY_FONT_NAME => retained_copy(string::hand_out(plain_name(&state.name))),
        KEY_FONT_FAMILY_NAME => retained_copy(string::hand_out(&state.family)),
        KEY_FONT_DISPLAY_NAME => font_copy_display_name(font),
        KEY_FONT_STYLE_NAME => retained_copy(string::hand_out(&style_name(&state))),
        KEY_FONT_SIZE => retained_copy(collections::number_float(state.size)),
        KEY_FONT_TRAITS => told_traits(&state),
        KEY_FONT_MATRIX => retained_copy(collections::value_with(collections::TRANSFORM_TYPE, &state.matrix)),
        KEY_FONT_CHARACTER_SET => font_copy_character_set(font),
        KEY_FONT_LANGUAGES => font_copy_supported_languages(font),
        KEY_FONT_CASCADE_LIST => font_copy_default_cascade_list(font, 0),
        KEY_FONT_VARIATION => font_copy_variation(font),
        KEY_FONT_FEATURES => font_copy_features(font),
        KEY_FONT_FEATURE_SETTINGS => font_copy_feature_settings(font),
        KEY_FONT_FIXED_ADVANCE => retained_copy(collections::number_float(0.0)),
        KEY_FONT_ORIENTATION => retained_copy(collections::number_int(0)),
        _ => state
            .extra_attributes
            .iter()
            .find(|(stored, _)| stored == &key)
            .map_or(0, |(_, value)| retained_copy(*value)),
    }
}

extern "C" fn font_get_size(font: Id) -> f64 {
    resolve_font_state(font).map_or(0.0, |state| state.size)
}

extern "C" fn font_get_matrix(font: Id) -> Transform {
    resolve_font_state(font).map_or(IDENTITY, |state| state.matrix)
}

extern "C" fn font_get_symbolic_traits(font: Id) -> u32 {
    resolve_font_state(font).map_or(0, |state| state.traits)
}

extern "C" fn font_copy_traits(font: Id) -> Id {
    told_traits(&resolve_font_state(font).unwrap_or_else(default_font_state))
}

/// The traits of a font as an owned dictionary. The system's fonts are put together from several, which only this
/// dictionary tells.
fn told_traits(state: &FontState) -> Id {
    let composite = if SystemFace::of_name(&state.name).is_some() {
        COMPOSITE_TRAIT
    } else {
        0
    };
    traits_dictionary(&state.name, state.traits | composite, state.loaded)
}

extern "C" fn font_copy_postscript_name(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let postscript = match names_of(&state.name, state.loaded) {
        Some(names) => names.postscript,
        None => face_name_record(state.loaded, 6).unwrap_or(state.name),
    };
    retained_copy(string::hand_out(&postscript))
}

extern "C" fn font_copy_family_name(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    retained_copy(string::hand_out(&state.family))
}

extern "C" fn font_copy_full_name(font: Id) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let full = match names_of(&state.name, state.loaded) {
        Some(names) => names.full,
        None => face_name_record(state.loaded, 4).unwrap_or(state.name),
    };
    retained_copy(string::hand_out(&full))
}

extern "C" fn font_copy_display_name(font: Id) -> Id {
    font_copy_full_name(font)
}

extern "C" fn font_copy_name(font: Id, name_key: Id) -> Id {
    if name_key == 0 || !string::is_string(name_key) {
        return 0;
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let key = string::get(name_key);
    let Some(name_id) = name_id_for_key(&key) else {
        return 0;
    };
    if let Some(names) = names_of(&state.name, state.loaded) {
        let found = match name_id {
            1 => names.family,
            2 => names.style,
            4 => names.full,
            6 => names.postscript,
            _ => return 0,
        };
        return retained_copy(string::hand_out(&found));
    }
    if let Some(found) = face_name_record(state.loaded, name_id) {
        return retained_copy(string::hand_out(&found));
    }
    match name_id {
        1 => retained_copy(string::hand_out(&state.family)),
        2 => retained_copy(string::hand_out(if state.traits & TRAIT_BOLD != 0 {
            "Bold"
        } else {
            "Regular"
        })),
        4 | 6 => retained_copy(string::hand_out(plain_name(&state.name))),
        _ => 0,
    }
}

extern "C" fn font_copy_localized_name(font: Id, name_key: Id, actual_language: *mut Id) -> Id {
    let result = font_copy_name(font, name_key);
    if result != 0 && !actual_language.is_null() {
        unsafe { *actual_language = retained_copy(string::hand_out("en")) };
    }
    result
}
