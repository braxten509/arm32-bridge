//! Unit tests for CoreText fonts, descriptors, paragraph styles, runs, lines, frames, and drawing.
//!
//! Used by `cargo test` via `core_text::core_text_tests`. Uses `loader::{run, symbols}`,
//! `apple::core_data::{collections, data, string}`, `apple::graphics::{drawing, geometry}`,
//! `apple::shared::counted`, and `apple_objects::runtime`.
//!
//! Main parts, in order: symbol lookup and test callback helpers, font/descriptor/table tests,
//! paragraph/tab/delegate tests, and line/frame/rendering tests.

use std::sync::atomic::{AtomicBool, Ordering};

use super::CfRange;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{self, new_path, path_rect};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::{run, symbols};

static DELEGATE_DEALLOCATED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct TestParagraphSetting {
    specifier: u32,
    value_size: usize,
    value: *const u8,
}

#[repr(C)]
struct TestRunDelegateCallbacks {
    version: isize,
    dealloc: Option<extern "C" fn(usize)>,
    get_ascent: Option<extern "C" fn(usize) -> f64>,
    get_descent: Option<extern "C" fn(usize) -> f64>,
    get_width: Option<extern "C" fn(usize) -> f64>,
}

fn symbol(name: &str) -> usize {
    symbols::lookup(&format!("_{name}"))
        .unwrap_or_else(|| panic!("missing symbol {name}"))
        .0
}

extern "C" fn test_delegate_dealloc(_context: usize) {
    DELEGATE_DEALLOCATED.store(true, Ordering::Relaxed);
}

extern "C" fn test_delegate_ascent(_context: usize) -> f64 {
    18.0
}

extern "C" fn test_delegate_descent(_context: usize) -> f64 {
    6.0
}

extern "C" fn test_delegate_width(_context: usize) -> f64 {
    24.0
}

fn make_attributed(text: &str, attributes: Id) -> Id {
    let instance = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    runtime::send(
        instance,
        "initWithString:attributes:",
        &[string::make(text), attributes],
    )
}

#[own_test]
fn core_text_fonts_descriptors_metrics_and_tables_work() {
    run::setup();
    let version: extern "C" fn() -> u32 = unsafe { std::mem::transmute(symbol("CTGetCoreTextVersion")) };
    assert!(version() >= 0x0005_0000);

    let font_key = unsafe { *(symbol("kCTFontAttributeName") as *const Id) };
    assert_eq!(string::get(font_key), "NSFont");
    let color_key = unsafe { *(symbol("kCTForegroundColorAttributeName") as *const Id) };
    assert_eq!(string::get(color_key), "CTForegroundColor");

    let create_font: extern "C" fn(Id, f64, *const Transform) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCreateWithName")) };
    let get_size: extern "C" fn(Id) -> f64 = unsafe { std::mem::transmute(symbol("CTFontGetSize")) };
    let get_ascent: extern "C" fn(Id) -> f64 = unsafe { std::mem::transmute(symbol("CTFontGetAscent")) };
    let get_descent: extern "C" fn(Id) -> f64 = unsafe { std::mem::transmute(symbol("CTFontGetDescent")) };
    let get_glyphs: extern "C" fn(Id, *const u16, *mut u16, isize) -> bool =
        unsafe { std::mem::transmute(symbol("CTFontGetGlyphsForCharacters")) };
    let get_advances: extern "C" fn(Id, u32, *const u16, *mut Size, isize) -> f64 =
        unsafe { std::mem::transmute(symbol("CTFontGetAdvancesForGlyphs")) };
    let copy_tables: extern "C" fn(Id, u32) -> Id = unsafe { std::mem::transmute(symbol("CTFontCopyAvailableTables")) };
    let copy_table: extern "C" fn(Id, u32, u32) -> Id = unsafe { std::mem::transmute(symbol("CTFontCopyTable")) };
    let copy_graphics: extern "C" fn(Id, *mut Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCopyGraphicsFont")) };
    let create_from_graphics: extern "C" fn(Id, f64, *const Transform, Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCreateWithGraphicsFont")) };
    let create_path: extern "C" fn(Id, u16, *const Transform) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCreatePathForGlyph")) };
    let create_collection: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCollectionCreateFromAvailableFonts")) };
    let matching_descriptors: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCollectionCreateMatchingFontDescriptors")) };
    let get_type_id: extern "C" fn() -> usize = unsafe { std::mem::transmute(symbol("CTFontGetTypeID")) };
    let cf_get_type_id: extern "C" fn(Id) -> usize = unsafe { std::mem::transmute(symbol("CFGetTypeID")) };

    let font = create_font(string::make("Helvetica"), 20.0, &IDENTITY);
    assert_ne!(font, 0);
    assert_eq!(cf_get_type_id(font), get_type_id());
    assert!((get_size(font) - 20.0).abs() < 1e-6);
    assert!(get_ascent(font) > 10.0);
    assert!(get_descent(font) > 1.0);

    let units: Vec<u16> = "Hi".encode_utf16().collect();
    let mut glyphs = [0u16; 2];
    assert!(get_glyphs(font, units.as_ptr(), glyphs.as_mut_ptr(), 2));
    assert_ne!(glyphs[0], 0);
    let mut advances = [Size::default(); 2];
    let total_advance = get_advances(font, 0, glyphs.as_ptr(), advances.as_mut_ptr(), 2);
    assert!(total_advance > 5.0);
    assert!(advances[0].width > 0.0);

    let tables = copy_tables(font, 0);
    assert!(!collections::array_items(tables).is_empty());
    let head_table = copy_table(font, u32::from_be_bytes(*b"head"), 0);
    assert!(data::bytes(head_table).len() >= 54);

    let mut copied_descriptor: Id = 0;
    let graphics_font = copy_graphics(font, &mut copied_descriptor);
    assert_ne!(graphics_font, 0);
    assert_ne!(copied_descriptor, 0);
    let round_tripped = create_from_graphics(graphics_font, 16.0, std::ptr::null(), 0);
    assert!((get_size(round_tripped) - 16.0).abs() < 1e-6);

    let glyph_path = create_path(font, glyphs[0], std::ptr::null());
    assert_ne!(glyph_path, 0);
    assert!(!drawing::path_is_empty(glyph_path));

    let collection = create_collection(0);
    let descriptors = matching_descriptors(collection);
    assert!(!collections::array_items(descriptors).is_empty());

    counted::release(descriptors);
    counted::release(collection);
    counted::release(round_tripped);
    counted::release(graphics_font);
    counted::release(copied_descriptor);
    counted::release(head_table);
    counted::release(tables);
    counted::release(font);
}

#[own_test]
fn core_text_paragraph_style_tabs_glyph_info_and_run_delegate_work() {
    run::setup();
    DELEGATE_DEALLOCATED.store(false, Ordering::Relaxed);

    let create_tab: extern "C" fn(u8, f64, Id) -> Id = unsafe { std::mem::transmute(symbol("CTTextTabCreate")) };
    let tab_location: extern "C" fn(Id) -> f64 = unsafe { std::mem::transmute(symbol("CTTextTabGetLocation")) };
    let create_style: extern "C" fn(*const TestParagraphSetting, usize) -> Id =
        unsafe { std::mem::transmute(symbol("CTParagraphStyleCreate")) };
    let get_value: extern "C" fn(Id, u32, usize, *mut u8) -> bool =
        unsafe { std::mem::transmute(symbol("CTParagraphStyleGetValueForSpecifier")) };
    let create_delegate: extern "C" fn(*const TestRunDelegateCallbacks, usize) -> Id =
        unsafe { std::mem::transmute(symbol("CTRunDelegateCreate")) };
    let delegate_context: extern "C" fn(Id) -> usize = unsafe { std::mem::transmute(symbol("CTRunDelegateGetRefCon")) };
    let create_line: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTLineCreateWithAttributedString")) };
    let line_bounds: extern "C" fn(Id, *mut f64, *mut f64, *mut f64) -> f64 =
        unsafe { std::mem::transmute(symbol("CTLineGetTypographicBounds")) };

    let tab = create_tab(2, 72.0, 0);
    assert!((tab_location(tab) - 72.0).abs() < 1e-6);

    let alignment: u8 = 2;
    let line_spacing: f64 = 4.5;
    let settings = [
        TestParagraphSetting {
            specifier: 0,
            value_size: 1,
            value: &alignment,
        },
        TestParagraphSetting {
            specifier: 10,
            value_size: std::mem::size_of::<f64>(),
            value: &line_spacing as *const f64 as *const u8,
        },
    ];
    let style = create_style(settings.as_ptr(), settings.len());
    let mut read_alignment = 0u8;
    let mut read_spacing = 0.0f64;
    assert!(get_value(style, 0, 1, &mut read_alignment));
    assert!(get_value(
        style,
        10,
        std::mem::size_of::<f64>(),
        &mut read_spacing as *mut f64 as *mut u8
    ));
    assert_eq!(read_alignment, 2);
    assert!((read_spacing - 4.5).abs() < 1e-6);

    let callbacks = TestRunDelegateCallbacks {
        version: 1,
        dealloc: Some(test_delegate_dealloc),
        get_ascent: Some(test_delegate_ascent),
        get_descent: Some(test_delegate_descent),
        get_width: Some(test_delegate_width),
    };
    let delegate = create_delegate(&callbacks, 0x1234);
    assert_eq!(delegate_context(delegate), 0x1234);

    let delegate_key = unsafe { *(symbol("kCTRunDelegateAttributeName") as *const Id) };
    let attributes = collections::dictionary_from(&[(delegate_key, delegate)]);
    let attributed = make_attributed("X", attributes);
    let line = create_line(attributed);
    let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
    let width = line_bounds(line, &mut ascent, &mut descent, &mut leading);
    assert!((width - 24.0).abs() < 1e-6);
    assert!((ascent - 18.0).abs() < 1e-6);
    assert!((descent - 6.0).abs() < 1e-6);

    // Verify CTRunDelegate dealloc callback fires when the last reference is released.
    let standalone_delegate = create_delegate(&callbacks, 0x5678);
    assert_eq!(delegate_context(standalone_delegate), 0x5678);
    counted::retain(standalone_delegate);
    counted::release(standalone_delegate);
    assert!(!DELEGATE_DEALLOCATED.load(Ordering::Relaxed));
    counted::release(standalone_delegate);
    assert!(DELEGATE_DEALLOCATED.load(Ordering::Relaxed));

    counted::release(line);
    counted::release(style);
    counted::release(tab);
    counted::release(delegate);
}

#[own_test]
fn core_text_lines_frames_hit_testing_and_rendering_work() {
    run::setup();
    let create_font: extern "C" fn(Id, f64, *const Transform) -> Id =
        unsafe { std::mem::transmute(symbol("CTFontCreateWithName")) };
    let create_line: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTLineCreateWithAttributedString")) };
    let create_truncated: extern "C" fn(Id, f64, u32, Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTLineCreateTruncatedLine")) };
    let create_justified: extern "C" fn(Id, f64, f64) -> Id =
        unsafe { std::mem::transmute(symbol("CTLineCreateJustifiedLine")) };
    let line_bounds: extern "C" fn(Id, *mut f64, *mut f64, *mut f64) -> f64 =
        unsafe { std::mem::transmute(symbol("CTLineGetTypographicBounds")) };
    let line_index: extern "C" fn(Id, Point) -> isize =
        unsafe { std::mem::transmute(symbol("CTLineGetStringIndexForPosition")) };
    let line_offset: extern "C" fn(Id, isize, *mut f64) -> f64 =
        unsafe { std::mem::transmute(symbol("CTLineGetOffsetForStringIndex")) };
    let create_framesetter: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTFramesetterCreateWithAttributedString")) };
    let suggest_size: extern "C" fn(Id, CfRange, Id, Size, *mut CfRange) -> Size =
        unsafe { std::mem::transmute(symbol("CTFramesetterSuggestFrameSizeWithConstraints")) };
    let create_frame: extern "C" fn(Id, CfRange, Id, Id) -> Id =
        unsafe { std::mem::transmute(symbol("CTFramesetterCreateFrame")) };
    let frame_lines: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(symbol("CTFrameGetLines")) };
    let frame_origins: extern "C" fn(Id, CfRange, *mut Point) =
        unsafe { std::mem::transmute(symbol("CTFrameGetLineOrigins")) };
    let frame_draw: extern "C" fn(Id, Id) = unsafe { std::mem::transmute(symbol("CTFrameDraw")) };

    let font_key = unsafe { *(symbol("kCTFontAttributeName") as *const Id) };
    let color_key = unsafe { *(symbol("kCTForegroundColorAttributeName") as *const Id) };
    let font = create_font(string::make("Helvetica"), 18.0, std::ptr::null());
    let white = drawing::make_color([1.0, 1.0, 1.0, 1.0]);
    let attributes = collections::dictionary_from(&[(font_key, font), (color_key, white)]);
    let attributed = make_attributed("Hello CoreText World", attributes);

    let line = create_line(attributed);
    let full_width = line_bounds(line, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    assert!(full_width > 50.0);

    let offset_at_5 = line_offset(line, 5, std::ptr::null_mut());
    assert!(offset_at_5 > 10.0);
    let hit = line_index(line, Point { x: offset_at_5, y: 0.0 });
    assert!((4..=6).contains(&hit));

    let ellipsis = create_line(make_attributed("...", attributes));
    let truncated = create_truncated(line, full_width * 0.5, 1, ellipsis);
    let truncated_width = line_bounds(
        truncated,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    );
    assert!(truncated_width <= full_width * 0.5 + 1.0);

    let justified = create_justified(line, 1.0, full_width + 40.0);
    let justified_width = line_bounds(
        justified,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    );
    assert!((justified_width - (full_width + 40.0)).abs() < 1e-3);

    let framesetter = create_framesetter(attributed);
    let mut fit_range = CfRange::default();
    let suggested = suggest_size(
        framesetter,
        CfRange { location: 0, length: 0 },
        0,
        Size {
            width: 80.0,
            height: 200.0,
        },
        &mut fit_range,
    );
    assert!(suggested.height > 20.0);
    assert_eq!(fit_range.length, 20);

    let path = new_path();
    path_rect(path, Rect::new(0.0, 0.0, 120.0, 80.0));
    let frame = create_frame(framesetter, CfRange { location: 0, length: 0 }, path, 0);
    let lines = frame_lines(frame);
    let line_count = collections::array_items(lines).len();
    assert!(line_count >= 2);
    let mut origins = vec![Point::default(); line_count];
    frame_origins(frame, CfRange { location: 0, length: 0 }, origins.as_mut_ptr());
    assert!(origins[0].y > origins[1].y);

    let context = drawing::test_begin_context(120.0, 80.0);
    frame_draw(frame, context);
    let pixels = drawing::test_end_context();
    assert!(pixels.iter().skip(3).step_by(4).any(|&alpha| alpha > 0));

    counted::release(frame);
    counted::release(framesetter);
    counted::release(justified);
    counted::release(truncated);
    counted::release(ellipsis);
    counted::release(line);
    counted::release(font);
}
