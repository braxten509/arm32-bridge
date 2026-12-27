//! Bitmap drawing canvas state, graphics state stack, transparency layers, and drop shadows.
//!
//! Used by `super` (`apple::graphics::drawing`), `canvas_paint`, `canvas_bitmap`, `context_calls`,
//! `compose`, `shapes`, `text`, and `render` to hold per-context pixel buffers, transform and
//! style state, pixel-area bounds, and nested transparency layers.
//!
//! Uses `super::color_space`, `super::compose`, `super::pixel_format`, `super::shapes`,
//! and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: transparency-layer pixel budget and test hook, `GraphicsState`/`Shadow`/
//! `Under`/`Area`/`Canvas`/`ContextState`/`Blend` types, `Canvas` lifecycle/layer/area/snapshot
//! methods, and the `standard` rectangle helper.

use std::sync::{Arc, Mutex};

use super::clip::Clip;
use super::color_space::space_components;
use super::compose;
use super::pattern_tiles::{PlacedTile, Tile};
use super::pixel_format::{
    context_supported, layout, premultiply, scaled, Bitmap, Layout, Space, ALPHA_MASK, ALPHA_NONE, PREMULTIPLIED_LAST,
};
use super::shapes;
use crate::apple::graphics::geometry::{self, Rect, Size, Transform, IDENTITY};

/// Maximum pixels held by all open transparency layers at once (four large compose buffers).
const LAYER_PIXELS: usize = 16_000_000;

#[cfg(test)]
thread_local! {
    /// Device-pixel area covered by the most recent transparency layer begun on this thread.
    pub(in crate::apple::graphics) static LAST_LAYER: std::cell::Cell<Area> =
        const { std::cell::Cell::new(Area::NONE) };
}

#[derive(Clone)]
pub(super) struct GraphicsState {
    pub(super) ctm: Transform,
    /// Straight red, green, blue, alpha.
    pub(super) fill: [f64; 4],
    pub(super) alpha: f64,
    pub(super) stroke: [f64; 4],
    pub(super) line_width: f64,
    /// Color spaces used by `CGContextSetFillColor` and `CGContextSetStrokeColor`.
    pub(super) fill_space: Space,
    pub(super) stroke_space: Space,
    /// Active `CGBlendMode` passed to `shapes::composite`.
    pub(super) blend_mode: i32,
    /// Where drawing is let through; none lets it through everywhere.
    pub(super) clip: Option<Clip>,
    /// Active `CGTextDrawingMode` (fill, stroke, or both).
    pub(super) text_mode: i32,
    /// Active shadow state (`CGContextSetShadow`): device-pixel offset (y up), blur, and color.
    pub(super) shadow: Option<Shadow>,
    /// `CGLineCap` (butt 0, round 1, square 2) and `CGLineJoin` (miter 0, round 1, bevel 2).
    pub(super) line_cap: i32,
    pub(super) line_join: i32,
    pub(super) miter_limit: f64,
    pub(super) dash: Option<Arc<(f64, Vec<f64>)>>,
    /// The patterns set with the fill and the stroke color.
    pub(super) tiles: [Option<Arc<Tile>>; 2],
    /// How far `CGContextSetPatternPhase` moved patterns, also those already set.
    pub(super) pattern_phase: Size,
    /// The spaces that uncolored patterns take their fill and stroke colors in.
    pub(super) tint_spaces: [Space; 2],
}

impl GraphicsState {
    /// The pattern that `color` was set with, while it is still the fill or stroke color.
    pub(super) fn tile_for(&self, color: [f64; 4]) -> Option<PlacedTile> {
        let mut tiles = self.tiles.iter().flatten();
        let tile = tiles.find(|tile| tile.stands_for(color))?;
        Some(PlacedTile::new(tile.clone(), self.pattern_phase))
    }

    pub(super) fn new() -> GraphicsState {
        GraphicsState {
            ctm: IDENTITY,
            fill: [0.0, 0.0, 0.0, 1.0],
            alpha: 1.0,
            stroke: [0.0, 0.0, 0.0, 1.0],
            line_width: 1.0,
            // A fresh context starts in DeviceGray (UIKit switches to DeviceRGB for drawRect:).
            fill_space: Space::Gray,
            stroke_space: Space::Gray,
            blend_mode: 0,
            clip: None,
            text_mode: 0,
            shadow: None,
            line_cap: 0,
            line_join: 0,
            miter_limit: 10.0,
            dash: None,
            tiles: [None, None],
            pattern_phase: Size::default(),
            tint_spaces: [Space::None; 2],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shadow {
    pub(super) offset: (f64, f64),
    pub(super) blur: f64,
    pub(super) color: [f64; 4],
}

impl Shadow {
    /// Returns the pixel spread radius of the three-pass box blur approximation.
    pub(super) fn reach(&self) -> i64 {
        (1.5 * self.blur).ceil() as i64 + 2
    }

    /// Returns the shadow offset rounded to whole device pixels (y up).
    pub(super) fn step(&self) -> (i64, i64) {
        (self.offset.0.round() as i64, self.offset.1.round() as i64)
    }
}

/// Backing pixels and graphics state saved while a transparency layer is open.
pub(super) struct Under {
    pub(super) data: *mut u8,
    pub(super) owned: Option<Vec<u8>>,
    pub(super) layout: Layout,
    pub(super) bytes_per_row: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) state: GraphicsState,
    /// Placement of the transparency layer on the underlying canvas (may extend past edges).
    pub(super) area: Area,
    /// True when the pixel budget was exceeded and drawing went straight onto the canvas.
    pub(super) direct: bool,
    /// Coverage buffer saved from the underlying canvas (`Canvas::cover`).
    pub(super) cover: Option<Vec<f32>>,
    /// Depth of `Canvas::saved` when the transparency layer opened so restores cannot cross it.
    pub(super) saved_depth: usize,
}

/// Device-pixel bounding box `x0..x1`, `y0..y1` (y up), allowing coordinates outside the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::apple::graphics) struct Area {
    pub(super) x0: i64,
    pub(super) y0: i64,
    pub(super) x1: i64,
    pub(super) y1: i64,
}

impl Area {
    pub(in crate::apple::graphics) const NONE: Area = Area {
        x0: 0,
        y0: 0,
        x1: 0,
        y1: 0,
    };

    pub(super) fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    pub(super) fn pixels(self) -> usize {
        if self.is_empty() {
            0
        } else {
            ((self.x1 - self.x0) * (self.y1 - self.y0)) as usize
        }
    }

    pub(super) fn meet(self, other: Area) -> Area {
        Area {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    /// Returns the smallest bounding box containing both areas.
    pub(super) fn join(self, other: Area) -> Area {
        Area {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    pub(super) fn grown(self, by: i64) -> Area {
        Area {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }

    pub(super) fn moved(self, (delta_x, delta_y): (i64, i64)) -> Area {
        Area {
            x0: self.x0 + delta_x,
            y0: self.y0 + delta_y,
            x1: self.x1 + delta_x,
            y1: self.y1 + delta_y,
        }
    }
}

pub struct Canvas {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) bits_per_pixel: usize,
    pub(super) bytes_per_row: usize,
    pub(super) info: u32,
    pub(super) space: Space,
    pub(super) layout: Layout,
    pub(super) data: *mut u8,
    pub(super) owned: Option<Vec<u8>>,
    pub(super) state: GraphicsState,
    pub(super) saved: Vec<GraphicsState>,
    /// Current path being constructed, stored in device space.
    pub(super) path: shapes::Outline,
    /// Active text transform (`CGContextSetTextMatrix`, whose `(tx, ty)` is `CGContextGetTextPosition`).
    pub(crate) text_matrix: Transform,
    /// Stack of open transparency layers (innermost last).
    pub(super) layers: Vec<Under>,
    /// Per-pixel coverage buffer for shadowed layers composited in clear-sensitive blend modes.
    pub(super) cover: Option<Vec<f32>>,
    /// The pattern being painted with, while a fill or stroke runs.
    pub(super) tile: Option<PlacedTile>,
}

// Memory belongs either to the game or to `owned` and is only accessed under the context mutex.
unsafe impl Send for Canvas {}

/// Backing mutex state of a `CGContext` Objective-C wrapper.
pub(super) struct ContextState(pub(super) Mutex<Canvas>);

pub(super) enum Blend {
    Over,
    Clear,
    /// Source replaces destination (`kCGBlendModeCopy`) weighted by pixel coverage.
    Copy,
}

impl Canvas {
    /// Gives a context that owns its pixels a new size, blank and with a fresh graphics state.
    ///
    /// False when the pixels are the program's own or a transparency layer is open.
    pub(super) fn resize(&mut self, width: usize, height: usize) -> bool {
        if self.owned.is_none() || !self.layers.is_empty() {
            return false;
        }
        let empty = std::ptr::null_mut();
        let Ok(fresh) = Canvas::new(empty, width, height, 8, width * 4, Space::Rgb, PREMULTIPLIED_LAST) else {
            return false;
        };
        *self = fresh;
        true
    }

    /// Creates a bitmap context over `data` (or newly zeroed memory if null), or returns an error.
    pub(super) fn new(
        data: *mut u8,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: Space,
        info: u32,
    ) -> Result<Canvas, String> {
        let bits_per_pixel = match (space, info & ALPHA_MASK) {
            (Space::Rgb, ALPHA_NONE) => 24,
            (Space::Rgb, _) => 32,
            (Space::Gray, ALPHA_NONE) => 8,
            (Space::Gray, _) => 16,
            (Space::None | Space::Indexed(_), _) => 8,
            (Space::Managed(model), ALPHA_NONE) => 8 * model.components(),
            (Space::Managed(model), _) if model.components() == 1 => 16,
            (Space::Managed(_), _) => 32,
        } * bits_per_component
            / 8;
        let layout = match layout(space, bits_per_component, bits_per_pixel, info) {
            Some(layout) if context_supported(space, bits_per_pixel, info) => layout,
            _ => {
                return Err(format!(
                    "unsupported parameter combination: {bits_per_component} integer bits/component; {bits_per_pixel} bits/pixel; {}-component color space; bitmap info {info:#x}",
                    space_components(space)
                ))
            }
        };
        if width == 0 || height == 0 {
            return Err(format!("invalid data width/height {width}x{height}"));
        }
        let least = width * layout.bytes;
        let bytes_per_row = match bytes_per_row {
            // Core Graphics aligns self-allocated rows to 32 bytes (CGBitmapGetAlignedBytesPerRow).
            0 if data.is_null() => (least + 31) & !31,
            0 => least,
            row_bytes if row_bytes < least => {
                return Err(format!(
                    "invalid data bytes/row: should be at least {least} for {bits_per_component} integer bits/component, {} components",
                    space_components(space)
                ))
            }
            row_bytes => row_bytes,
        };
        let (data, owned) = if data.is_null() {
            let mut memory = vec![0u8; bytes_per_row * height];
            (memory.as_mut_ptr(), Some(memory))
        } else {
            (data, None)
        };
        Ok(Canvas {
            width,
            height,
            bits_per_pixel,
            bytes_per_row,
            info,
            space,
            layout,
            data,
            owned,
            state: GraphicsState::new(),
            saved: Vec::new(),
            path: shapes::Outline::default(),
            text_matrix: IDENTITY,
            layers: Vec::new(),
            cover: None,
            tile: None,
        })
    }

    pub(super) fn close(&mut self) {
        self.owned = None;
        // Release clip masks and saved state alongside the pixel buffer.
        self.state = GraphicsState::new();
        self.saved = Vec::new();
        self.path = shapes::Outline::default();
        self.text_matrix = IDENTITY;
        self.layers = Vec::new();
        self.cover = None;
        self.data = std::ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }

    pub(super) fn memory(&mut self) -> &mut [u8] {
        if self.data.is_null() {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.data, self.bytes_per_row * self.height) }
    }

    /// Opens a transparency layer (`CGContextBeginTransparencyLayer`) over an optional pixel `area`.
    ///
    /// Subsequent drawing targets clear premultiplied RGBA pixels with alpha 1, normal blend,
    /// no shadow, and no clip; the saved context state applies when `end_layer` composites it.
    ///
    /// If opening the layer would exceed `LAYER_PIXELS`, drawing continues directly onto the
    /// canvas with shadow cleared. `drawing` marks single shadowed draws needing coverage tracking.
    pub(in crate::apple::graphics) fn begin_layer(&mut self, area: Option<Area>, drawing: bool) {
        let canvas = self.whole();
        let wanted = match self.state.shadow {
            Some(shadow) => canvas.join(canvas.moved((-shadow.step().0, -shadow.step().1)).grown(shadow.reach())),
            None => canvas,
        };
        let mut region = area.map_or(wanted, |area| area.meet(wanted));
        if region.is_empty() {
            // Nothing can show: allocate one off-canvas pixel and drop it on end.
            region = Area {
                x0: canvas.x1,
                y0: canvas.y1,
                x1: canvas.x1 + 1,
                y1: canvas.y1 + 1,
            };
        }
        #[cfg(test)]
        LAST_LAYER.with(|last| last.set(region));
        let held: usize = self
            .layers
            .iter()
            .filter(|under| !under.direct)
            .map(|under| under.area.pixels())
            .sum();
        let (width, height) = (self.width, self.height);
        if held + region.pixels() > LAYER_PIXELS {
            crate::log!(
                "CGContextBeginTransparencyLayer: {}x{} is past the layer budget; drawn straight on",
                region.x1 - region.x0,
                region.y1 - region.y0
            );
            let under = Under {
                data: self.data,
                owned: None,
                layout: self.layout,
                bytes_per_row: self.bytes_per_row,
                width,
                height,
                state: self.state.clone(),
                area: canvas,
                direct: true,
                cover: None,
                saved_depth: self.saved.len(),
            };
            self.state.shadow = None;
            self.layers.push(under);
            return;
        }
        let (w, h) = ((region.x1 - region.x0) as usize, (region.y1 - region.y0) as usize);
        let mut pixels = vec![0u8; w * h * 4];
        let keeps_cover = drawing && shapes::clear_source_counts(self.state.blend_mode);
        let cover = std::mem::replace(&mut self.cover, keeps_cover.then(|| vec![0.0; w * h]));
        let under = Under {
            data: self.data,
            owned: self.owned.take(),
            layout: self.layout,
            bytes_per_row: self.bytes_per_row,
            width,
            height,
            state: self.state.clone(),
            area: region,
            direct: false,
            cover,
            saved_depth: self.saved.len(),
        };
        self.data = pixels.as_mut_ptr();
        self.owned = Some(pixels);
        self.layout = layout(Space::Rgb, 8, 32, PREMULTIPLIED_LAST).expect("RGBA layout");
        (self.width, self.height, self.bytes_per_row) = (w, h, w * 4);
        let shift = (-region.x0 as f64, -region.y0 as f64);
        (self.state.ctm.tx, self.state.ctm.ty) = (self.state.ctm.tx + shift.0, self.state.ctm.ty + shift.1);
        self.path.shift(shift);
        self.state.alpha = 1.0;
        self.state.blend_mode = 0;
        self.state.shadow = None;
        self.state.clip = None;
        self.layers.push(under);
    }

    /// Composites the innermost transparency layer onto the canvas (`CGContextEndTransparencyLayer`).
    pub(in crate::apple::graphics) fn end_layer(&mut self) {
        let Some(under) = self.layers.pop() else { return };
        self.saved.truncate(under.saved_depth);
        if under.direct {
            self.state = under.state;
            return;
        }
        let pixels = self.owned.take().unwrap_or_default();
        let (w, h) = (self.width, self.height);
        self.data = under.data;
        self.owned = under.owned;
        self.layout = under.layout;
        (self.width, self.height, self.bytes_per_row) = (under.width, under.height, under.bytes_per_row);
        self.state = under.state;
        self.path.shift((under.area.x0 as f64, under.area.y0 as f64));
        let cover = std::mem::replace(&mut self.cover, under.cover);
        if pixels.len() == w * h * 4 {
            self.put_down(&pixels, w, h, under.area, cover.as_deref());
        }
    }

    /// Runs `draw` inside a temporary transparency layer when a shadow is active.
    ///
    /// `area` computes the device-pixel bounds of the draw; `draw` receives the device-space
    /// offset needed to shift any prebuilt outlines into the layer's coordinate origin.
    pub(super) fn shadowed(&mut self, area: impl FnOnce(&Canvas) -> Area, draw: impl FnOnce(&mut Canvas, (f64, f64))) {
        if self.state.shadow.is_none() {
            return draw(self, (0.0, 0.0));
        }
        let area = area(self);
        self.begin_layer(Some(area), true);
        let shift = match self.layers.last() {
            Some(under) if !under.direct => (-under.area.x0 as f64, -under.area.y0 as f64),
            _ => (0.0, 0.0),
        };
        draw(self, shift);
        self.end_layer();
    }

    /// Returns the full device-pixel bounding box of the active canvas or layer.
    pub(super) fn whole(&self) -> Area {
        Area {
            x0: 0,
            y0: 0,
            x1: self.width as i64,
            y1: self.height as i64,
        }
    }

    /// Expands a device-space box `(left, bottom, right, top)` by `margin` pixels on every side.
    pub(in crate::apple::graphics) fn area_around(
        &self,
        (left, bottom, right, top): (f64, f64, f64, f64),
        margin: f64,
    ) -> Area {
        // NaN maps to 0 and infinite bounds clamp safely inside i64 range.
        let clamp_coord = |value: f64| value.clamp(-1e12, 1e12) as i64;
        Area {
            x0: clamp_coord((left - margin).floor()),
            y0: clamp_coord((bottom - margin).floor()),
            x1: clamp_coord((right + margin).ceil()),
            y1: clamp_coord((top + margin).ceil()),
        }
    }

    /// Returns the device-pixel bounding box touched by a user-space rectangle.
    pub(super) fn rect_area(&self, rect: Rect) -> Area {
        let rect = standard(rect);
        let corners = [
            (rect.origin.x, rect.origin.y),
            (rect.origin.x + rect.size.width, rect.origin.y),
            (rect.origin.x, rect.origin.y + rect.size.height),
            (rect.origin.x + rect.size.width, rect.origin.y + rect.size.height),
        ]
        .map(|(x, y)| geometry::apply(self.state.ctm, x, y));
        let (xs, ys) = (corners.map(|point| point.0), corners.map(|point| point.1));
        let low = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
        let high = |values: [f64; 4]| values.into_iter().fold(f64::NEG_INFINITY, f64::max);
        self.area_around((low(xs), low(ys), high(xs), high(ys)), 1.0)
    }

    /// Copies the context's base pixels (beneath any open transparency layers) into a `Bitmap`.
    pub(super) fn snapshot(&mut self) -> Bitmap {
        let (width, height, bytes_per_row, data) = self.base();
        let data = if data.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(data, bytes_per_row * height) }.to_vec()
        };
        Bitmap {
            width,
            height,
            bits_per_pixel: self.bits_per_pixel,
            bytes_per_row,
            info: self.info,
            space: self.space,
            data,
        }
    }

    /// Returns the context's base `(width, height, bytes_per_row, data)` beneath open layers.
    pub(super) fn base(&self) -> (usize, usize, usize, *mut u8) {
        match self.layers.first() {
            Some(under) => (under.width, under.height, under.bytes_per_row, under.data),
            None => (self.width, self.height, self.bytes_per_row, self.data),
        }
    }

    /// Composites a transparency layer's RGBA pixels (and optional shadow) back onto the canvas.
    ///
    /// Applies the active alpha, blend mode, clip mask, and drop shadow; transparent layer
    /// pixels only affect modes where clear source pixels matter, bounded by `cover`.
    fn put_down(&mut self, pixels: &[u8], w: usize, h: usize, at: Area, cover: Option<&[f32]>) {
        let (width, height) = (self.width as i64, self.height as i64);
        // Maps a layer pixel (column, top-down row) to device coordinates (x, y up).
        let place = |column: i64, row: i64| (at.x0 + column, at.y0 + h as i64 - 1 - row);
        let inside = |(x, y): (i64, i64)| (0..width).contains(&x) && (0..height).contains(&y);
        let source = layout(Space::Rgb, 8, 32, PREMULTIPLIED_LAST).expect("RGBA layout");
        let alpha = self.state.alpha as f32;
        if let Some(shadow) = self.state.shadow {
            // Pad alpha coverage around the layer so the blur can spread outward.
            let reach = shadow.reach() as usize;
            let (blur_width, blur_height) = (w + 2 * reach, h + 2 * reach);
            let mut blurred = vec![0f32; blur_width * blur_height];
            for row in 0..h {
                for column in 0..w {
                    blurred[(row + reach) * blur_width + column + reach] =
                        pixels[(row * w + column) * 4 + 3] as f32 / 255.0;
                }
            }
            // Quartz's blur radius is roughly twice the Gaussian standard deviation.
            let blurred = compose::blur(blurred, blur_width, blur_height, shadow.blur / 2.0);
            let (step_x, step_y) = shadow.step();
            let color = scaled(premultiply(shadow.color), alpha);
            for blur_row in 0..blur_height {
                for blur_x in 0..blur_width {
                    let weight = blurred[blur_row * blur_width + blur_x];
                    let (x, y) = place(blur_x as i64 - reach as i64, blur_row as i64 - reach as i64);
                    let (x, y) = (x + step_x, y + step_y);
                    if weight > 0.0 && inside((x, y)) {
                        self.blend(
                            x as usize,
                            y as usize,
                            scaled(color, weight.min(1.0)),
                            1.0,
                            &Blend::Over,
                        );
                    }
                }
            }
        }
        let clear_counts = shapes::clear_source_counts(self.state.blend_mode);
        for row in 0..h {
            for column in 0..w {
                let from = (row * w + column) * 4;
                let (x, y) = place(column as i64, row as i64);
                if (pixels[from + 3] == 0 && !clear_counts) || !inside((x, y)) {
                    continue;
                }
                let color = source.read(&pixels[from..from + 4]);
                // Unscale partially covered shadow-layer pixels back to their own color.
                let (color, weight) = match cover {
                    Some(cover) => match cover[(h - 1 - row) * w + column] {
                        amount if amount <= 0.0 => continue,
                        amount if amount < 1.0 => (scaled(color, 1.0 / amount).map(|channel| channel.min(1.0)), amount),
                        _ => (color, 1.0),
                    },
                    None => (color, 1.0),
                };
                self.blend(x as usize, y as usize, scaled(color, alpha), weight, &Blend::Over);
            }
        }
    }
}

/// Normalizes a rectangle so its width and height are non-negative.
pub(super) fn standard(rect: Rect) -> Rect {
    let mut rect = rect;
    if rect.size.width < 0.0 {
        rect.origin.x += rect.size.width;
        rect.size.width = -rect.size.width;
    }
    if rect.size.height < 0.0 {
        rect.origin.y += rect.size.height;
        rect.size.height = -rect.size.height;
    }
    rect
}
