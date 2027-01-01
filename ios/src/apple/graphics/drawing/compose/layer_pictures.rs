//! Single-layer synthesized PNGs for boxes, gradients, shape paths, and CGImages.
//!
//! Used by `apple::graphics::pictures` (re-exported from `drawing`) to create cached PNG files
//! for non-file layer contents, and by `composite` via `outline_of`. Uses `cache` for canvas
//! setup and caching, `shapes::Outline` for geometry, and `drawing` for gradients and CGImages.
//!
//! Main parts, in order: gradient extension constant, public layer-picture generators, CGImage
//! size and PNG helpers, and `outline_of` for turning point lists into a device outline.

use std::sync::Arc;

use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::Id;

use super::super::stretched_contents::cut;
use super::super::{drawable as ready_pixels, encode_png, image, shapes, write_png_file, Gradient, StrokeStyle};
use super::cache::{canvas_at, capped, drawable, made, pixels, save};

/// `kCGGradientDrawsBeforeStartLocation | kCGGradientDrawsAfterEndLocation`.
const GRADIENT_EXTEND_BOTH: u32 = 3;

/// A layer's background or border: a box of `size` points, its corners
/// rounded by `radius` (but for the `square` ones), filled with `fill`; the border (colour, width) lies
/// inside its edge, following the corners (Core Animation's way).
pub fn box_picture(
    size: (f64, f64),
    (radius, square): (f64, u8),
    fill: [f64; 4],
    border: ([f64; 4], f64),
    scale: f64,
) -> Option<String> {
    if !drawable(size.0, size.1) {
        return None;
    }
    let scale = capped(scale, size.0, size.1);
    made(
        format!("box {size:?} {radius} {square} {fill:?} {border:?} {scale}"),
        || {
            let mut canvas = canvas_at(Point::default(), pixels(size.0, scale), pixels(size.1, scale), scale)?;
            let to_device = canvas.to_device();
            let bounds = Rect::new(0.0, 0.0, size.0, size.1);
            if fill[3] > 0.0 {
                let mut outline = shapes::Outline::default();
                outline.partly_rounded_rect(bounds, radius, square, &to_device);
                canvas.state.fill = fill;
                canvas.fill_outline(&outline, false);
            }
            let (color, width) = border;
            if width > 0.0 && color[3] > 0.0 {
                // Between the bounds and the bounds made smaller by the width.
                let mut outline = shapes::Outline::default();
                outline.partly_rounded_rect(bounds, radius, square, &to_device);
                let inner = Rect::new(width, width, size.0 - 2.0 * width, size.1 - 2.0 * width);
                if inner.size.width > 0.0 && inner.size.height > 0.0 {
                    outline.partly_rounded_rect(inner, (radius - width).max(0.0), square, &to_device);
                }
                canvas.state.fill = color;
                canvas.fill_outline(&outline, true);
            }
            save(&mut canvas, "a layer's background or border")
        },
    )
}

/// A gradient layer's colours over `size` points, from `start` to `end` (unit
/// points of the layer), the stops (straight colour, location) taken in
/// location order, as renderInContext: takes them.
pub fn gradient_picture(
    size: (f64, f64),
    start: Point,
    end: Point,
    stops: &[([f64; 4], f64)],
    scale: f64,
) -> Option<String> {
    if !drawable(size.0, size.1) || stops.is_empty() {
        return None;
    }
    let scale = capped(scale, size.0, size.1);
    let mut stops: Vec<(f64, [f64; 4])> = stops.iter().map(|&(color, at)| (at, color)).collect();
    stops.sort_by(|left, right| left.0.total_cmp(&right.0));
    made(format!("gradient {size:?} {start:?} {end:?} {stops:?} {scale}"), || {
        let mut canvas = canvas_at(Point::default(), pixels(size.0, scale), pixels(size.1, scale), scale)?;
        let at = |unit_point: Point| Point {
            x: unit_point.x * size.0,
            y: unit_point.y * size.1,
        };
        let gradient = Gradient { stops };
        canvas.draw_linear_gradient(&gradient, at(start), at(end), GRADIENT_EXTEND_BOTH);
        save(&mut canvas, "a gradient layer")
    })
}

/// A shape layer's path (figures in the layer's points, a closed one ending
/// at its start) filled and stroked, over `area` of the layer's points.
pub fn shape_picture(
    area: Rect,
    figures: &[Vec<Point>],
    fill: Option<[f64; 4]>,
    even_odd: bool,
    stroke: Option<([f64; 4], StrokeStyle)>,
    scale: f64,
) -> Option<String> {
    if !drawable(area.size.width, area.size.height) {
        return None;
    }
    let scale = capped(scale, area.size.width, area.size.height);
    made(
        format!("shape {area:?} {figures:?} {fill:?} {even_odd} {stroke:?} {scale}"),
        || {
            let mut canvas = canvas_at(
                area.origin,
                pixels(area.size.width, scale),
                pixels(area.size.height, scale),
                scale,
            )?;
            let outline = outline_of(figures, &canvas.to_device());
            if let Some(color) = fill {
                canvas.state.fill = color;
                canvas.fill_outline(&outline, even_odd);
            }
            if let Some((color, style)) = &stroke {
                canvas.state.stroke = *color;
                canvas.set_stroke_style(style);
                canvas.stroke_outline(&outline);
            }
            save(&mut canvas, "a shape layer")
        },
    )
}

/// A CGImage's size in pixels.
pub fn cg_size(picture: Id) -> Option<(usize, usize)> {
    image(picture).map(|bitmap| (bitmap.width, bitmap.height))
}

/// A PNG of a CGImage (a layer's contents), made once.
pub fn cg_picture(picture: Id) -> Option<String> {
    let bitmap = image(picture)?;
    made(format!("cgimage {picture:x} {:p}", Arc::as_ptr(&bitmap)), || {
        let rgba = bitmap.straight_rgba()?;
        write_png_file(
            &format!("CGImage {picture:#x}"),
            &encode_png(bitmap.width, bitmap.height, &rgba, true)?,
        )
    })
}

/// A PNG of a CGImage's pixels in `area` (one part of a stretched layer's contents), made once.
pub fn cg_cut_picture(picture: Id, area: [usize; 4]) -> Option<String> {
    let bitmap = ready_pixels(picture)?;
    made(
        format!("cgimage {picture:x} {:p} {area:?}", Arc::as_ptr(&bitmap)),
        || {
            let part = cut(&bitmap, area)?;
            let rgba = part.straight_rgba()?;
            write_png_file(
                &format!("CGImage {picture:#x}"),
                &encode_png(part.width, part.height, &rgba, true)?,
            )
        },
    )
}

/// Builds a `shapes::Outline` from point figures mapped through `map`.
pub(super) fn outline_of(figures: &[Vec<Point>], map: &dyn Fn((f64, f64)) -> (f64, f64)) -> shapes::Outline {
    let mut outline = shapes::Outline::default();
    for figure in figures {
        let Some(first) = figure.first() else { continue };
        outline.move_to(map((first.x, first.y)));
        for point in &figure[1..] {
            outline.line_to(map((point.x, point.y)));
        }
        if figure.len() > 2 && figure.last() == Some(first) {
            outline.close();
        }
    }
    outline
}
