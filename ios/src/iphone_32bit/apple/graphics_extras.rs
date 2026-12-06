//! Core Graphics 32-bit array, float-slice, and geometry-pointer bridges for ARMv7 iPhone games.
//!
//! Used by `apple::register`. Bridges the CoreGraphics functions whose 32-bit `CGFloat[]`,
//! `CGPoint[]`, `CGSize[]`, `CGRect[]`, or `const CGRect *` parameter layouts differ from 64-bit.
//!
//! Uses `crate::apple::graphics::geometry`, `arm32_bridge::engine::runtime`, and
//! `super::{host_fn, object_to_guest, object_to_host, GuestStruct}`.
//!
//! Main parts, in order: guest stride constants, public `register` for all 20 array/pointer
//! bridges, and private guest float/geometry read/write helpers.

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::graphics::drawing::{context_color_component_count, pattern_is_colored};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};

use super::{host_fn, object_to_guest, object_to_host, GuestStruct};

const GUEST_WORD_STRIDE: u32 = 4;
const GUEST_POINT_STRIDE: u32 = 8;
const GUEST_SIZE_STRIDE: u32 = 8;
const GUEST_RECT_STRIDE: u32 = 16;
const CALIBRATED_WHITE_POINT_FLOATS: usize = 3;
const CALIBRATED_MATRIX_FLOATS: usize = 9;
const LAB_RANGE_FLOATS: usize = 4;
const MAX_MASKING_COMPONENTS: usize = 8;
const MAX_COLOR_COMPONENTS: usize = 16;

/// Registers the 20 array-layout and float-slice 32-bit CoreGraphics bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "CGColorCreate",
        handler!(|uc, args| {
            let (space, components) = (object_to_host(args.u32()), args.u32());
            type CreateFn = unsafe extern "C" fn(usize, *const f64) -> usize;
            let Some(create) = host_fn!("CGColorCreate": CreateFn) else {
                return super::no_host_function(uc, "CGColorCreate");
            };
            let count = color_space_components(space)
                .saturating_add(1)
                .min(MAX_COLOR_COMPONENTS);
            if count <= 1 || components == 0 {
                return Ret::U32(0);
            }
            let host_values = read_optional_floats(components, count);
            let pointer = host_values.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
            Ret::U32(object_to_guest(unsafe { create(space, pointer) }))
        }),
    );

    function(
        "CGContextSetFillColor",
        handler!(|uc, args| forward_context_color(uc, args, "CGContextSetFillColor", true)),
    );
    function(
        "CGContextSetStrokeColor",
        handler!(|uc, args| forward_context_color(uc, args, "CGContextSetStrokeColor", false)),
    );

    function(
        "CGColorCreateWithPattern",
        handler!(|uc, args| {
            let (space, pattern, components) = (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
            type CreateFn = unsafe extern "C" fn(usize, usize, *const f64) -> usize;
            let Some(create) = host_fn!("CGColorCreateWithPattern": CreateFn) else {
                return super::no_host_function(uc, "CGColorCreateWithPattern");
            };
            let count = pattern_space_component_count(space);
            let host_values = read_optional_floats(components, count);
            let pointer = host_values.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
            Ret::U32(object_to_guest(unsafe { create(space, pattern, pointer) }))
        }),
    );

    function(
        "CGColorSpaceCreateCalibratedGray",
        handler!(|uc, args| {
            let (white_point, black_point, gamma) = (args.u32(), args.u32(), f64::from(args.f32()));
            type CreateFn = unsafe extern "C" fn(*const f64, *const f64, f64) -> usize;
            let Some(create) = host_fn!("CGColorSpaceCreateCalibratedGray": CreateFn) else {
                return super::no_host_function(uc, "CGColorSpaceCreateCalibratedGray");
            };
            let white = read_optional_floats(white_point, CALIBRATED_WHITE_POINT_FLOATS);
            let black = read_optional_floats(black_point, CALIBRATED_WHITE_POINT_FLOATS);
            let result = unsafe {
                create(
                    white.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    black.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    gamma,
                )
            };
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CGColorSpaceCreateCalibratedRGB",
        handler!(|uc, args| {
            let (white_point, black_point, gamma, matrix) = (args.u32(), args.u32(), args.u32(), args.u32());
            type CreateFn = unsafe extern "C" fn(*const f64, *const f64, *const f64, *const f64) -> usize;
            let Some(create) = host_fn!("CGColorSpaceCreateCalibratedRGB": CreateFn) else {
                return super::no_host_function(uc, "CGColorSpaceCreateCalibratedRGB");
            };
            let white = read_optional_floats(white_point, CALIBRATED_WHITE_POINT_FLOATS);
            let black = read_optional_floats(black_point, CALIBRATED_WHITE_POINT_FLOATS);
            let gamma_vec = read_optional_floats(gamma, CALIBRATED_WHITE_POINT_FLOATS);
            let matrix_vec = read_optional_floats(matrix, CALIBRATED_MATRIX_FLOATS);
            let result = unsafe {
                create(
                    white.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    black.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    gamma_vec.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    matrix_vec.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                )
            };
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CGColorSpaceCreateICCBased",
        handler!(|uc, args| {
            let (count, range, profile, alternate) = (
                args.u32() as usize,
                args.u32(),
                object_to_host(args.u32()),
                object_to_host(args.u32()),
            );
            type CreateFn = unsafe extern "C" fn(usize, *const f64, usize, usize) -> usize;
            let Some(create) = host_fn!("CGColorSpaceCreateICCBased": CreateFn) else {
                return super::no_host_function(uc, "CGColorSpaceCreateICCBased");
            };
            let range_vec = read_optional_floats(range, count.min(MAX_MASKING_COMPONENTS) * 2);
            let result = unsafe {
                create(
                    count,
                    range_vec.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    profile,
                    alternate,
                )
            };
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CGColorSpaceCreateLab",
        handler!(|uc, args| {
            let (white_point, black_point, range) = (args.u32(), args.u32(), args.u32());
            type CreateFn = unsafe extern "C" fn(*const f64, *const f64, *const f64) -> usize;
            let Some(create) = host_fn!("CGColorSpaceCreateLab": CreateFn) else {
                return super::no_host_function(uc, "CGColorSpaceCreateLab");
            };
            let white = read_optional_floats(white_point, CALIBRATED_WHITE_POINT_FLOATS);
            let black = read_optional_floats(black_point, CALIBRATED_WHITE_POINT_FLOATS);
            let range_vec = read_optional_floats(range, LAB_RANGE_FLOATS);
            let result = unsafe {
                create(
                    white.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    black.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    range_vec.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                )
            };
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CGContextAddLines",
        handler!(|uc, args| {
            let (context, points, count) = (object_to_host(args.u32()), args.u32(), args.u32() as usize);
            type AddLinesFn = unsafe extern "C" fn(usize, *const Point, usize);
            let Some(add_lines) = host_fn!("CGContextAddLines": AddLinesFn) else {
                return super::no_host_function(uc, "CGContextAddLines");
            };
            if points == 0 || count == 0 {
                return Ret::Void;
            }
            let host_points = read_guest_points(points, count);
            unsafe { add_lines(context, host_points.as_ptr(), count) };
            Ret::Void
        }),
    );

    function(
        "CGContextAddRects",
        handler!(|uc, args| forward_context_rects(uc, args, "CGContextAddRects")),
    );
    function(
        "CGContextClipToRects",
        handler!(|uc, args| forward_context_rects(uc, args, "CGContextClipToRects")),
    );
    function(
        "CGContextFillRects",
        handler!(|uc, args| forward_context_rects(uc, args, "CGContextFillRects")),
    );

    function(
        "CGContextBeginPage",
        handler!(|uc, args| {
            let (context, media_box_addr) = (object_to_host(args.u32()), args.u32());
            type BeginPageFn = unsafe extern "C" fn(usize, *const Rect);
            let Some(begin_page) = host_fn!("CGContextBeginPage": BeginPageFn) else {
                return super::no_host_function(uc, "CGContextBeginPage");
            };
            let rect = (media_box_addr != 0).then(|| read_guest_rect(media_box_addr));
            let pointer = rect.as_ref().map_or(std::ptr::null(), |value| value as *const Rect);
            unsafe { begin_page(context, pointer) };
            Ret::Void
        }),
    );

    function(
        "CGContextSetFillPattern",
        handler!(|uc, args| forward_context_pattern(uc, args, "CGContextSetFillPattern", true)),
    );
    function(
        "CGContextSetStrokePattern",
        handler!(|uc, args| forward_context_pattern(uc, args, "CGContextSetStrokePattern", false)),
    );

    function(
        "CGContextShowGlyphsAtPositions",
        handler!(|uc, args| {
            let (context, glyphs, positions, count) =
                (object_to_host(args.u32()), args.u32(), args.u32(), args.u32() as usize);
            type ShowFn = unsafe extern "C" fn(usize, *const u16, *const Point, usize);
            let Some(show) = host_fn!("CGContextShowGlyphsAtPositions": ShowFn) else {
                return super::no_host_function(uc, "CGContextShowGlyphsAtPositions");
            };
            if glyphs == 0 || positions == 0 || count == 0 {
                return Ret::Void;
            }
            let host_positions = read_guest_points(positions, count);
            unsafe {
                show(
                    context,
                    mem().host_or_null(glyphs) as *const u16,
                    host_positions.as_ptr(),
                    count,
                )
            };
            Ret::Void
        }),
    );

    function(
        "CGContextShowGlyphsWithAdvances",
        handler!(|uc, args| {
            let (context, glyphs, advances, count) =
                (object_to_host(args.u32()), args.u32(), args.u32(), args.u32() as usize);
            type ShowFn = unsafe extern "C" fn(usize, *const u16, *const Size, usize);
            let Some(show) = host_fn!("CGContextShowGlyphsWithAdvances": ShowFn) else {
                return super::no_host_function(uc, "CGContextShowGlyphsWithAdvances");
            };
            if glyphs == 0 || advances == 0 || count == 0 {
                return Ret::Void;
            }
            let host_advances = read_guest_sizes(advances, count);
            unsafe {
                show(
                    context,
                    mem().host_or_null(glyphs) as *const u16,
                    host_advances.as_ptr(),
                    count,
                )
            };
            Ret::Void
        }),
    );

    function(
        "CGFontGetGlyphBBoxes",
        handler!(|uc, args| {
            let (font, glyphs, count, bboxes) =
                (object_to_host(args.u32()), args.u32(), args.u32() as usize, args.u32());
            type BBoxesFn = unsafe extern "C" fn(usize, *const u16, usize, *mut Rect) -> u8;
            let Some(get_bboxes) = host_fn!("CGFontGetGlyphBBoxes": BBoxesFn) else {
                return super::no_host_function(uc, "CGFontGetGlyphBBoxes");
            };
            if count == 0 {
                return Ret::U32(1);
            }
            if glyphs == 0 || bboxes == 0 {
                return Ret::U32(0);
            }
            let mut host_rects = vec![Rect::default(); count];
            let ok = unsafe {
                get_bboxes(
                    font,
                    mem().host_or_null(glyphs) as *const u16,
                    count,
                    host_rects.as_mut_ptr(),
                )
            };
            if ok != 0 {
                for (index, rect) in host_rects.iter().enumerate() {
                    rect.write_guest(bboxes + index as u32 * GUEST_RECT_STRIDE);
                }
            }
            Ret::U32(u32::from(ok != 0))
        }),
    );

    function(
        "CGImageCreateWithJPEGDataProvider",
        handler!(|uc, args| forward_encoded_image_provider(uc, args, "CGImageCreateWithJPEGDataProvider")),
    );
    function(
        "CGImageCreateWithPNGDataProvider",
        handler!(|uc, args| forward_encoded_image_provider(uc, args, "CGImageCreateWithPNGDataProvider")),
    );

    function(
        "CGImageCreateWithMaskingColors",
        handler!(|uc, args| {
            let (image, components) = (object_to_host(args.u32()), args.u32());
            type MaskFn = unsafe extern "C" fn(usize, *const f64) -> usize;
            let Some(mask_colors) = host_fn!("CGImageCreateWithMaskingColors": MaskFn) else {
                return super::no_host_function(uc, "CGImageCreateWithMaskingColors");
            };
            let channel_count = image_color_components(image).min(MAX_MASKING_COMPONENTS);
            let values = read_optional_floats(components, channel_count * 2);
            let pointer = values.as_ref().map_or(std::ptr::null(), |items| items.as_ptr());
            Ret::U32(object_to_guest(unsafe { mask_colors(image, pointer) }))
        }),
    );

    function(
        "CGPathAddLines",
        handler!(|uc, args| {
            let (path, matrix, points, count) =
                (object_to_host(args.u32()), args.u32(), args.u32(), args.u32() as usize);
            type AddLinesFn = unsafe extern "C" fn(usize, *const Transform, *const Point, usize);
            let Some(add_lines) = host_fn!("CGPathAddLines": AddLinesFn) else {
                return super::no_host_function(uc, "CGPathAddLines");
            };
            if points == 0 || count == 0 {
                return Ret::Void;
            }
            let transform = read_optional_transform(matrix);
            let host_points = read_guest_points(points, count);
            unsafe {
                add_lines(
                    path,
                    transform
                        .as_ref()
                        .map_or(std::ptr::null(), |value| value as *const Transform),
                    host_points.as_ptr(),
                    count,
                )
            };
            Ret::Void
        }),
    );

    function(
        "CGPathAddRects",
        handler!(|uc, args| {
            let (path, matrix, rects, count) =
                (object_to_host(args.u32()), args.u32(), args.u32(), args.u32() as usize);
            type AddRectsFn = unsafe extern "C" fn(usize, *const Transform, *const Rect, usize);
            let Some(add_rects) = host_fn!("CGPathAddRects": AddRectsFn) else {
                return super::no_host_function(uc, "CGPathAddRects");
            };
            if rects == 0 || count == 0 {
                return Ret::Void;
            }
            let transform = read_optional_transform(matrix);
            let host_rects = read_guest_rects(rects, count);
            unsafe {
                add_rects(
                    path,
                    transform
                        .as_ref()
                        .map_or(std::ptr::null(), |value| value as *const Transform),
                    host_rects.as_ptr(),
                    count,
                )
            };
            Ret::Void
        }),
    );

    function(
        "CGPathCreateCopyByDashingPath",
        handler!(|uc, args| {
            let (path, matrix, phase, lengths, count) = (
                object_to_host(args.u32()),
                args.u32(),
                f64::from(args.f32()),
                args.u32(),
                args.u32() as usize,
            );
            type DashFn = unsafe extern "C" fn(usize, *const Transform, f64, *const f64, usize) -> usize;
            let Some(dash) = host_fn!("CGPathCreateCopyByDashingPath": DashFn) else {
                return super::no_host_function(uc, "CGPathCreateCopyByDashingPath");
            };
            let transform = read_optional_transform(matrix);
            let host_lengths = read_optional_floats(lengths, count);
            let result = unsafe {
                dash(
                    path,
                    transform
                        .as_ref()
                        .map_or(std::ptr::null(), |value| value as *const Transform),
                    phase,
                    host_lengths.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    count,
                )
            };
            Ret::U32(object_to_guest(result))
        }),
    );
}

fn forward_context_rects(uc: &mut runtime::Uc, args: &mut runtime::Args, name: &str) -> Ret {
    let (context, rects, count) = (object_to_host(args.u32()), args.u32(), args.u32() as usize);
    type RectsFn = unsafe extern "C" fn(usize, *const Rect, usize);
    let Some(address) = super::host_symbol(name) else {
        return super::no_host_function(uc, name);
    };
    if rects == 0 || count == 0 {
        return Ret::Void;
    }
    let host_rects = read_guest_rects(rects, count);
    let target: RectsFn = unsafe { std::mem::transmute(address) };
    unsafe { target(context, host_rects.as_ptr(), count) };
    Ret::Void
}

fn color_space_components(space: usize) -> usize {
    if space == 0 {
        return 0;
    }
    type CountFn = unsafe extern "C" fn(usize) -> usize;
    host_fn!("CGColorSpaceGetNumberOfComponents": CountFn).map_or(0, |get| unsafe { get(space) })
}

fn pattern_space_component_count(space: usize) -> usize {
    if space == 0 {
        return 1;
    }
    type BaseFn = unsafe extern "C" fn(usize) -> usize;
    let base = host_fn!("CGColorSpaceGetBaseColorSpace": BaseFn).map_or(0, |get| unsafe { get(space) });
    if base != 0 {
        color_space_components(base).saturating_add(1).min(MAX_COLOR_COMPONENTS)
    } else {
        1
    }
}

fn image_color_components(image: usize) -> usize {
    if image == 0 {
        return 0;
    }
    type SpaceFn = unsafe extern "C" fn(usize) -> usize;
    let space = host_fn!("CGImageGetColorSpace": SpaceFn).map_or(0, |get| unsafe { get(image) });
    color_space_components(space)
}

fn forward_context_color(uc: &mut runtime::Uc, args: &mut runtime::Args, name: &str, fill: bool) -> Ret {
    let (context, components) = (object_to_host(args.u32()), args.u32());
    type ColorFn = unsafe extern "C" fn(usize, *const f64);
    let Some(address) = super::host_symbol(name) else {
        return super::no_host_function(uc, name);
    };
    let count = context_color_component_count(context, fill).min(MAX_COLOR_COMPONENTS);
    if components == 0 || count == 0 {
        return Ret::Void;
    }
    let host_values = read_optional_floats(components, count);
    let pointer = host_values.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
    let target: ColorFn = unsafe { std::mem::transmute(address) };
    unsafe { target(context, pointer) };
    Ret::Void
}

fn forward_context_pattern(uc: &mut runtime::Uc, args: &mut runtime::Args, name: &str, fill: bool) -> Ret {
    let (context, pattern, components) = (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
    type PatternFn = unsafe extern "C" fn(usize, usize, *const f64);
    let Some(address) = super::host_symbol(name) else {
        return super::no_host_function(uc, name);
    };
    let count = if pattern_is_colored(pattern).unwrap_or(true) {
        1
    } else {
        context_color_component_count(context, fill).clamp(1, MAX_COLOR_COMPONENTS)
    };
    let host_values = read_optional_floats(components, count);
    let pointer = host_values.as_ref().map_or(std::ptr::null(), |values| values.as_ptr());
    let target: PatternFn = unsafe { std::mem::transmute(address) };
    unsafe { target(context, pattern, pointer) };
    Ret::Void
}

fn forward_encoded_image_provider(uc: &mut runtime::Uc, args: &mut runtime::Args, name: &str) -> Ret {
    let (source, _decode, interpolate, intent) = (
        object_to_host(args.u32()),
        args.u32(),
        args.u32() & 0xFF != 0,
        args.i32(),
    );
    type DecodeFn = unsafe extern "C" fn(usize, *const f64, bool, i32) -> usize;
    let Some(address) = super::host_symbol(name) else {
        return super::no_host_function(uc, name);
    };
    let target: DecodeFn = unsafe { std::mem::transmute(address) };
    Ret::U32(object_to_guest(unsafe {
        target(source, std::ptr::null(), interpolate, intent)
    }))
}

fn read_optional_floats(address: u32, count: usize) -> Option<Vec<f64>> {
    if address == 0 || count == 0 {
        return None;
    }
    Some(
        (0..count)
            .map(|i| f64::from(f32::from_bits(mem().read_u32(address + i as u32 * GUEST_WORD_STRIDE))))
            .collect(),
    )
}

fn read_optional_transform(address: u32) -> Option<Transform> {
    if address == 0 {
        return None;
    }
    let read = |index: u32| f64::from(f32::from_bits(mem().read_u32(address + index * GUEST_WORD_STRIDE)));
    Some(Transform {
        a: read(0),
        b: read(1),
        c: read(2),
        d: read(3),
        tx: read(4),
        ty: read(5),
    })
}

fn read_guest_rect(address: u32) -> Rect {
    let read = |index: u32| f64::from(f32::from_bits(mem().read_u32(address + index * GUEST_WORD_STRIDE)));
    Rect::new(read(0), read(1), read(2), read(3))
}

fn read_guest_points(address: u32, count: usize) -> Vec<Point> {
    (0..count)
        .map(|i| {
            let entry = address + i as u32 * GUEST_POINT_STRIDE;
            Point {
                x: f64::from(f32::from_bits(mem().read_u32(entry))),
                y: f64::from(f32::from_bits(mem().read_u32(entry + GUEST_WORD_STRIDE))),
            }
        })
        .collect()
}

fn read_guest_sizes(address: u32, count: usize) -> Vec<Size> {
    (0..count)
        .map(|i| {
            let entry = address + i as u32 * GUEST_SIZE_STRIDE;
            Size {
                width: f64::from(f32::from_bits(mem().read_u32(entry))),
                height: f64::from(f32::from_bits(mem().read_u32(entry + GUEST_WORD_STRIDE))),
            }
        })
        .collect()
}

fn read_guest_rects(address: u32, count: usize) -> Vec<Rect> {
    (0..count)
        .map(|i| read_guest_rect(address + i as u32 * GUEST_RECT_STRIDE))
        .collect()
}
