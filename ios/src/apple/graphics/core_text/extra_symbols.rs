//! Additional CoreText functions: ruby annotations, caret enumeration, font tables, and descriptors.
//!
//! Used by `super::register`. Implements `CTRubyAnnotation*`, `CTFontCopyNameForGlyph`,
//! `CTFontCreateForStringWithLanguage`, `CTFontDescriptorCreateCopyWithFamily` / `SymbolicTraits`,
//! `CTFontHasTable`, `CTFontManager*FontDescriptors`, `CTLineEnumerateCaretOffsets`, and
//! `CTRunGetBaseAdvancesAndOrigins`.
//!
//! Uses `super::{constants, descriptor, font, line, run}`, `crate::apple::core_data`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: ruby annotation state, `register`, font & descriptor functions, line &
//! run helpers, and `CTRubyAnnotation` C entry points.

use std::sync::{Mutex, OnceLock};

use super::constants::KEY_FONT_FAMILY_NAME;
use super::descriptor::{available_descriptors, descriptor_pairs, make_descriptor_from_pairs};
use super::font::{font_create_for_string, resolve_font_state};
use super::line::line_state;
use super::run::run_state;
use super::{clamp_range, define_counted_class, make_counted_object, object_state, retained_copy, CfRange};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

#[derive(Clone)]
struct RubyAnnotationState {
    alignment: u8,
    overhang: u8,
    size_factor: f64,
    texts: [Option<String>; 4],
}

static RUBY_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

fn registered_descriptors() -> &'static Mutex<Vec<Id>> {
    static LIST: OnceLock<Mutex<Vec<Id>>> = OnceLock::new();
    LIST.get_or_init(|| Mutex::new(Vec::new()))
}

fn ensure_ruby_class() -> (Class, usize) {
    *RUBY_CLASS.get_or_init(|| define_counted_class("CTRubyAnnotation"))
}

/// Registers all remaining public CoreText C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_ruby_class();
    for (name, function) in [
        ("CTFontCopyNameForGlyph", font_copy_name_for_glyph as usize),
        (
            "CTFontCreateForStringWithLanguage",
            font_create_for_string_with_language as usize,
        ),
        (
            "CTFontDescriptorCreateCopyWithFamily",
            descriptor_copy_with_family as usize,
        ),
        (
            "CTFontDrawImageFromAdaptiveImageProviderAtPoint",
            font_draw_adaptive_image as usize,
        ),
        (
            "CTFontGetTypographicBoundsForAdaptiveImageProvider",
            font_bounds_adaptive_image as usize,
        ),
        ("CTFontGetUIFontType", font_get_ui_font_type as usize),
        (
            "CTFontManagerCopyRegisteredFontDescriptors",
            font_manager_copy_registered as usize,
        ),
        (
            "CTFontManagerRegisterFontDescriptors",
            font_manager_register_descriptors as usize,
        ),
        (
            "CTFontManagerRegisterFontsWithAssetNames",
            font_manager_register_asset_names as usize,
        ),
        (
            "CTFontManagerUnregisterFontDescriptors",
            font_manager_unregister_descriptors as usize,
        ),
        (
            "CTFramesetterCreateWithTypesetter",
            framesetter_create_with_typesetter as usize,
        ),
        ("CTGlyphInfoGetGlyph", glyph_info_get_glyph as usize),
        ("CTLineEnumerateCaretOffsets", line_enumerate_caret_offsets as usize),
        ("CTRubyAnnotationGetTypeID", ruby_get_type_id as usize),
        ("CTRubyAnnotationCreate", ruby_create as usize),
        (
            "CTRubyAnnotationCreateWithAttributes",
            ruby_create_with_attributes as usize,
        ),
        ("CTRubyAnnotationCreateCopy", ruby_create_copy as usize),
        ("CTRubyAnnotationGetAlignment", ruby_get_alignment as usize),
        ("CTRubyAnnotationGetOverhang", ruby_get_overhang as usize),
        ("CTRubyAnnotationGetSizeFactor", ruby_get_size_factor as usize),
        (
            "CTRubyAnnotationGetTextForPosition",
            ruby_get_text_for_position as usize,
        ),
        (
            "CTRunGetBaseAdvancesAndOrigins",
            run_get_base_advances_and_origins as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn font_copy_name_for_glyph(font: Id, glyph: u16) -> Id {
    let Some(state) = resolve_font_state(font) else {
        return 0;
    };
    if let Some(loaded) = state.loaded {
        if let Some(name) = loaded.face.glyph_name(ttf_parser::GlyphId(glyph)) {
            return string::make(name);
        }
    }
    string::make(&format!("glyph{glyph}"))
}

/// The language would only pick between shapes of the same letter; the player's own language does that.
extern "C" fn font_create_for_string_with_language(current_font: Id, text: Id, range: CfRange, _language: Id) -> Id {
    font_create_for_string(current_font, text, range)
}

extern "C" fn descriptor_copy_with_family(original: Id, family: Id) -> Id {
    if family == 0 {
        return 0;
    }
    let mut pairs = descriptor_pairs(original);
    pairs.retain(|(key, _)| string::get(*key) != KEY_FONT_FAMILY_NAME);
    pairs.push((string::make(KEY_FONT_FAMILY_NAME), family));
    make_descriptor_from_pairs(&pairs)
}

extern "C" fn font_draw_adaptive_image(_font: Id, _provider: Id, _point: Point, _context: Id) {}

extern "C" fn font_bounds_adaptive_image(font: Id, _provider: Id) -> Rect {
    let size = resolve_font_state(font).map_or(12.0, |state| state.size);
    Rect::new(0.0, 0.0, size, size)
}

extern "C" fn font_get_ui_font_type(_font: Id) -> u32 {
    u32::MAX
}

extern "C" fn font_manager_copy_registered(_scope: u32, _enabled: bool) -> Id {
    let mut descriptors = available_descriptors();
    let extra = registered_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    descriptors.extend(extra);
    retained_copy(collections::array_from(&descriptors))
}

extern "C" fn font_manager_register_descriptors(descriptors: Id, _scope: u32, _enabled: bool, handler: usize) {
    let items = collections::array_items(descriptors);
    {
        let mut table = registered_descriptors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for &item in &items {
            counted::keep(item);
            table.push(item);
        }
    }
    if handler != 0 {
        let invoke: extern "C" fn(usize, Id, bool) -> bool =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        let _ = invoke(handler, collections::array_from(&[]), true);
    }
}

extern "C" fn font_manager_register_asset_names(
    _names: Id,
    _bundle_url: Id,
    _scope: u32,
    _enabled: bool,
    handler: usize,
) {
    if handler != 0 {
        let invoke: extern "C" fn(usize, Id, bool) -> bool =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        let _ = invoke(handler, collections::array_from(&[]), true);
    }
}

extern "C" fn font_manager_unregister_descriptors(descriptors: Id, _scope: u32, handler: usize) {
    let items = collections::array_items(descriptors);
    {
        let mut table = registered_descriptors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table.retain(|entry| !items.contains(entry));
    }
    if handler != 0 {
        let invoke: extern "C" fn(usize, Id, bool) -> bool =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        let _ = invoke(handler, collections::array_from(&[]), true);
    }
}

extern "C" fn framesetter_create_with_typesetter(typesetter: Id) -> Id {
    if typesetter == 0 {
        return 0;
    }
    if let Some((address, _)) = crate::loader::symbols::lookup("_CTFramesetterCreateWithAttributedString") {
        let attributed = runtime::send(
            runtime::alloc_instance(runtime::class_named("NSAttributedString")),
            "init",
            &[],
        );
        let create: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(address) };
        let framesetter = create(attributed);
        counted::release(attributed);
        return framesetter;
    }
    0
}

extern "C" fn glyph_info_get_glyph(glyph_info: Id) -> u16 {
    if glyph_info == 0 {
        return 0;
    }
    if let Some((address, _)) = crate::loader::symbols::lookup("_CTGlyphInfoGetCharacterIdentifier") {
        let get_identifier: extern "C" fn(Id) -> u16 = unsafe { std::mem::transmute(address) };
        return get_identifier(glyph_info);
    }
    0
}

extern "C" fn line_enumerate_caret_offsets(line: Id, block: usize) {
    if block == 0 {
        return;
    }
    let Some(state) = line_state(line) else {
        return;
    };
    let invoke: extern "C" fn(usize, f64, isize, bool, *mut bool) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop = false;
    for &run_id in &state.runs {
        let Some(run) = run_state(run_id) else { continue };
        for index in 0..run.glyphs.len() {
            let offset = run.positions.get(index).map_or(0.0, |point| point.x);
            let advance = run.advances.get(index).map_or(0.0, |size| size.width);
            let char_index = run.string_indices.get(index).copied().unwrap_or(0);
            invoke(block, offset, char_index, true, &mut stop);
            if stop {
                return;
            }
            invoke(block, offset + advance, char_index, false, &mut stop);
            if stop {
                return;
            }
        }
    }
}

extern "C" fn run_get_base_advances_and_origins(run: Id, range: CfRange, advances: *mut Size, origins: *mut Point) {
    let Some(state) = run_state(run) else {
        return;
    };
    let (start, end) = clamp_range(range, state.glyphs.len(), true);
    for (offset, index) in (start..end).enumerate() {
        if !advances.is_null() {
            unsafe { *advances.add(offset) = state.advances[index] };
        }
        if !origins.is_null() {
            unsafe { *origins.add(offset) = state.positions[index] };
        }
    }
}

// ----- CTRubyAnnotation -----

extern "C" fn ruby_get_type_id() -> usize {
    ensure_ruby_class().1
}

extern "C" fn ruby_create(alignment: u8, overhang: u8, size_factor: f64, text_array: *const Id) -> Id {
    let mut texts: [Option<String>; 4] = [None, None, None, None];
    if !text_array.is_null() {
        for (slot, entry) in texts.iter_mut().enumerate() {
            let item = unsafe { *text_array.add(slot) };
            if item != 0 && string::is_string(item) {
                *entry = Some(string::get(item));
            }
        }
    }
    let (class, _) = ensure_ruby_class();
    make_counted_object(
        class,
        RubyAnnotationState {
            alignment,
            overhang,
            size_factor,
            texts,
        },
    )
}

extern "C" fn ruby_create_with_attributes(alignment: u8, overhang: u8, position: i32, text: Id, attributes: Id) -> Id {
    let mut texts: [Option<String>; 4] = [None, None, None, None];
    if (0..4).contains(&position) && text != 0 && string::is_string(text) {
        texts[position as usize] = Some(string::get(text));
    }
    let size_factor = super::dictionary_f64(attributes, "kCTRubyAnnotationSizeFactorAttributeName").unwrap_or(0.5);
    let (class, _) = ensure_ruby_class();
    make_counted_object(
        class,
        RubyAnnotationState {
            alignment,
            overhang,
            size_factor,
            texts,
        },
    )
}

extern "C" fn ruby_create_copy(annotation: Id) -> Id {
    let (class, _) = ensure_ruby_class();
    match object_state::<RubyAnnotationState>(annotation, class) {
        Some(state) => make_counted_object(class, state.clone()),
        None => 0,
    }
}

extern "C" fn ruby_get_alignment(annotation: Id) -> u8 {
    let (class, _) = ensure_ruby_class();
    object_state::<RubyAnnotationState>(annotation, class).map_or(0, |state| state.alignment)
}

extern "C" fn ruby_get_overhang(annotation: Id) -> u8 {
    let (class, _) = ensure_ruby_class();
    object_state::<RubyAnnotationState>(annotation, class).map_or(0, |state| state.overhang)
}

extern "C" fn ruby_get_size_factor(annotation: Id) -> f64 {
    let (class, _) = ensure_ruby_class();
    object_state::<RubyAnnotationState>(annotation, class).map_or(0.5, |state| state.size_factor)
}

extern "C" fn ruby_get_text_for_position(annotation: Id, position: i32) -> Id {
    if !(0..4).contains(&position) {
        return 0;
    }
    let (class, _) = ensure_ruby_class();
    let Some(state) = object_state::<RubyAnnotationState>(annotation, class) else {
        return 0;
    };
    state.texts[position as usize].as_deref().map_or(0, string::hand_out)
}
