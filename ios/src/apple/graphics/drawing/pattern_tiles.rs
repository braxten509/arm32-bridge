//! Patterns painted as real tiles: from a `CGPattern`'s drawing, or from a `UIColor`'s picture.
//!
//! Used by `context_text`, `context_calls`, `shapes::canvas_drawing`, `canvas_paint` and
//! `screens::views::color`. Uses `patterns` for what a pattern is made of and `color_extras` for the
//! colors that carry one.
//!
//! Main parts, in order: `Tile`, `PlacedTile`, `pattern_tile`, painting with a color that has a pattern, the
//! pictures of patterned layer backgrounds, and `+[UIColor colorWithPatternImage:]`.

use std::sync::Arc;

use super::color_extras::{color_pattern, keep_pattern_color, keep_sheet, kept_sheet, SheetKey};
use super::color_space::{color_rgba, make_color, space_create_rgb};
use super::context_calls::{bitmap_context_create, bitmap_context_create_image, canvas, locked};
use super::patterns::{image_pattern, pattern_cell, PatternCell};
use super::pixel_format::PREMULTIPLIED_LAST;
use super::shapes::Outline;
use super::ui_image::shown_image;
use crate::apple::graphics::geometry::{self, Rect, Size, Transform, IDENTITY};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

/// The longest side a tile is drawn with, in pixels.
const LARGEST_SIDE: f64 = 1024.0;
/// The longest side of a patterned background's picture, in pixels.
const LARGEST_SHEET: f64 = 4096.0;

/// One cell of a pattern, ready to be repeated over device pixels.
pub(super) struct Tile {
    width: usize,
    height: usize,
    /// Premultiplied colors; row 0 is where the pattern's own `y` is smallest.
    pixels: Vec<[f32; 4]>,
    /// From device pixels to the pattern's own points, counted from the cell's corner.
    to_cell: Transform,
    /// The pattern's matrix undone, which turns a phase into the pattern's points.
    matrix_back: Transform,
    cell: (f64, f64),
    step: (f64, f64),
    /// The bits of the color that stands for this pattern in the graphics state.
    marker: [u64; 4],
}

impl Tile {
    /// Whether `color` is the one that was set along with this pattern.
    pub(super) fn stands_for(&self, color: [f64; 4]) -> bool {
        color.map(f64::to_bits) == self.marker
    }

    /// The color to set as fill or stroke so that drawing with it paints the pattern.
    ///
    /// It is the pattern's usual color a single bit off, which no other color a program sets is.
    pub(super) fn color(&self) -> [f64; 4] {
        self.marker.map(f64::from_bits)
    }

    /// The premultiplied color at a place of the pattern, counted from the cell's corner.
    fn at(&self, (across, up): (f64, f64)) -> [f32; 4] {
        let (across, up) = (across.rem_euclid(self.step.0), up.rem_euclid(self.step.1));
        if across >= self.cell.0 || up >= self.cell.1 {
            return [0.0; 4];
        }
        let column = ((across / self.cell.0 * self.width as f64) as usize).min(self.width - 1);
        let row = ((up / self.cell.1 * self.height as f64) as usize).min(self.height - 1);
        self.pixels[row * self.width + column]
    }

    /// A tile of `pixels` whose pattern points go to device pixels by `matrix` and then `base`.
    fn new(
        (width, height): (usize, usize),
        pixels: Vec<[f32; 4]>,
        (matrix, base): (Transform, Transform),
        bounds: Rect,
        step: (f64, f64),
        alpha: f64,
    ) -> Option<Arc<Self>> {
        let back = geometry::invert(geometry::concat(matrix, base))?;
        let from_corner = Transform {
            tx: -bounds.origin.x,
            ty: -bounds.origin.y,
            ..IDENTITY
        };
        let mut sum = [0.0f64; 4];
        for pixel in &pixels {
            for (total, channel) in sum.iter_mut().zip(pixel) {
                *total += f64::from(*channel);
            }
        }
        let weight = if sum[3] > 0.0 { sum[3] } else { 1.0 };
        let usual = [sum[0] / weight, sum[1] / weight, sum[2] / weight, alpha];
        let cell = (bounds.size.width.abs(), bounds.size.height.abs());
        let kept_step = |step: f64, side: f64| if step.abs() > 0.0 { step.abs() } else { side };
        Some(Arc::new(Self {
            width,
            height,
            pixels,
            to_cell: geometry::concat(back, from_corner),
            matrix_back: geometry::invert(matrix)?,
            cell,
            step: (kept_step(step.0, cell.0), kept_step(step.1, cell.1)),
            marker: usual.map(|channel| channel.to_bits() ^ 1),
        }))
    }
}

/// A tile where the graphics state's phase puts it.
pub(super) struct PlacedTile {
    tile: Arc<Tile>,
    /// How far the phase moved the pattern, in its own points.
    moved: (f64, f64),
}

impl PlacedTile {
    pub(super) fn new(tile: Arc<Tile>, phase: Size) -> Self {
        let back = tile.matrix_back;
        let moved = (
            back.a * phase.width + back.c * phase.height,
            back.b * phase.width + back.d * phase.height,
        );
        Self { tile, moved }
    }

    /// The premultiplied color at device pixel `(x, y)`.
    pub(super) fn at(&self, x: usize, y: usize) -> [f32; 4] {
        let (across, up) = geometry::apply(self.tile.to_cell, x as f64 + 0.5, y as f64 + 0.5);
        self.tile.at((across - self.moved.0, up - self.moved.1))
    }
}

fn side(points: f64, scale: f64) -> usize {
    (points.abs() * scale).ceil().clamp(1.0, LARGEST_SIDE) as usize
}

/// The tile of a pattern painted with `tint` (an uncolored one takes its color; both its alpha).
///
/// `base` is the context's transform when the pattern was set.
pub(super) fn pattern_tile(pattern: Id, tint: [f64; 4], base: Transform) -> Option<Arc<Tile>> {
    let cell = pattern_cell(pattern)?;
    let matrix = cell.matrix();
    let to_device = geometry::concat(matrix, base);
    let origin = geometry::apply(to_device, 0.0, 0.0);
    let length = |x: f64, y: f64| {
        let end = geometry::apply(to_device, x, y);
        (end.0 - origin.0).hypot(end.1 - origin.1)
    };
    match cell {
        PatternCell::Picture { picture, bounds, .. } => {
            let pixels = picture.straight_rgba()?;
            // The picture's first row is its top, which is where `y` is smallest for UIKit.
            let pixels = pixels.chunks_exact(4).map(|pixel| {
                let alpha = f32::from(pixel[3]) / 255.0;
                let channel = |lane: usize| f32::from(pixel[lane]) / 255.0 * alpha;
                [channel(0), channel(1), channel(2), alpha]
            });
            let pixels: Vec<_> = pixels.collect();
            let size = (picture.width, picture.height);
            let step = (bounds.size.width, bounds.size.height);
            Tile::new(size, pixels, (matrix, base), bounds, step, tint[3])
        }
        PatternCell::Drawn {
            bounds,
            step,
            is_colored,
            draw,
            info,
            ..
        } => {
            let width = side(bounds.size.width, length(1.0, 0.0));
            let height = side(bounds.size.height, length(0.0, 1.0));
            let context = bitmap_context_create(
                std::ptr::null_mut(),
                width,
                height,
                8,
                width * 4,
                space_create_rgb(),
                PREMULTIPLIED_LAST,
            );
            if context == 0 {
                return None;
            }
            if let Some(mut surface) = locked(context) {
                let across = width as f64 / bounds.size.width.abs().max(f64::MIN_POSITIVE);
                let up = height as f64 / bounds.size.height.abs().max(f64::MIN_POSITIVE);
                surface.state.ctm = Transform {
                    a: across,
                    b: 0.0,
                    c: 0.0,
                    d: up,
                    tx: -bounds.origin.x * across,
                    ty: -bounds.origin.y * up,
                };
                if !is_colored {
                    let stencil = [tint[0], tint[1], tint[2], 1.0];
                    (surface.state.fill, surface.state.stroke) = (stencil, stencil);
                }
            }
            if let Some(draw) = draw {
                draw(info, context);
            }
            let pixels = locked(context).map(|surface| {
                let bytes = surface.bytes_per_row * surface.height;
                let memory = unsafe { std::slice::from_raw_parts(surface.data, bytes) };
                let mut pixels = Vec::with_capacity(width * height);
                // The bitmap's last row is the pattern's lowest.
                for row in memory.chunks_exact(surface.bytes_per_row).rev() {
                    pixels.extend(
                        row.chunks_exact(4)
                            .map(|pixel| [0, 1, 2, 3].map(|lane| f32::from(pixel[lane]) / 255.0)),
                    );
                }
                pixels
            });
            counted::release(context);
            Tile::new((width, height), pixels?, (matrix, base), bounds, step, tint[3])
        }
    }
}

/// Makes `color` the fill (or stroke) of `context`, tiled when it carries a pattern.
pub(super) fn set_color(context: Id, color: Id, stroke: bool, function: &str) {
    let Some(rgba) = color_rgba(color) else { return };
    let pattern = color_pattern(color);
    let Some(base) = canvas(function, context).map(|surface| surface.state.ctm) else {
        return;
    };
    // The pattern draws into a context of its own, so this one is not held meanwhile.
    let tile = (pattern != 0).then(|| pattern_tile(pattern, rgba, base)).flatten();
    if let Some(mut surface) = canvas(function, context) {
        let value = tile.as_ref().map_or(rgba, |tile| tile.color());
        match stroke {
            true => (surface.state.stroke, surface.state.tiles[1]) = (value, tile),
            false => (surface.state.fill, surface.state.tiles[0]) = (value, tile),
        }
    }
}

/// `-[UIColor setFill]` and `-setStroke` for a color that may hold a pattern.
pub fn set_ui_color(context: Id, color: Id, stroke: bool) {
    set_color(context, color, stroke, "-[UIColor set]");
}

/// The box a patterned background fills.
pub struct SheetBox {
    pub size: Size,
    pub radius: f64,
    /// The corners left square, as `layers` numbers them.
    pub square: u8,
    /// Straight color and width of a border inside the edge.
    pub border: Option<([f64; 4], f64)>,
}

impl SheetBox {
    fn key(&self) -> SheetKey {
        let (color, width) = self.border.unwrap_or_default();
        let sides = [self.size.width, self.size.height, self.radius, width];
        let [across, down, radius, line] = sides.map(f64::to_bits);
        let [red, green, blue, alpha] = color.map(f64::to_bits);
        let square = u64::from(self.square);
        [
            across,
            down,
            radius ^ (square << 1),
            line,
            red,
            green,
            blue,
            alpha,
            square,
        ]
    }
}

/// Whether `color` paints with a pattern.
pub fn has_pattern(color: Id) -> bool {
    color_pattern(color) != 0
}

/// The picture of a patterned background color over a box, which lasts as long as the color.
///
/// The compositor draws plain colors itself, so a pattern has to reach it as a picture.
pub fn pattern_sheet(color: Id, area: &SheetBox) -> Option<Id> {
    let size = area.size;
    if !(has_pattern(color) && size.width > 0.0 && size.height > 0.0) {
        return None;
    }
    let key = area.key();
    if let Some(sheet) = kept_sheet(color, key) {
        return Some(sheet);
    }
    let scale = views::screen_points().2;
    let pixels = |points: f64| (points * scale).ceil().clamp(1.0, LARGEST_SHEET) as usize;
    let (width, height) = (pixels(size.width), pixels(size.height));
    let context = bitmap_context_create(
        std::ptr::null_mut(),
        width,
        height,
        8,
        width * 4,
        space_create_rgb(),
        PREMULTIPLIED_LAST,
    );
    if context == 0 {
        return None;
    }
    if let Some(mut surface) = locked(context) {
        // UIKit's way up: `y` goes down from the top, so the pattern starts at the top left.
        surface.state.ctm = Transform {
            a: width as f64 / size.width,
            b: 0.0,
            c: 0.0,
            d: -(height as f64 / size.height),
            tx: 0.0,
            ty: height as f64,
        };
    }
    set_color(context, color, false, "-[CALayer setBackgroundColor:]");
    if let Some(mut surface) = locked(context) {
        let bounds = Rect::new(0.0, 0.0, size.width, size.height);
        let mut outline = Outline::default();
        outline.partly_rounded_rect(bounds, area.radius, area.square, &surface.to_device());
        surface.fill_outline(&outline, false);
        if let Some((rgba, line)) = area.border.filter(|border| border.1 > 0.0) {
            let inner = Rect::new(line, line, size.width - 2.0 * line, size.height - 2.0 * line);
            if inner.size.width > 0.0 && inner.size.height > 0.0 {
                let radius = (area.radius - line).max(0.0);
                outline.partly_rounded_rect(inner, radius, area.square, &surface.to_device());
            }
            surface.state.fill = rgba;
            surface.fill_outline(&outline, true);
        }
    }
    let sheet = bitmap_context_create_image(context);
    counted::release(context);
    if sheet == 0 {
        return None;
    }
    keep_sheet(color, key, sheet);
    Some(sheet)
}

/// `+[UIColor colorWithPatternImage:]`.
pub extern "C" fn color_with_pattern_image(_this: Id, _: Sel, picture: Id) -> Id {
    pattern_color(picture).map_or(0, counted::autorelease)
}

/// `-[UIColor initWithPatternImage:]`.
pub extern "C" fn init_with_pattern_image(this: Id, _: Sel, picture: Id) -> Id {
    runtime::send(this, "release", &[]);
    pattern_color(picture).unwrap_or(0)
}

/// A color whose drawing repeats `picture`, with the picture's usual color where tiles can't go.
fn pattern_color(picture: Id) -> Option<Id> {
    let shown = shown_image(picture)?;
    let (bitmap, scale) = (shown.bitmap, shown.scale);
    // The picture's size in points follows its scale.
    let bounds = Rect::new(0.0, 0.0, bitmap.width as f64 / scale, bitmap.height as f64 / scale);
    let pattern = image_pattern(bitmap, bounds);
    let usual = pattern_tile(pattern, [0.0, 0.0, 0.0, 1.0], IDENTITY)?.color();
    let color = make_color(usual);
    keep_pattern_color(color, space_create_rgb(), pattern);
    Some(color)
}
