//! Comprehensive unit tests for extended CoreGraphics geometry, color, font, path, image, shading, and PDF APIs.
//!
//! Used by `cargo test` inside `drawing` to exercise the newly added 64-bit CoreGraphics symbols
//! through the real registered symbol table (`crate::loader::symbols`).
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::graphics::{drawing,
//! geometry}`, `crate::apple::shared::counted`, `crate::apple_objects`, and `crate::loader::{run,
//! symbols}`.
//!
//! Main parts, in order: symbol lookup helpers, geometry/color/font/path test, image/shading/layer/
//! context test, and PDF writer-to-parser-to-scanner round-trip test.

use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Once;

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::encode_png;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::{run, symbols};

static SETUP_ONCE: Once = Once::new();

fn ensure_setup() {
    SETUP_ONCE.call_once(run::setup);
}

fn function<FunctionType>(name: &str) -> FunctionType {
    ensure_setup();
    let (address, _) = symbols::lookup(&format!("_{name}")).unwrap_or_else(|| panic!("missing symbol {name}"));
    unsafe { std::mem::transmute_copy(&address) }
}

fn data_pointer<ValueType>(name: &str) -> *const ValueType {
    ensure_setup();
    let (address, _) = symbols::lookup(&format!("_{name}")).unwrap_or_else(|| panic!("missing data {name}"));
    address as *const ValueType
}

#[own_test]
fn core_graphics_geometry_colors_fonts_and_paths_work() {
    ensure_setup();

    // Geometry: CGRectInfinite, Divide, Intersection, Integral, Dictionary round-trip, AffineTransformMake.
    let infinite = unsafe { *data_pointer::<Rect>("CGRectInfinite") };
    let rect_is_infinite: extern "C" fn(Rect) -> bool = function("CGRectIsInfinite");
    let rect_is_null: extern "C" fn(Rect) -> bool = function("CGRectIsNull");
    let rect_intersection: extern "C" fn(Rect, Rect) -> Rect = function("CGRectIntersection");
    let rect_contains: extern "C" fn(Rect, Rect) -> bool = function("CGRectContainsRect");
    let rect_divide: extern "C" fn(Rect, *mut Rect, *mut Rect, f64, u32) = function("CGRectDivide");
    let rect_integral: extern "C" fn(Rect) -> Rect = function("CGRectIntegral");
    let rect_to_dictionary: extern "C" fn(Rect) -> Id = function("CGRectCreateDictionaryRepresentation");
    let rect_from_dictionary: extern "C" fn(Id, *mut Rect) -> bool = function("CGRectMakeWithDictionaryRepresentation");
    let make_transform: extern "C" fn(f64, f64, f64, f64, f64, f64) -> Transform = function("CGAffineTransformMake");
    let equal_transform: extern "C" fn(Transform, Transform) -> bool = function("CGAffineTransformEqualToTransform");

    assert!(rect_is_infinite(infinite));
    assert!(!rect_is_null(infinite));
    let first = Rect::new(0.0, 0.0, 20.0, 10.0);
    let second = Rect::new(5.0, 2.0, 25.0, 12.0);
    assert_eq!(rect_intersection(first, second), Rect::new(5.0, 2.0, 15.0, 8.0));
    assert!(rect_contains(first, Rect::new(2.0, 2.0, 10.0, 5.0)));
    let (mut slice, mut remainder) = (Rect::default(), Rect::default());
    rect_divide(first, &mut slice, &mut remainder, 6.0, 0);
    assert_eq!(slice, Rect::new(0.0, 0.0, 6.0, 10.0));
    assert_eq!(remainder, Rect::new(6.0, 0.0, 14.0, 10.0));
    assert_eq!(
        rect_integral(Rect::new(1.2, 2.8, 3.3, 4.4)),
        Rect::new(1.0, 2.0, 4.0, 6.0)
    );
    let dictionary = rect_to_dictionary(first);
    let mut decoded = Rect::default();
    assert!(rect_from_dictionary(dictionary, &mut decoded));
    assert_eq!(decoded, first);
    counted::release(dictionary);
    assert!(equal_transform(make_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0), IDENTITY));

    // Colors & ColorSpaces: CMYK, named sRGB, color copy/equal/space.
    let cmyk_space_function: extern "C" fn() -> Id = function("CGColorSpaceCreateDeviceCMYK");
    let space_by_name: extern "C" fn(Id) -> Id = function("CGColorSpaceCreateWithName");
    let space_model: extern "C" fn(Id) -> i32 = function("CGColorSpaceGetModel");
    let space_components_function: extern "C" fn(Id) -> usize = function("CGColorSpaceGetNumberOfComponents");
    let color_create: extern "C" fn(Id, *const f64) -> Id = function("CGColorCreate");
    let color_copy_alpha: extern "C" fn(Id, f64) -> Id = function("CGColorCreateCopyWithAlpha");
    let color_equal: extern "C" fn(Id, Id) -> bool = function("CGColorEqualToColor");
    let color_get_alpha: extern "C" fn(Id) -> f64 = function("CGColorGetAlpha");
    let color_get_space: extern "C" fn(Id) -> Id = function("CGColorGetColorSpace");

    let cmyk = cmyk_space_function();
    assert_eq!(space_model(cmyk), 2);
    assert_eq!(space_components_function(cmyk), 4);
    let srgb_name = unsafe { *data_pointer::<Id>("kCGColorSpaceSRGB") };
    let srgb = space_by_name(srgb_name);
    assert_eq!(space_model(srgb), 1);
    let cyan_cmyk = [1.0, 0.0, 0.0, 0.0, 1.0];
    let color = color_create(cmyk, cyan_cmyk.as_ptr());
    assert_eq!(color_get_space(color), cmyk);
    let half_alpha = color_copy_alpha(color, 0.5);
    assert!((color_get_alpha(half_alpha) - 0.5).abs() < 1e-6);
    assert!(!color_equal(color, half_alpha));

    // CGFont creation, metrics, SFNT tables, glyph lookup.
    let font_by_name: extern "C" fn(Id) -> Id = function("CGFontCreateWithFontName");
    let font_units: extern "C" fn(Id) -> i32 = function("CGFontGetUnitsPerEm");
    let font_glyphs: extern "C" fn(Id) -> usize = function("CGFontGetNumberOfGlyphs");
    let font_tables: extern "C" fn(Id) -> Id = function("CGFontCopyTableTags");
    let font_glyph_for_name: extern "C" fn(Id, Id) -> u16 = function("CGFontGetGlyphWithGlyphName");
    let font_advances: extern "C" fn(Id, *const u16, usize, *mut i32) -> bool = function("CGFontGetGlyphAdvances");
    let font_release: extern "C" fn(Id) = function("CGFontRelease");

    let font = font_by_name(string::make("Helvetica"));
    assert_ne!(font, 0);
    assert!(font_units(font) > 0);
    let tags = font_tables(font);
    assert_ne!(tags, 0);
    counted::release(tags);
    if font_glyphs(font) > 0 {
        let glyph_letter = font_glyph_for_name(font, string::make("A"));
        assert_ne!(glyph_letter, 0);
        let mut advance = 0i32;
        assert!(font_advances(font, &glyph_letter, 1, &mut advance));
        assert!(advance > 0);
    }
    font_release(font);

    // CGPath: CreateWithRect, IsRect, Dashed, Apply.
    let path_rect_function: extern "C" fn(Rect, *const Transform) -> Id = function("CGPathCreateWithRect");
    let path_is_rect: extern "C" fn(Id, *mut Rect) -> bool = function("CGPathIsRect");
    let path_dash: extern "C" fn(Id, *const Transform, f64, *const f64, usize) -> Id =
        function("CGPathCreateCopyByDashingPath");
    let path_apply_function: extern "C" fn(Id, usize, Option<extern "C" fn(usize, *const u8)>) =
        function("CGPathApply");
    let path_equal: extern "C" fn(Id, Id) -> bool = function("CGPathEqualToPath");

    let rect_path = path_rect_function(Rect::new(2.0, 3.0, 10.0, 8.0), std::ptr::null());
    let mut detected = Rect::default();
    assert!(path_is_rect(rect_path, &mut detected));
    assert_eq!(detected, Rect::new(2.0, 3.0, 10.0, 8.0));
    let lengths = [2.0, 2.0];
    let dashed = path_dash(rect_path, std::ptr::null(), 0.0, lengths.as_ptr(), lengths.len());
    assert!(!path_equal(rect_path, dashed));

    static APPLIED_COUNT: AtomicUsize = AtomicUsize::new(0);
    static SAW_CUBIC: AtomicBool = AtomicBool::new(false);
    extern "C" fn count_elements(_info: usize, element: *const u8) {
        APPLIED_COUNT.fetch_add(1, Ordering::Relaxed);
        let kind = unsafe { *(element as *const i32) };
        if kind == 3 {
            SAW_CUBIC.store(true, Ordering::Relaxed);
        }
    }
    APPLIED_COUNT.store(0, Ordering::Relaxed);
    path_apply_function(rect_path, 0, Some(count_elements));
    assert_eq!(APPLIED_COUNT.load(Ordering::Relaxed), 5);

    // Curve-preserving CGPathApply and control-point vs tight bounding boxes.
    let path_mutable: extern "C" fn() -> Id = function("CGPathCreateMutable");
    let path_move: extern "C" fn(Id, *const Transform, f64, f64) = function("CGPathMoveToPoint");
    let path_curve: extern "C" fn(Id, *const Transform, f64, f64, f64, f64, f64, f64) =
        function("CGPathAddCurveToPoint");
    let path_box: extern "C" fn(Id) -> Rect = function("CGPathGetBoundingBox");
    let path_tight_box: extern "C" fn(Id) -> Rect = function("CGPathGetPathBoundingBox");
    let curve_path = path_mutable();
    path_move(curve_path, std::ptr::null(), 0.0, 0.0);
    path_curve(curve_path, std::ptr::null(), 0.0, 100.0, 100.0, 100.0, 100.0, 0.0);
    SAW_CUBIC.store(false, Ordering::Relaxed);
    path_apply_function(curve_path, 0, Some(count_elements));
    assert!(SAW_CUBIC.load(Ordering::Relaxed));
    assert!(path_box(curve_path).size.height > path_tight_box(curve_path).size.height);
}

#[own_test]
fn core_graphics_images_shading_layers_and_context_extras_work() {
    ensure_setup();

    // PNG DataProvider -> CGImageCreateWithPNGDataProvider -> Crop.
    let png = encode_png(4, 4, &[255, 0, 0, 255].repeat(16), true).expect("png");
    let cf_data = data::make(&png);
    let provider_from_data: extern "C" fn(Id) -> Id = function("CGDataProviderCreateWithCFData");
    let image_from_png: extern "C" fn(Id, *const f64, bool, i32) -> Id = function("CGImageCreateWithPNGDataProvider");
    let image_crop: extern "C" fn(Id, Rect) -> Id = function("CGImageCreateWithImageInRect");
    let image_width: extern "C" fn(Id) -> usize = function("CGImageGetWidth");
    let image_height: extern "C" fn(Id) -> usize = function("CGImageGetHeight");
    let image_interpolate: extern "C" fn(Id) -> bool = function("CGImageGetShouldInterpolate");
    let image_intent: extern "C" fn(Id) -> i32 = function("CGImageGetRenderingIntent");

    let provider = provider_from_data(cf_data);
    let decoded = image_from_png(provider, std::ptr::null(), false, 2);
    assert_ne!(decoded, 0);
    assert_eq!(image_width(decoded), 4);
    assert_eq!(image_height(decoded), 4);
    assert!(!image_interpolate(decoded));
    assert_eq!(image_intent(decoded), 2);
    let cropped = image_crop(decoded, Rect::new(1.0, 1.0, 2.0, 3.0));
    assert_eq!(image_width(cropped), 2);
    assert_eq!(image_height(cropped), 3);
    counted::release(cropped);
    counted::release(decoded);
    counted::release(provider);

    // CGBitmapContextCreateWithData release callback fires on release + CGShading + CGLayer.
    static RELEASED: AtomicBool = AtomicBool::new(false);
    extern "C" fn release_pixels(_info: usize, _data: *mut u8) {
        RELEASED.store(true, Ordering::Relaxed);
    }
    #[repr(C)]
    struct FunctionCallbacks {
        version: u32,
        evaluate: Option<extern "C" fn(usize, *const f64, *mut f64)>,
        release: Option<extern "C" fn(usize)>,
    }
    extern "C" fn linear_ramp(info: usize, input: *const f64, output: *mut f64) {
        // Reentrantly query CTM on the target context to verify lock-free shading evaluation.
        if info != 0 {
            let get_ctm: extern "C" fn(Id) -> Transform = function("CGContextGetCTM");
            let _ = get_ctm(info);
        }
        let progress = unsafe { *input };
        unsafe {
            *output.add(0) = progress;
            *output.add(1) = 0.0;
            *output.add(2) = 1.0 - progress;
            *output.add(3) = 1.0;
        }
    }

    let rgb_space: extern "C" fn() -> Id = function("CGColorSpaceCreateDeviceRGB");
    let create_with_data: extern "C" fn(
        *mut u8,
        usize,
        usize,
        usize,
        usize,
        Id,
        u32,
        Option<extern "C" fn(usize, *mut u8)>,
        usize,
    ) -> Id = function("CGBitmapContextCreateWithData");
    let get_alpha_info: extern "C" fn(Id) -> u32 = function("CGBitmapContextGetAlphaInfo");
    let function_create: extern "C" fn(usize, usize, *const f64, usize, *const f64, *const FunctionCallbacks) -> Id =
        function("CGFunctionCreate");
    let shading_axial: extern "C" fn(Id, Point, Point, Id, bool, bool) -> Id = function("CGShadingCreateAxial");
    let draw_shading: extern "C" fn(Id, Id) = function("CGContextDrawShading");
    let layer_create: extern "C" fn(Id, Size, Id) -> Id = function("CGLayerCreateWithContext");
    let layer_context: extern "C" fn(Id) -> Id = function("CGLayerGetContext");
    let draw_layer: extern "C" fn(Id, Point, Id) = function("CGContextDrawLayerAtPoint");
    let fill_rect: extern "C" fn(Id, Rect) = function("CGContextFillRect");
    let set_cmyk: extern "C" fn(Id, f64, f64, f64, f64, f64) = function("CGContextSetCMYKFillColor");
    let set_quality: extern "C" fn(Id, i32) = function("CGContextSetInterpolationQuality");
    let get_quality: extern "C" fn(Id) -> i32 = function("CGContextGetInterpolationQuality");

    let space = rgb_space();
    let mut pixels = vec![0u8; 8 * 8 * 4];
    RELEASED.store(false, Ordering::Relaxed);
    let context = create_with_data(pixels.as_mut_ptr(), 8, 8, 8, 32, space, 1, Some(release_pixels), 0);
    assert_ne!(context, 0);
    assert_eq!(get_alpha_info(context), 1);
    set_quality(context, 3);
    assert_eq!(get_quality(context), 3);

    let domain = [0.0, 1.0];
    let range = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0];
    let callbacks = FunctionCallbacks {
        version: 0,
        evaluate: Some(linear_ramp),
        release: None,
    };
    let ramp = function_create(context, 1, domain.as_ptr(), 4, range.as_ptr(), &callbacks);
    let shading = shading_axial(
        space,
        Point { x: 0.0, y: 0.0 },
        Point { x: 8.0, y: 0.0 },
        ramp,
        true,
        true,
    );
    draw_shading(context, shading);
    assert!(pixels[2] > pixels[0]);
    assert!(pixels[7 * 4] > pixels[7 * 4 + 2]);

    let layer = layer_create(
        context,
        Size {
            width: 4.0,
            height: 4.0,
        },
        0,
    );
    assert_ne!(layer, 0);
    let layer_canvas = layer_context(layer);
    set_cmyk(layer_canvas, 0.0, 1.0, 1.0, 0.0, 1.0);
    fill_rect(layer_canvas, Rect::new(0.0, 0.0, 4.0, 4.0));
    draw_layer(context, Point { x: 0.0, y: 0.0 }, layer);
    assert!(pixels[7 * 32] > 200);

    counted::release(layer);
    counted::release(shading);
    counted::release(ramp);
    counted::release(context);
    assert!(RELEASED.load(Ordering::Relaxed));
}

#[own_test]
fn core_graphics_pdf_context_document_and_scanner_round_trip() {
    ensure_setup();

    let cf_data_mutable: extern "C" fn(Id, isize) -> Id = function("CFDataCreateMutable");
    let consumer_create: extern "C" fn(Id) -> Id = function("CGDataConsumerCreateWithCFData");
    let pdf_context_create: extern "C" fn(Id, *const Rect, Id) -> Id = function("CGPDFContextCreate");
    let pdf_begin_page: extern "C" fn(Id, Id) = function("CGPDFContextBeginPage");
    let pdf_end_page: extern "C" fn(Id) = function("CGPDFContextEndPage");
    let pdf_close: extern "C" fn(Id) = function("CGPDFContextClose");
    let provider_from_data: extern "C" fn(Id) -> Id = function("CGDataProviderCreateWithCFData");
    let document_create: extern "C" fn(Id) -> Id = function("CGPDFDocumentCreateWithProvider");
    let document_version: extern "C" fn(Id, *mut i32, *mut i32) = function("CGPDFDocumentGetVersion");
    let document_pages: extern "C" fn(Id) -> usize = function("CGPDFDocumentGetNumberOfPages");
    let document_get_page: extern "C" fn(Id, usize) -> Id = function("CGPDFDocumentGetPage");
    let document_get_info: extern "C" fn(Id) -> Id = function("CGPDFDocumentGetInfo");
    let page_box: extern "C" fn(Id, i32) -> Rect = function("CGPDFPageGetBoxRect");
    let dictionary_get_string: extern "C" fn(Id, *const c_char, *mut Id) -> bool = function("CGPDFDictionaryGetString");
    let pdf_string_text: extern "C" fn(Id) -> Id = function("CGPDFStringCopyTextString");

    let set_rgb_fill: extern "C" fn(Id, f64, f64, f64, f64) = function("CGContextSetRGBFillColor");
    let fill_rect: extern "C" fn(Id, Rect) = function("CGContextFillRect");
    let draw_pdf_page: extern "C" fn(Id, Id) = function("CGContextDrawPDFPage");
    let bitmap_create: extern "C" fn(*mut u8, usize, usize, usize, usize, Id, u32) -> Id =
        function("CGBitmapContextCreate");
    let rgb_space: extern "C" fn() -> Id = function("CGColorSpaceCreateDeviceRGB");
    let page_retain: extern "C" fn(Id) -> Id = function("CGPDFPageRetain");
    let page_release: extern "C" fn(Id) = function("CGPDFPageRelease");
    let page_get_document: extern "C" fn(Id) -> Id = function("CGPDFPageGetDocument");

    let out_data = cf_data_mutable(0, 0);
    let consumer = consumer_create(out_data);
    let media_box = Rect::new(0.0, 0.0, 32.0, 32.0);
    let title_key = unsafe { *data_pointer::<Id>("kCGPDFContextTitle") };
    let auxiliary = collections::dictionary_from(&[(title_key, string::make("Bridge PDF"))]);
    let pdf_context = pdf_context_create(consumer, &media_box, auxiliary);
    assert_ne!(pdf_context, 0);
    pdf_begin_page(pdf_context, 0);
    set_rgb_fill(pdf_context, 1.0, 0.0, 0.0, 1.0);
    fill_rect(pdf_context, media_box);
    pdf_end_page(pdf_context);
    pdf_begin_page(pdf_context, 0);
    pdf_end_page(pdf_context);
    pdf_close(pdf_context);
    counted::release(pdf_context);
    counted::release(consumer);

    // Feed generated %PDF-1.4 bytes right back into CGPDFDocument and draw page 1 onto a bitmap.
    let provider = provider_from_data(out_data);
    let document = document_create(provider);
    assert_ne!(document, 0);
    let (mut major, mut minor) = (0, 0);
    document_version(document, &mut major, &mut minor);
    assert_eq!((major, minor), (1, 4));
    assert_eq!(document_pages(document), 2);
    let first_page = document_get_page(document, 1);
    assert_eq!(page_box(first_page, 0), media_box);
    let mut rendered = vec![0u8; 32 * 32 * 4];
    let target = bitmap_create(rendered.as_mut_ptr(), 32, 32, 8, 32 * 4, rgb_space(), 1);
    draw_pdf_page(target, first_page);
    assert!(rendered[0] > 200 && rendered[1] < 30 && rendered[2] < 30);
    counted::release(target);
    let info = document_get_info(document);
    let mut title_pdf_string = 0usize;
    assert!(dictionary_get_string(info, c"Title".as_ptr(), &mut title_pdf_string));
    let title_cf = pdf_string_text(title_pdf_string);
    assert_eq!(string::get(title_cf), "Bridge PDF");
    counted::release(title_cf);
    // Retained page outliving its document must not return a freed document pointer.
    page_retain(first_page);
    assert_eq!(page_get_document(first_page), document);
    counted::release(document);
    assert_eq!(page_get_document(first_page), 0);
    page_release(first_page);
    counted::release(provider);
    counted::release(out_data);

    // Exercise CGPDFContentStream + CGPDFOperatorTable + CGPDFScanner on a synthetic stream.
    let synthetic_pdf = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [ 3 0 R ] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 100 100 ] /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 16 >>\nstream\n42 /Hello MYOP\nendstream\nendobj\n\
trailer\n<< /Root 1 0 R >>\n%%EOF\n";
    let synthetic_provider = provider_from_data(data::make(synthetic_pdf));
    let synthetic_document = document_create(synthetic_provider);
    let synthetic_page = document_get_page(synthetic_document, 1);
    let content_stream_create: extern "C" fn(Id) -> Id = function("CGPDFContentStreamCreateWithPage");
    let table_create: extern "C" fn() -> Id = function("CGPDFOperatorTableCreate");
    let table_set: extern "C" fn(Id, *const c_char, Option<extern "C" fn(Id, usize)>) =
        function("CGPDFOperatorTableSetCallback");
    let scanner_create: extern "C" fn(Id, Id, usize) -> Id = function("CGPDFScannerCreate");
    let scanner_scan: extern "C" fn(Id) -> bool = function("CGPDFScannerScan");

    static SAW_NUMBER: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn handle_custom_operator(scanner: Id, _info: usize) {
        let pop_name: extern "C" fn(Id, *mut *const c_char) -> bool = function("CGPDFScannerPopName");
        let pop_integer: extern "C" fn(Id, *mut isize) -> bool = function("CGPDFScannerPopInteger");
        let mut name_pointer = std::ptr::null();
        let mut number = 0isize;
        if pop_name(scanner, &mut name_pointer) && !name_pointer.is_null() {
            let name = unsafe { CStr::from_ptr(name_pointer) }.to_str().unwrap_or("");
            if name == "Hello" && pop_integer(scanner, &mut number) {
                SAW_NUMBER.store(number as usize, Ordering::Relaxed);
            }
        }
    }

    let content_stream = content_stream_create(synthetic_page);
    let operator_table = table_create();
    table_set(operator_table, c"MYOP".as_ptr(), Some(handle_custom_operator));
    let scanner = scanner_create(content_stream, operator_table, 0);
    SAW_NUMBER.store(0, Ordering::Relaxed);
    assert!(scanner_scan(scanner));
    assert_eq!(SAW_NUMBER.load(Ordering::Relaxed), 42);
    counted::release(scanner);
    counted::release(operator_table);
    counted::release(content_stream);
    counted::release(synthetic_document);
    counted::release(synthetic_provider);
}
