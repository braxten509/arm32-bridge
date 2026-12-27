//! Extended Core Graphics `CGContext` path, clipping, tiled/shading/PDF drawing, and space transforms.
//!
//! Used by `drawing::register` to expose 27 `CGContext*` C functions covering Bezier curves,
//! point/rect batches, path queries, mask and rect clipping, tiled images, shadings, PDF pages,
//! user-to-device coordinate conversion, and page lifecycle hooks.
//!
//! Uses `super::{context_calls, image_objects, pdf, shading_layer, shapes}`,
//! `crate::apple::graphics::geometry`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: path/clipping/tiling constants, `register()`, rect-transform helper, and
//! all 27 `CGContext*` C entry points.

use super::clip::Clip;
use super::context_calls::{canvas, context_draw_image, context_fill_rect};
use super::image_objects::{image, is_mask};
use super::pdf::{begin_page_with_rect, draw_pdf_page_on_context, end_page, to_paper};
use super::shading_layer::draw_shading_on_context;
use super::shapes::{append_cubic_curve, append_quad_curve, path_from_outline, stroked_outline, Outline, Pen};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY, NULL_RECT};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const HALF_DIVISOR: f64 = 2.0;
const PATH_MODE_EO_FILL: i32 = 1;
const PATH_MODE_EO_FILL_STROKE: i32 = 4;
const CLIP_VISIBLE_THRESHOLD: f32 = 1e-4;
const MAX_TILES_PER_AXIS: i32 = 256;
const LUMINANCE_RED: f32 = 0.299;
const LUMINANCE_GREEN: f32 = 0.587;
const LUMINANCE_BLUE: f32 = 0.114;

/// Registers the 27 path, clipping, drawing, transform, and page `CGContext*` C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGContextAddCurveToPoint", context_add_curve_to_point as usize),
        ("CGContextAddQuadCurveToPoint", context_add_quad_curve_to_point as usize),
        ("CGContextAddLines", context_add_lines as usize),
        ("CGContextAddRects", context_add_rects as usize),
        ("CGContextCopyPath", context_copy_path as usize),
        ("CGContextIsPathEmpty", context_is_path_empty as usize),
        ("CGContextGetPathCurrentPoint", context_get_path_current_point as usize),
        ("CGContextGetPathBoundingBox", context_get_path_bounding_box as usize),
        ("CGContextPathContainsPoint", context_path_contains_point as usize),
        (
            "CGContextReplacePathWithStrokedPath",
            context_replace_path_with_stroked_path as usize,
        ),
        ("CGContextClipToMask", context_clip_to_mask as usize),
        ("CGContextClipToRects", context_clip_to_rects as usize),
        ("CGContextGetClipBoundingBox", context_get_clip_bounding_box as usize),
        ("CGContextFillRects", context_fill_rects as usize),
        ("CGContextStrokeRectWithWidth", context_stroke_rect_with_width as usize),
        ("CGContextDrawTiledImage", context_draw_tiled_image as usize),
        ("CGContextDrawShading", context_draw_shading as usize),
        ("CGContextDrawPDFPage", context_draw_pdf_page as usize),
        (
            "CGContextGetUserSpaceToDeviceSpaceTransform",
            context_get_user_to_device_transform as usize,
        ),
        (
            "CGContextConvertPointToDeviceSpace",
            context_convert_point_to_device as usize,
        ),
        (
            "CGContextConvertPointToUserSpace",
            context_convert_point_to_user as usize,
        ),
        (
            "CGContextConvertSizeToDeviceSpace",
            context_convert_size_to_device as usize,
        ),
        ("CGContextConvertSizeToUserSpace", context_convert_size_to_user as usize),
        (
            "CGContextConvertRectToDeviceSpace",
            context_convert_rect_to_device as usize,
        ),
        ("CGContextConvertRectToUserSpace", context_convert_rect_to_user as usize),
        ("CGContextBeginPage", context_begin_page as usize),
        ("CGContextEndPage", context_end_page as usize),
    ] {
        registry.function(name, function);
    }
}

fn transform_rect(rect: Rect, transform: Transform) -> Rect {
    let corners = [
        (rect.origin.x, rect.origin.y),
        (rect.origin.x + rect.size.width, rect.origin.y),
        (rect.origin.x, rect.origin.y + rect.size.height),
        (rect.origin.x + rect.size.width, rect.origin.y + rect.size.height),
    ];
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (x, y) in corners {
        let (tx, ty) = geometry::apply(transform, x, y);
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

extern "C" fn context_add_curve_to_point(context: Id, cp1x: f64, cp1y: f64, cp2x: f64, cp2y: f64, x: f64, y: f64) {
    if let Some(mut surface) = canvas("CGContextAddCurveToPoint", context) {
        let ctm = surface.state.ctm;
        let inverse = geometry::invert(ctm);
        let start = surface
            .path
            .current()
            .and_then(|point| inverse.map(|inv| geometry::apply(inv, point.0, point.1)));
        append_cubic_curve(
            &mut surface.path,
            (cp1x, cp1y),
            (cp2x, cp2y),
            (x, y),
            &|(px, py)| geometry::apply(ctm, px, py),
            start,
        );
    }
}

extern "C" fn context_add_quad_curve_to_point(context: Id, cpx: f64, cpy: f64, x: f64, y: f64) {
    if let Some(mut surface) = canvas("CGContextAddQuadCurveToPoint", context) {
        let ctm = surface.state.ctm;
        let inverse = geometry::invert(ctm);
        let start = surface
            .path
            .current()
            .and_then(|point| inverse.map(|inv| geometry::apply(inv, point.0, point.1)));
        append_quad_curve(
            &mut surface.path,
            (cpx, cpy),
            (x, y),
            &|(px, py)| geometry::apply(ctm, px, py),
            start,
        );
    }
}

extern "C" fn context_add_lines(context: Id, points: *const Point, count: usize) {
    if points.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(points, count) };
    if let Some(mut surface) = canvas("CGContextAddLines", context) {
        let ctm = surface.state.ctm;
        surface.path.move_to(geometry::apply(ctm, slice[0].x, slice[0].y));
        for point in &slice[1..] {
            surface.path.line_to(geometry::apply(ctm, point.x, point.y));
        }
    }
}

extern "C" fn context_add_rects(context: Id, rects: *const Rect, count: usize) {
    if rects.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(rects, count) };
    if let Some(mut surface) = canvas("CGContextAddRects", context) {
        let ctm = surface.state.ctm;
        for &rect in slice {
            surface.path.rect(rect, &|(px, py)| geometry::apply(ctm, px, py));
        }
    }
}

extern "C" fn context_copy_path(context: Id) -> Id {
    let Some(surface) = canvas("CGContextCopyPath", context) else {
        return 0;
    };
    let inverse = geometry::invert(surface.state.ctm).unwrap_or(IDENTITY);
    let mut user_outline = Outline::default();
    user_outline.append(&surface.path, &|(x, y)| geometry::apply(inverse, x, y));
    path_from_outline(user_outline)
}

extern "C" fn context_is_path_empty(context: Id) -> bool {
    canvas("CGContextIsPathEmpty", context).is_none_or(|surface| surface.path.is_empty())
}

extern "C" fn context_get_path_current_point(context: Id) -> Point {
    let Some(surface) = canvas("CGContextGetPathCurrentPoint", context) else {
        return Point::default();
    };
    let Some((x, y)) = surface.path.current() else {
        return Point::default();
    };
    let inverse = geometry::invert(surface.state.ctm).unwrap_or(IDENTITY);
    let (ux, uy) = geometry::apply(inverse, x, y);
    Point { x: ux, y: uy }
}

extern "C" fn context_get_path_bounding_box(context: Id) -> Rect {
    let Some(surface) = canvas("CGContextGetPathBoundingBox", context) else {
        return NULL_RECT;
    };
    if surface.path.is_empty() {
        return NULL_RECT;
    }
    let inverse = geometry::invert(surface.state.ctm).unwrap_or(IDENTITY);
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for point in surface.path.figures.iter().flat_map(|figure| figure.points.iter()) {
        let (ux, uy) = geometry::apply(inverse, point.0, point.1);
        min_x = min_x.min(ux);
        min_y = min_y.min(uy);
        max_x = max_x.max(ux);
        max_y = max_y.max(uy);
    }
    if min_x > max_x {
        NULL_RECT
    } else {
        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }
}

extern "C" fn context_path_contains_point(context: Id, point: Point, mode: i32) -> bool {
    let Some(surface) = canvas("CGContextPathContainsPoint", context) else {
        return false;
    };
    let (dev_x, dev_y) = geometry::apply(surface.state.ctm, point.x, point.y);
    let edges = surface.path.edges();
    let mut winding = 0i32;
    for ((x0, y0), (x1, y1)) in edges {
        if (y0 <= dev_y && dev_y < y1) || (y1 <= dev_y && dev_y < y0) {
            let x = x0 + (dev_y - y0) * (x1 - x0) / (y1 - y0);
            if x > dev_x {
                winding += if y1 > y0 { 1 } else { -1 };
            }
        }
    }
    if mode == PATH_MODE_EO_FILL || mode == PATH_MODE_EO_FILL_STROKE {
        winding % 2 != 0
    } else {
        winding != 0
    }
}

extern "C" fn context_replace_path_with_stroked_path(context: Id) {
    if let Some(mut surface) = canvas("CGContextReplacePathWithStrokedPath", context) {
        let ctm = surface.state.ctm;
        let Some(inverse) = geometry::invert(ctm) else {
            return;
        };
        let mut user = Outline::default();
        user.append(&surface.path, &|(x, y)| geometry::apply(inverse, x, y));
        let half = if surface.state.line_width > 0.0 {
            surface.state.line_width / HALF_DIVISOR
        } else {
            0.5
        };
        let dash = surface.state.dash.clone();
        let pen = Pen {
            half,
            cap: surface.state.line_cap,
            join: surface.state.line_join,
            miter_limit: surface.state.miter_limit,
            dash: dash.as_deref(),
        };
        let stroked_user = stroked_outline(&user, &pen);
        let mut stroked_device = Outline::default();
        stroked_device.append(&stroked_user, &|(x, y)| geometry::apply(ctm, x, y));
        surface.path = stroked_device;
    }
}

extern "C" fn context_clip_to_mask(context: Id, rect: Rect, mask_image: Id) {
    let Some(bitmap) = image(mask_image) else {
        return;
    };
    let Some(pixel_layout) = bitmap.layout() else {
        return;
    };
    let image_mask = is_mask(mask_image);
    if let Some(mut surface) = canvas("CGContextClipToMask", context) {
        let Some(inverse) = geometry::invert(surface.state.ctm) else {
            return;
        };
        if rect.size.width.abs() <= 0.0 || rect.size.height.abs() <= 0.0 {
            surface.state.clip = Some(Clip::default());
            return;
        }
        let (across, up) = surface.limits();
        if across.is_empty() || up.is_empty() {
            surface.state.clip = Some(Clip::default());
            return;
        }
        let clip_width = across.len();
        let mut mask = vec![0.0f32; clip_width * up.len()];
        let existing = surface.state.clip.as_ref().filter(|clip| !clip.is_box());
        for y in up.clone() {
            let row_offset = (y - up.start) * clip_width;
            for x in across.clone() {
                let (ux, uy) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
                let sample_across = (ux - rect.origin.x) / rect.size.width;
                let sample_up = 1.0 - (uy - rect.origin.y) / rect.size.height;
                if (0.0..=1.0).contains(&sample_across) && (0.0..=1.0).contains(&sample_up) {
                    let sx = ((sample_across * bitmap.width as f64) as usize).min(bitmap.width.saturating_sub(1));
                    let sy = ((sample_up * bitmap.height as f64) as usize).min(bitmap.height.saturating_sub(1));
                    let at = sy * bitmap.bytes_per_row + sx * pixel_layout.bytes;
                    let straight = pixel_layout.read_straight(&bitmap.data[at..at + pixel_layout.bytes]);
                    let alpha = if pixel_layout.has_alpha() && !image_mask {
                        straight[3]
                    } else {
                        let lum =
                            LUMINANCE_RED * straight[0] + LUMINANCE_GREEN * straight[1] + LUMINANCE_BLUE * straight[2];
                        if image_mask {
                            1.0 - lum
                        } else {
                            lum
                        }
                    };
                    let prior = existing.map_or(1.0, |clip| clip.share(x, y));
                    mask[row_offset + (x - across.start)] = alpha.clamp(0.0, 1.0) * prior;
                }
            }
        }
        surface.state.clip = Some(Clip::from_shares(across, up, mask));
    }
}

pub(super) extern "C" fn context_clip_to_rects(context: Id, rects: *const Rect, count: usize) {
    if rects.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(rects, count) };
    if let Some(mut surface) = canvas("CGContextClipToRects", context) {
        let ctm = surface.state.ctm;
        let mut outline = Outline::default();
        for &rect in slice {
            outline.rect(rect, &|(px, py)| geometry::apply(ctm, px, py));
        }
        surface.clip_to(&outline, false);
    }
}

extern "C" fn context_get_clip_bounding_box(context: Id) -> Rect {
    let Some(surface) = canvas("CGContextGetClipBoundingBox", context) else {
        return NULL_RECT;
    };
    let inverse = geometry::invert(surface.state.ctm).unwrap_or(IDENTITY);
    let device_rect = if let Some(clip) = &surface.state.clip {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (surface.width, surface.height, 0usize, 0usize);
        for y in clip.up.clone() {
            for x in clip.across.clone() {
                if clip.share(x, y) > CLIP_VISIBLE_THRESHOLD {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x + 1);
                    max_y = max_y.max(y + 1);
                }
            }
        }
        if min_x >= max_x || min_y >= max_y {
            return NULL_RECT;
        }
        Rect::new(
            min_x as f64,
            min_y as f64,
            (max_x - min_x) as f64,
            (max_y - min_y) as f64,
        )
    } else {
        Rect::new(0.0, 0.0, surface.width as f64, surface.height as f64)
    };
    transform_rect(device_rect, inverse)
}

extern "C" fn context_fill_rects(context: Id, rects: *const Rect, count: usize) {
    if rects.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(rects, count) };
    for &rect in slice {
        context_fill_rect(context, rect);
    }
}

pub(super) extern "C" fn context_stroke_rect_with_width(context: Id, rect: Rect, width: f64) {
    let kept = super::pdf::keep_shape(
        "CGContextStrokeRectWithWidth",
        context,
        super::pdf::ShapePaint::STROKE,
        |surface| {
            surface.state.line_width = width.max(0.0);
            let mut outline = Outline::default();
            outline.rect(rect, &surface.to_device());
            outline
        },
    );
    if kept {
        return;
    }
    if let Some(mut surface) = canvas("CGContextStrokeRectWithWidth", context) {
        let saved_width = surface.state.line_width;
        surface.state.line_width = width.max(0.0);
        let ctm = surface.state.ctm;
        let mut outline = Outline::default();
        outline.rect(rect, &|(px, py)| geometry::apply(ctm, px, py));
        surface.shadowed(
            |target| target.outline_area(&outline, true),
            |target, by| target.stroke_outline(&outline.moved(by)),
        );
        surface.state.line_width = saved_width;
    }
}

extern "C" fn context_draw_tiled_image(context: Id, rect: Rect, source_image: Id) {
    if rect.size.width <= 0.0 || rect.size.height <= 0.0 || source_image == 0 {
        return;
    }
    let clip_box = context_get_clip_bounding_box(context);
    if clip_box.size.width <= 0.0 || clip_box.size.height <= 0.0 {
        return;
    }
    let start_col = ((clip_box.origin.x - rect.origin.x) / rect.size.width).floor() as i32;
    let end_col = ((clip_box.origin.x + clip_box.size.width - rect.origin.x) / rect.size.width).ceil() as i32;
    let start_row = ((clip_box.origin.y - rect.origin.y) / rect.size.height).floor() as i32;
    let end_row = ((clip_box.origin.y + clip_box.size.height - rect.origin.y) / rect.size.height).ceil() as i32;
    let cols = (end_col - start_col).clamp(0, MAX_TILES_PER_AXIS);
    let rows = (end_row - start_row).clamp(0, MAX_TILES_PER_AXIS);
    for row_offset in 0..rows {
        for col_offset in 0..cols {
            let tile = Rect::new(
                rect.origin.x + f64::from(start_col + col_offset) * rect.size.width,
                rect.origin.y + f64::from(start_row + row_offset) * rect.size.height,
                rect.size.width,
                rect.size.height,
            );
            context_draw_image(context, tile, source_image);
        }
    }
}

/// Returns the expected float count (color channels + alpha) for `CGContextSetFill/StrokeColor`.
pub(crate) fn context_color_component_count(context: Id, fill: bool) -> usize {
    let Some(surface) = canvas("context_color_component_count", context) else {
        return 0;
    };
    let space = if fill {
        surface.state.fill_space
    } else {
        surface.state.stroke_space
    };
    super::color_space::space_components(space) + 1
}

extern "C" fn context_draw_shading(context: Id, shading: Id) {
    draw_shading_on_context(context, shading);
}

extern "C" fn context_draw_pdf_page(context: Id, page: Id) {
    draw_pdf_page_on_context(context, page);
}

/// To pixels, or in a PDF context to the page's points.
extern "C" fn context_get_user_to_device_transform(context: Id) -> Transform {
    let to_pixels =
        canvas("CGContextGetUserSpaceToDeviceSpaceTransform", context).map_or(IDENTITY, |surface| surface.state.ctm);
    to_paper(context, to_pixels).unwrap_or(to_pixels)
}

extern "C" fn context_convert_point_to_device(context: Id, point: Point) -> Point {
    let ctm = context_get_user_to_device_transform(context);
    let (x, y) = geometry::apply(ctm, point.x, point.y);
    Point { x, y }
}

extern "C" fn context_convert_point_to_user(context: Id, point: Point) -> Point {
    let inverse = geometry::invert(context_get_user_to_device_transform(context)).unwrap_or(IDENTITY);
    let (x, y) = geometry::apply(inverse, point.x, point.y);
    Point { x, y }
}

extern "C" fn context_convert_size_to_device(context: Id, size: Size) -> Size {
    let ctm = context_get_user_to_device_transform(context);
    Size {
        width: ctm.a * size.width + ctm.c * size.height,
        height: ctm.b * size.width + ctm.d * size.height,
    }
}

extern "C" fn context_convert_size_to_user(context: Id, size: Size) -> Size {
    let inverse = geometry::invert(context_get_user_to_device_transform(context)).unwrap_or(IDENTITY);
    Size {
        width: inverse.a * size.width + inverse.c * size.height,
        height: inverse.b * size.width + inverse.d * size.height,
    }
}

extern "C" fn context_convert_rect_to_device(context: Id, rect: Rect) -> Rect {
    transform_rect(rect, context_get_user_to_device_transform(context))
}

extern "C" fn context_convert_rect_to_user(context: Id, rect: Rect) -> Rect {
    let inverse = geometry::invert(context_get_user_to_device_transform(context)).unwrap_or(IDENTITY);
    transform_rect(rect, inverse)
}

extern "C" fn context_begin_page(context: Id, media_box: *const Rect) {
    begin_page_with_rect(context, media_box);
}

extern "C" fn context_end_page(context: Id) {
    end_page(context);
}
