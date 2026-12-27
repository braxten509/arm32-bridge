//! CoreText `CTParagraphStyle`, `CTTextTab`, `CTGlyphInfo`, and `CTRunDelegate` C APIs.
//!
//! Used by `core_text::register`, `core_text::line_run`, and `core_text::frame` to read paragraph
//! layout settings, tab stops, glyph overrides, and custom run-delegate ascent/descent/width
//! callbacks.
//!
//! Uses `super::{define_counted_class, make_counted_object, object_state, retained_copy}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::counted`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: paragraph specifier constants, callback and state types, sibling metric
//! queries, `register()`, and C entry points for paragraph styles, tabs, glyph info, and delegates.

use std::sync::OnceLock;

use super::{define_counted_class, make_counted_object, object_state};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

pub(super) const ALIGNMENT_LEFT: u8 = 0;
pub(super) const ALIGNMENT_RIGHT: u8 = 1;
pub(super) const ALIGNMENT_CENTER: u8 = 2;
pub(super) const ALIGNMENT_NATURAL: u8 = 4;

const WRITING_DIRECTION_NATURAL: i8 = -1;
const SPECIFIER_ALIGNMENT: u32 = 0;
const SPECIFIER_FIRST_LINE_HEAD_INDENT: u32 = 1;
const SPECIFIER_HEAD_INDENT: u32 = 2;
const SPECIFIER_TAIL_INDENT: u32 = 3;
const SPECIFIER_TAB_STOPS: u32 = 4;
const SPECIFIER_DEFAULT_TAB_INTERVAL: u32 = 5;
const SPECIFIER_LINE_BREAK_MODE: u32 = 6;
const SPECIFIER_LINE_HEIGHT_MULTIPLE: u32 = 7;
const SPECIFIER_MAX_LINE_HEIGHT: u32 = 8;
const SPECIFIER_MIN_LINE_HEIGHT: u32 = 9;
const SPECIFIER_LINE_SPACING: u32 = 10;
const SPECIFIER_PARAGRAPH_SPACING: u32 = 11;
const SPECIFIER_PARAGRAPH_SPACING_BEFORE: u32 = 12;
const SPECIFIER_BASE_WRITING_DIRECTION: u32 = 13;
const SPECIFIER_MAX_LINE_SPACING: u32 = 14;
const SPECIFIER_MIN_LINE_SPACING: u32 = 15;
const SPECIFIER_LINE_SPACING_ADJUSTMENT: u32 = 16;
const SPECIFIER_LINE_BOUNDS_OPTIONS: u32 = 17;

/// C ABI layout of `CTParagraphStyleSetting`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ParagraphStyleSetting {
    specifier: u32,
    value_size: usize,
    value: *const u8,
}

type DelegateDealloc = extern "C" fn(usize);
type DelegateMetric = extern "C" fn(usize) -> f64;

/// C ABI layout of `CTRunDelegateCallbacks`.
#[repr(C)]
#[derive(Clone, Copy)]
struct RunDelegateCallbacks {
    version: isize,
    dealloc: Option<DelegateDealloc>,
    get_ascent: Option<DelegateMetric>,
    get_descent: Option<DelegateMetric>,
    get_width: Option<DelegateMetric>,
}

/// Resolved paragraph layout settings stored on `CTParagraphStyleRef`.
#[derive(Clone)]
pub(super) struct ParagraphStyleState {
    pub(super) alignment: u8,
    pub(super) first_line_head_indent: f64,
    pub(super) head_indent: f64,
    pub(super) tail_indent: f64,
    pub(super) tab_stops: Id,
    pub(super) default_tab_interval: f64,
    pub(super) line_break_mode: u8,
    pub(super) line_height_multiple: f64,
    pub(super) maximum_line_height: f64,
    pub(super) minimum_line_height: f64,
    pub(super) line_spacing: f64,
    pub(super) paragraph_spacing: f64,
    pub(super) paragraph_spacing_before: f64,
    pub(super) base_writing_direction: i8,
    pub(super) maximum_line_spacing: f64,
    pub(super) minimum_line_spacing: f64,
    pub(super) line_spacing_adjustment: f64,
    pub(super) line_bounds_options: usize,
}

impl Default for ParagraphStyleState {
    fn default() -> Self {
        ParagraphStyleState {
            alignment: ALIGNMENT_NATURAL,
            first_line_head_indent: 0.0,
            head_indent: 0.0,
            tail_indent: 0.0,
            tab_stops: 0,
            default_tab_interval: 0.0,
            line_break_mode: 0,
            line_height_multiple: 0.0,
            maximum_line_height: 0.0,
            minimum_line_height: 0.0,
            line_spacing: 0.0,
            paragraph_spacing: 0.0,
            paragraph_spacing_before: 0.0,
            base_writing_direction: WRITING_DIRECTION_NATURAL,
            maximum_line_spacing: 0.0,
            minimum_line_spacing: 0.0,
            line_spacing_adjustment: 0.0,
            line_bounds_options: 0,
        }
    }
}

impl Drop for ParagraphStyleState {
    fn drop(&mut self) {
        if self.tab_stops != 0 {
            counted::release(self.tab_stops);
        }
    }
}

struct TextTabState {
    alignment: u8,
    location: f64,
    options: Id,
}

impl Drop for TextTabState {
    fn drop(&mut self) {
        if self.options != 0 {
            counted::release(self.options);
        }
    }
}

struct GlyphInfoState {
    glyph_name: Id,
    character_identifier: u16,
    character_collection: u16,
}

struct RunDelegateState {
    callbacks: RunDelegateCallbacks,
    context_pointer: usize,
}

impl Drop for RunDelegateState {
    fn drop(&mut self) {
        if let Some(dealloc) = self.callbacks.dealloc {
            dealloc(self.context_pointer);
        }
    }
}

static PARAGRAPH_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static TEXT_TAB_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static GLYPH_INFO_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static RUN_DELEGATE_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers `CTParagraphStyle*`, `CTTextTab*`, `CTGlyphInfo*`, and `CTRunDelegate*` C symbols.
pub(super) fn register(registry: &mut Registry) {
    ensure_paragraph_class();
    ensure_text_tab_class();
    ensure_glyph_info_class();
    ensure_run_delegate_class();
    for (name, function) in [
        ("CTParagraphStyleGetTypeID", paragraph_get_type_id as usize),
        ("CTParagraphStyleCreate", paragraph_create as usize),
        ("CTParagraphStyleCreateCopy", paragraph_create_copy as usize),
        (
            "CTParagraphStyleGetValueForSpecifier",
            paragraph_get_value_for_specifier as usize,
        ),
        ("CTTextTabGetTypeID", text_tab_get_type_id as usize),
        ("CTTextTabCreate", text_tab_create as usize),
        ("CTTextTabGetAlignment", text_tab_get_alignment as usize),
        ("CTTextTabGetLocation", text_tab_get_location as usize),
        ("CTTextTabGetOptions", text_tab_get_options as usize),
        ("CTGlyphInfoGetTypeID", glyph_info_get_type_id as usize),
        ("CTGlyphInfoCreateWithGlyphName", glyph_info_create_with_name as usize),
        ("CTGlyphInfoCreateWithGlyph", glyph_info_create_with_glyph as usize),
        (
            "CTGlyphInfoCreateWithCharacterIdentifier",
            glyph_info_create_with_character_id as usize,
        ),
        ("CTGlyphInfoGetGlyphName", glyph_info_get_name as usize),
        (
            "CTGlyphInfoGetCharacterIdentifier",
            glyph_info_get_character_id as usize,
        ),
        ("CTGlyphInfoGetCharacterCollection", glyph_info_get_collection as usize),
        ("CTRunDelegateGetTypeID", run_delegate_get_type_id as usize),
        ("CTRunDelegateCreate", run_delegate_create as usize),
        ("CTRunDelegateGetRefCon", run_delegate_get_context as usize),
    ] {
        registry.function(name, function);
    }
}

/// Returns the paragraph style state for `style`, or default settings when null/non-CT.
pub(super) fn paragraph_style_state(style: Id) -> ParagraphStyleState {
    let (class, _) = ensure_paragraph_class();
    if let Some(state) = object_state::<ParagraphStyleState>(style, class) {
        let copy = state.clone();
        if copy.tab_stops != 0 {
            counted::retain(copy.tab_stops);
        }
        return copy;
    }
    ParagraphStyleState::default()
}

/// A `CTTextAlignment` as an `NSTextAlignment`, which has right and center the other way round.
pub(super) fn on_screen_alignment(alignment: u8) -> isize {
    match alignment {
        ALIGNMENT_CENTER => 1,
        ALIGNMENT_RIGHT => 2,
        alignment => isize::from(alignment),
    }
}

/// Alignment and place of a `CTTextTab`, or of an `NSTextTab`.
pub(super) fn tab_place(tab: Id) -> (isize, f64) {
    let (class, _) = ensure_text_tab_class();
    match object_state::<TextTabState>(tab, class) {
        Some(state) => (on_screen_alignment(state.alignment), state.location),
        None => (runtime::send(tab, "alignment", &[]) as isize, ask(tab, "location")),
    }
}

/// Queries `(ascent, descent, width)` from a `CTRunDelegateRef`, returning `None` if invalid.
pub(super) fn run_delegate_metrics(delegate: Id) -> Option<(f64, f64, f64)> {
    let (class, _) = ensure_run_delegate_class();
    let state = object_state::<RunDelegateState>(delegate, class)?;
    let ascent = state
        .callbacks
        .get_ascent
        .map_or(0.0, |callback| callback(state.context_pointer));
    let descent = state
        .callbacks
        .get_descent
        .map_or(0.0, |callback| callback(state.context_pointer));
    let width = state
        .callbacks
        .get_width
        .map_or(0.0, |callback| callback(state.context_pointer));
    Some((ascent, descent, width))
}

/// Returns an override glyph index from a `CTGlyphInfoRef`, if valid.
pub(super) fn glyph_info_override_glyph(glyph_info: Id) -> Option<u16> {
    let (class, _) = ensure_glyph_info_class();
    let state = object_state::<GlyphInfoState>(glyph_info, class)?;
    Some(state.character_identifier)
}

fn ensure_paragraph_class() -> (Class, usize) {
    *PARAGRAPH_CLASS.get_or_init(|| define_counted_class("CTParagraphStyle"))
}

fn ensure_text_tab_class() -> (Class, usize) {
    *TEXT_TAB_CLASS.get_or_init(|| define_counted_class("CTTextTab"))
}

fn ensure_glyph_info_class() -> (Class, usize) {
    *GLYPH_INFO_CLASS.get_or_init(|| define_counted_class("CTGlyphInfo"))
}

fn ensure_run_delegate_class() -> (Class, usize) {
    *RUN_DELEGATE_CLASS.get_or_init(|| define_counted_class("CTRunDelegate"))
}

fn read_f64_setting(setting: ParagraphStyleSetting) -> Option<f64> {
    if setting.value.is_null() {
        return None;
    }
    if setting.value_size >= std::mem::size_of::<f64>() {
        Some(unsafe { std::ptr::read_unaligned(setting.value as *const f64) })
    } else if setting.value_size >= std::mem::size_of::<f32>() {
        Some(f64::from(unsafe {
            std::ptr::read_unaligned(setting.value as *const f32)
        }))
    } else {
        None
    }
}

fn write_value<ValueType: Copy>(buffer: *mut u8, buffer_size: usize, value: ValueType) -> bool {
    let needed = std::mem::size_of::<ValueType>();
    if buffer.is_null() || buffer_size < needed {
        return false;
    }
    unsafe { std::ptr::write_unaligned(buffer as *mut ValueType, value) };
    true
}

extern "C" fn paragraph_get_type_id() -> usize {
    ensure_paragraph_class().1
}

extern "C" fn paragraph_create(settings: *const ParagraphStyleSetting, setting_count: usize) -> Id {
    let mut state = ParagraphStyleState::default();
    if !settings.is_null() && setting_count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(settings, setting_count) };
        for &setting in slice {
            if setting.value.is_null() {
                continue;
            }
            match setting.specifier {
                SPECIFIER_ALIGNMENT if setting.value_size >= 1 => {
                    state.alignment = unsafe { *setting.value };
                }
                SPECIFIER_FIRST_LINE_HEAD_INDENT => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.first_line_head_indent = value;
                    }
                }
                SPECIFIER_HEAD_INDENT => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.head_indent = value;
                    }
                }
                SPECIFIER_TAIL_INDENT => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.tail_indent = value;
                    }
                }
                SPECIFIER_TAB_STOPS if setting.value_size >= std::mem::size_of::<Id>() => {
                    let array = unsafe { std::ptr::read_unaligned(setting.value as *const Id) };
                    if state.tab_stops != 0 {
                        counted::release(state.tab_stops);
                    }
                    state.tab_stops = if array != 0 {
                        let copied = collections::array_from(&collections::array_items(array));
                        counted::retain(copied);
                        copied
                    } else {
                        0
                    };
                }
                SPECIFIER_DEFAULT_TAB_INTERVAL => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.default_tab_interval = value;
                    }
                }
                SPECIFIER_LINE_BREAK_MODE if setting.value_size >= 1 => {
                    state.line_break_mode = unsafe { *setting.value };
                }
                SPECIFIER_LINE_HEIGHT_MULTIPLE => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.line_height_multiple = value;
                    }
                }
                SPECIFIER_MAX_LINE_HEIGHT => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.maximum_line_height = value;
                    }
                }
                SPECIFIER_MIN_LINE_HEIGHT => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.minimum_line_height = value;
                    }
                }
                SPECIFIER_LINE_SPACING => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.line_spacing = value;
                    }
                }
                SPECIFIER_PARAGRAPH_SPACING => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.paragraph_spacing = value;
                    }
                }
                SPECIFIER_PARAGRAPH_SPACING_BEFORE => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.paragraph_spacing_before = value;
                    }
                }
                SPECIFIER_BASE_WRITING_DIRECTION if setting.value_size >= 1 => {
                    state.base_writing_direction = unsafe { *(setting.value as *const i8) };
                }
                SPECIFIER_MAX_LINE_SPACING => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.maximum_line_spacing = value;
                    }
                }
                SPECIFIER_MIN_LINE_SPACING => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.minimum_line_spacing = value;
                    }
                }
                SPECIFIER_LINE_SPACING_ADJUSTMENT => {
                    if let Some(value) = read_f64_setting(setting) {
                        state.line_spacing_adjustment = value;
                    }
                }
                SPECIFIER_LINE_BOUNDS_OPTIONS if setting.value_size >= std::mem::size_of::<usize>() => {
                    state.line_bounds_options = unsafe { std::ptr::read_unaligned(setting.value as *const usize) };
                }
                _ => {}
            }
        }
    }
    let (class, _) = ensure_paragraph_class();
    make_counted_object(class, state)
}

extern "C" fn paragraph_create_copy(style: Id) -> Id {
    let copied = paragraph_style_state(style);
    let (class, _) = ensure_paragraph_class();
    make_counted_object(class, copied)
}

extern "C" fn paragraph_get_value_for_specifier(
    style: Id,
    specifier: u32,
    buffer_size: usize,
    buffer: *mut u8,
) -> bool {
    let (class, _) = ensure_paragraph_class();
    let Some(state) = object_state::<ParagraphStyleState>(style, class) else {
        return false;
    };
    match specifier {
        SPECIFIER_ALIGNMENT => write_value(buffer, buffer_size, state.alignment),
        SPECIFIER_FIRST_LINE_HEAD_INDENT => write_value(buffer, buffer_size, state.first_line_head_indent),
        SPECIFIER_HEAD_INDENT => write_value(buffer, buffer_size, state.head_indent),
        SPECIFIER_TAIL_INDENT => write_value(buffer, buffer_size, state.tail_indent),
        SPECIFIER_TAB_STOPS => {
            let tabs = if state.tab_stops != 0 {
                state.tab_stops
            } else {
                collections::array_from(&[])
            };
            write_value(buffer, buffer_size, tabs)
        }
        SPECIFIER_DEFAULT_TAB_INTERVAL => write_value(buffer, buffer_size, state.default_tab_interval),
        SPECIFIER_LINE_BREAK_MODE => write_value(buffer, buffer_size, state.line_break_mode),
        SPECIFIER_LINE_HEIGHT_MULTIPLE => write_value(buffer, buffer_size, state.line_height_multiple),
        SPECIFIER_MAX_LINE_HEIGHT => write_value(buffer, buffer_size, state.maximum_line_height),
        SPECIFIER_MIN_LINE_HEIGHT => write_value(buffer, buffer_size, state.minimum_line_height),
        SPECIFIER_LINE_SPACING => write_value(buffer, buffer_size, state.line_spacing),
        SPECIFIER_PARAGRAPH_SPACING => write_value(buffer, buffer_size, state.paragraph_spacing),
        SPECIFIER_PARAGRAPH_SPACING_BEFORE => write_value(buffer, buffer_size, state.paragraph_spacing_before),
        SPECIFIER_BASE_WRITING_DIRECTION => write_value(buffer, buffer_size, state.base_writing_direction),
        SPECIFIER_MAX_LINE_SPACING => write_value(buffer, buffer_size, state.maximum_line_spacing),
        SPECIFIER_MIN_LINE_SPACING => write_value(buffer, buffer_size, state.minimum_line_spacing),
        SPECIFIER_LINE_SPACING_ADJUSTMENT => write_value(buffer, buffer_size, state.line_spacing_adjustment),
        SPECIFIER_LINE_BOUNDS_OPTIONS => write_value(buffer, buffer_size, state.line_bounds_options),
        _ => false,
    }
}

extern "C" fn text_tab_get_type_id() -> usize {
    ensure_text_tab_class().1
}

extern "C" fn text_tab_create(alignment: u8, location: f64, options: Id) -> Id {
    let copied_options = if options != 0 && collections::is_dictionary(options) {
        let dictionary = collections::dictionary_from(&collections::dictionary_pairs(options));
        counted::retain(dictionary);
        dictionary
    } else {
        0
    };
    let (class, _) = ensure_text_tab_class();
    make_counted_object(
        class,
        TextTabState {
            alignment,
            location,
            options: copied_options,
        },
    )
}

extern "C" fn text_tab_get_alignment(tab: Id) -> u8 {
    let (class, _) = ensure_text_tab_class();
    object_state::<TextTabState>(tab, class).map_or(ALIGNMENT_LEFT, |state| state.alignment)
}

extern "C" fn text_tab_get_location(tab: Id) -> f64 {
    let (class, _) = ensure_text_tab_class();
    object_state::<TextTabState>(tab, class).map_or(0.0, |state| state.location)
}

extern "C" fn text_tab_get_options(tab: Id) -> Id {
    let (class, _) = ensure_text_tab_class();
    object_state::<TextTabState>(tab, class).map_or(0, |state| state.options)
}

extern "C" fn glyph_info_get_type_id() -> usize {
    ensure_glyph_info_class().1
}

extern "C" fn glyph_info_create_with_name(glyph_name: Id, font: Id, _base_string: Id) -> Id {
    if glyph_name == 0 || !string::is_string(glyph_name) {
        return 0;
    }
    let name_text = string::get(glyph_name);
    let glyph = super::font_metrics::glyph_id_for_name(font, &name_text);
    let (class, _) = ensure_glyph_info_class();
    make_counted_object(
        class,
        GlyphInfoState {
            glyph_name: string::make(&name_text),
            character_identifier: glyph,
            character_collection: 0,
        },
    )
}

extern "C" fn glyph_info_create_with_glyph(glyph: u16, _font: Id, _base_string: Id) -> Id {
    let (class, _) = ensure_glyph_info_class();
    make_counted_object(
        class,
        GlyphInfoState {
            glyph_name: 0,
            character_identifier: glyph,
            character_collection: 0,
        },
    )
}

extern "C" fn glyph_info_create_with_character_id(
    character_identifier: u16,
    character_collection: u16,
    _base_string: Id,
) -> Id {
    let (class, _) = ensure_glyph_info_class();
    make_counted_object(
        class,
        GlyphInfoState {
            glyph_name: 0,
            character_identifier,
            character_collection,
        },
    )
}

extern "C" fn glyph_info_get_name(glyph_info: Id) -> Id {
    let (class, _) = ensure_glyph_info_class();
    object_state::<GlyphInfoState>(glyph_info, class).map_or(0, |state| state.glyph_name)
}

extern "C" fn glyph_info_get_character_id(glyph_info: Id) -> u16 {
    let (class, _) = ensure_glyph_info_class();
    object_state::<GlyphInfoState>(glyph_info, class).map_or(0, |state| state.character_identifier)
}

extern "C" fn glyph_info_get_collection(glyph_info: Id) -> u16 {
    let (class, _) = ensure_glyph_info_class();
    object_state::<GlyphInfoState>(glyph_info, class).map_or(0, |state| state.character_collection)
}

extern "C" fn run_delegate_get_type_id() -> usize {
    ensure_run_delegate_class().1
}

extern "C" fn run_delegate_create(callbacks: *const RunDelegateCallbacks, context_pointer: usize) -> Id {
    if callbacks.is_null() {
        return 0;
    }
    let copied = unsafe { *callbacks };
    let (class, _) = ensure_run_delegate_class();
    make_counted_object(
        class,
        RunDelegateState {
            callbacks: copied,
            context_pointer,
        },
    )
}

extern "C" fn run_delegate_get_context(delegate: Id) -> usize {
    let (class, _) = ensure_run_delegate_class();
    object_state::<RunDelegateState>(delegate, class).map_or(0, |state| state.context_pointer)
}
