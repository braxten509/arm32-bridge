//! CoreText 32-bit array and geometry-layout bridges for ARMv7 iPhone games.
//!
//! Used by `apple::register`. Bridges CoreText font, run, and frame functions whose 32-bit array
//! element widths differ from 64-bit (`CGPoint[]`, `CGSize[]`, `CGRect[]`, `CGFloat[]`,
//! `CFIndex[]`) plus the `CTRunGet*Ptr` direct-pointer queries.
//!
//! Uses `crate::apple::graphics::core_text::CfRange`, `crate::apple::graphics::geometry`,
//! `arm32_bridge::engine::runtime`, and `super::{host_fn, object_to_host, GuestStruct}`.
//!
//! Main parts, in order: public `register` for all 14 array/pointer CoreText bridges, and private
//! guest range and geometry-array read/write helpers.

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::graphics::core_text::CfRange;
use crate::apple::graphics::geometry::{Point, Rect, Size};

use super::{host_fn, object_to_host, GuestStruct};

const GUEST_WORD_STRIDE: u32 = 4;
const GUEST_POINT_STRIDE: u32 = 8;
const GUEST_SIZE_STRIDE: u32 = 8;
const GUEST_RECT_STRIDE: u32 = 16;

/// Registers the 14 array-layout and pointer-query 32-bit CoreText bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "CTFontDrawGlyphs",
        handler!(|uc, args| {
            let (font, glyphs, positions, count, context) = (
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32() as usize,
                object_to_host(args.u32()),
            );
            type DrawGlyphsFunction = unsafe extern "C" fn(usize, *const u16, *const Point, usize, usize);
            let Some(draw) = host_fn!("CTFontDrawGlyphs": DrawGlyphsFunction) else {
                return super::no_host_function(uc, "CTFontDrawGlyphs");
            };
            if glyphs == 0 || positions == 0 || count == 0 {
                return Ret::Void;
            }
            let host_positions = read_guest_points(positions, count);
            unsafe {
                draw(
                    font,
                    mem().host_or_null(glyphs) as *const u16,
                    host_positions.as_ptr(),
                    count,
                    context,
                )
            };
            Ret::Void
        }),
    );

    function(
        "CTFontGetAdvancesForGlyphs",
        handler!(|uc, args| {
            let (font, orientation, glyphs, advances, count) = (
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32() as i32 as isize,
            );
            type AdvancesFunction = unsafe extern "C" fn(usize, u32, *const u16, *mut Size, isize) -> f64;
            let Some(get_advances) = host_fn!("CTFontGetAdvancesForGlyphs": AdvancesFunction) else {
                return super::no_host_function(uc, "CTFontGetAdvancesForGlyphs");
            };
            if glyphs == 0 || count <= 0 {
                return Ret::U64(0.0f64.to_bits());
            }
            let mut host_advances = vec![Size::default(); count as usize];
            let pointer = if advances != 0 {
                host_advances.as_mut_ptr()
            } else {
                std::ptr::null_mut()
            };
            let total = unsafe {
                get_advances(
                    font,
                    orientation,
                    mem().host_or_null(glyphs) as *const u16,
                    pointer,
                    count,
                )
            };
            if advances != 0 {
                write_guest_sizes(advances, &host_advances);
            }
            Ret::U64(total.to_bits())
        }),
    );

    function(
        "CTFontGetBoundingRectsForGlyphs",
        handler!(|uc, args| {
            let (out_rect, font, orientation, glyphs, rects, count) = (
                args.u32(),
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32() as i32 as isize,
            );
            type BoundsFunction = unsafe extern "C" fn(usize, u32, *const u16, *mut Rect, isize) -> Rect;
            let Some(get_bounds) = host_fn!("CTFontGetBoundingRectsForGlyphs": BoundsFunction) else {
                return super::no_host_function(uc, "CTFontGetBoundingRectsForGlyphs");
            };
            let mut host_rects = vec![Rect::default(); count.max(0) as usize];
            let pointer = if rects != 0 && count > 0 {
                host_rects.as_mut_ptr()
            } else {
                std::ptr::null_mut()
            };
            let combined = unsafe {
                get_bounds(
                    font,
                    orientation,
                    mem().host_or_null(glyphs) as *const u16,
                    pointer,
                    count,
                )
            };
            if rects != 0 && count > 0 {
                write_guest_rects(rects, &host_rects);
            }
            if out_rect != 0 {
                combined.write_guest(out_rect);
            }
            Ret::U32(out_rect)
        }),
    );

    function(
        "CTFontGetOpticalBoundsForGlyphs",
        handler!(|uc, args| {
            let (out_rect, font, glyphs, rects, count, options) = (
                args.u32(),
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32() as i32 as isize,
                args.u32() as usize,
            );
            type OpticalFunction = unsafe extern "C" fn(usize, *const u16, *mut Rect, isize, usize) -> Rect;
            let Some(get_optical) = host_fn!("CTFontGetOpticalBoundsForGlyphs": OpticalFunction) else {
                return super::no_host_function(uc, "CTFontGetOpticalBoundsForGlyphs");
            };
            let mut host_rects = vec![Rect::default(); count.max(0) as usize];
            let pointer = if rects != 0 && count > 0 {
                host_rects.as_mut_ptr()
            } else {
                std::ptr::null_mut()
            };
            let combined =
                unsafe { get_optical(font, mem().host_or_null(glyphs) as *const u16, pointer, count, options) };
            if rects != 0 && count > 0 {
                write_guest_rects(rects, &host_rects);
            }
            if out_rect != 0 {
                combined.write_guest(out_rect);
            }
            Ret::U32(out_rect)
        }),
    );

    function(
        "CTFontGetVerticalTranslationsForGlyphs",
        handler!(|uc, args| {
            let (font, glyphs, translations, count) = (
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32() as i32 as isize,
            );
            type VerticalFunction = unsafe extern "C" fn(usize, *const u16, *mut Size, isize);
            let Some(get_vertical) = host_fn!("CTFontGetVerticalTranslationsForGlyphs": VerticalFunction) else {
                return super::no_host_function(uc, "CTFontGetVerticalTranslationsForGlyphs");
            };
            if glyphs == 0 || translations == 0 || count <= 0 {
                return Ret::Void;
            }
            let mut host_sizes = vec![Size::default(); count as usize];
            unsafe {
                get_vertical(
                    font,
                    mem().host_or_null(glyphs) as *const u16,
                    host_sizes.as_mut_ptr(),
                    count,
                )
            };
            write_guest_sizes(translations, &host_sizes);
            Ret::Void
        }),
    );

    function(
        "CTFontGetLigatureCaretPositions",
        handler!(|uc, args| {
            let (font, glyph, positions, max_positions) = (
                object_to_host(args.u32()),
                args.u32() as u16,
                args.u32(),
                args.u32() as i32 as isize,
            );
            type CaretsFunction = unsafe extern "C" fn(usize, u16, *mut f64, isize) -> isize;
            let Some(get_carets) = host_fn!("CTFontGetLigatureCaretPositions": CaretsFunction) else {
                return super::no_host_function(uc, "CTFontGetLigatureCaretPositions");
            };
            let capacity = max_positions.max(0) as usize;
            let mut host_positions = vec![0.0f64; capacity];
            let pointer = if positions != 0 && capacity > 0 {
                host_positions.as_mut_ptr()
            } else {
                std::ptr::null_mut()
            };
            let written = unsafe { get_carets(font, glyph, pointer, max_positions) };
            if positions != 0 && written > 0 {
                let copy_count = (written as usize).min(capacity);
                for (index, &value) in host_positions.iter().take(copy_count).enumerate() {
                    mem().write_u32(positions + index as u32 * GUEST_WORD_STRIDE, (value as f32).to_bits());
                }
            }
            Ret::U32(written as i32 as u32)
        }),
    );

    function(
        "CTFrameGetLineOrigins",
        handler!(|uc, args| {
            let (frame, range, origins) = (object_to_host(args.u32()), read_range(args), args.u32());
            type LinesFunction = unsafe extern "C" fn(usize) -> usize;
            type OriginsFunction = unsafe extern "C" fn(usize, CfRange, *mut Point);
            let (Some(get_lines), Some(get_origins)) = (
                host_fn!("CTFrameGetLines": LinesFunction),
                host_fn!("CTFrameGetLineOrigins": OriginsFunction),
            ) else {
                return super::no_host_function(uc, "CTFrameGetLineOrigins");
            };
            if origins == 0 {
                return Ret::Void;
            }
            let array = unsafe { get_lines(frame) };
            let total = crate::apple::core_data::collections::array_items(array).len();
            let count = resolved_range_count(range, total);
            if count == 0 {
                return Ret::Void;
            }
            let mut host_origins = vec![Point::default(); count];
            unsafe { get_origins(frame, range, host_origins.as_mut_ptr()) };
            write_guest_points(origins, &host_origins);
            Ret::Void
        }),
    );

    function(
        "CTRunGetPositions",
        handler!(|uc, args| {
            let (run, range, buffer) = (object_to_host(args.u32()), read_range(args), args.u32());
            let (Some(get_count), Some(get_positions)) = (
                host_fn!("CTRunGetGlyphCount": unsafe extern "C" fn(usize) -> isize),
                host_fn!("CTRunGetPositions": unsafe extern "C" fn(usize, CfRange, *mut Point)),
            ) else {
                return super::no_host_function(uc, "CTRunGetPositions");
            };
            if buffer == 0 {
                return Ret::Void;
            }
            let count = resolved_range_count(range, unsafe { get_count(run) }.max(0) as usize);
            if count == 0 {
                return Ret::Void;
            }
            let mut host_points = vec![Point::default(); count];
            unsafe { get_positions(run, range, host_points.as_mut_ptr()) };
            write_guest_points(buffer, &host_points);
            Ret::Void
        }),
    );

    function(
        "CTRunGetAdvances",
        handler!(|uc, args| {
            let (run, range, buffer) = (object_to_host(args.u32()), read_range(args), args.u32());
            let (Some(get_count), Some(get_advances)) = (
                host_fn!("CTRunGetGlyphCount": unsafe extern "C" fn(usize) -> isize),
                host_fn!("CTRunGetAdvances": unsafe extern "C" fn(usize, CfRange, *mut Size)),
            ) else {
                return super::no_host_function(uc, "CTRunGetAdvances");
            };
            if buffer == 0 {
                return Ret::Void;
            }
            let count = resolved_range_count(range, unsafe { get_count(run) }.max(0) as usize);
            if count == 0 {
                return Ret::Void;
            }
            let mut host_sizes = vec![Size::default(); count];
            unsafe { get_advances(run, range, host_sizes.as_mut_ptr()) };
            write_guest_sizes(buffer, &host_sizes);
            Ret::Void
        }),
    );

    function(
        "CTRunGetStringIndices",
        handler!(|uc, args| {
            let (run, range, buffer) = (object_to_host(args.u32()), read_range(args), args.u32());
            let (Some(get_count), Some(get_indices)) = (
                host_fn!("CTRunGetGlyphCount": unsafe extern "C" fn(usize) -> isize),
                host_fn!("CTRunGetStringIndices": unsafe extern "C" fn(usize, CfRange, *mut isize)),
            ) else {
                return super::no_host_function(uc, "CTRunGetStringIndices");
            };
            if buffer == 0 {
                return Ret::Void;
            }
            let count = resolved_range_count(range, unsafe { get_count(run) }.max(0) as usize);
            if count == 0 {
                return Ret::Void;
            }
            let mut host_indices = vec![0isize; count];
            unsafe { get_indices(run, range, host_indices.as_mut_ptr()) };
            for (index, &value) in host_indices.iter().enumerate() {
                mem().write_u32(buffer + index as u32 * GUEST_WORD_STRIDE, value as i32 as u32);
            }
            Ret::Void
        }),
    );

    // CoreText explicitly allows CTRunGet*Ptr to return NULL so callers use the copy variants.
    for name in [
        "CTRunGetGlyphsPtr",
        "CTRunGetPositionsPtr",
        "CTRunGetAdvancesPtr",
        "CTRunGetStringIndicesPtr",
    ] {
        function(name, handler!(|_uc, _args| Ret::U32(0)));
    }
}

fn read_range(args: &mut runtime::Args) -> CfRange {
    let location = args.u32() as i32 as isize;
    let length = args.u32() as i32 as isize;
    CfRange { location, length }
}

fn resolved_range_count(range: CfRange, total: usize) -> usize {
    let start = range.location.max(0) as usize;
    if start >= total {
        return 0;
    }
    if range.length <= 0 {
        total - start
    } else {
        (range.length as usize).min(total - start)
    }
}

fn read_guest_points(address: u32, count: usize) -> Vec<Point> {
    let mut points = Vec::with_capacity(count);
    for index in 0..count {
        let entry = address + index as u32 * GUEST_POINT_STRIDE;
        points.push(Point {
            x: f64::from(f32::from_bits(mem().read_u32(entry))),
            y: f64::from(f32::from_bits(mem().read_u32(entry + GUEST_WORD_STRIDE))),
        });
    }
    points
}

fn write_guest_points(address: u32, points: &[Point]) {
    for (index, point) in points.iter().enumerate() {
        point.write_guest(address + index as u32 * GUEST_POINT_STRIDE);
    }
}

fn write_guest_sizes(address: u32, sizes: &[Size]) {
    for (index, size) in sizes.iter().enumerate() {
        size.write_guest(address + index as u32 * GUEST_SIZE_STRIDE);
    }
}

fn write_guest_rects(address: u32, rects: &[Rect]) {
    for (index, rect) in rects.iter().enumerate() {
        rect.write_guest(address + index as u32 * GUEST_RECT_STRIDE);
    }
}
