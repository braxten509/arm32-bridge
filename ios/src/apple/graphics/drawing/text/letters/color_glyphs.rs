//! Glyphs that are little pictures (emoji): out of a font's own pictures, or painted from its colored layers.
//!
//! Used by `text::drawing` and `core_text::font_metrics`. Uses `ttf_parser`, `drawing::{image_decode, shapes}`.
//!
//! Main parts, in order: `ColorGlyph` and `color_glyph` with its store, stored pictures, and `Layers`, which paints.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ttf_parser::colr::{ClipBox, CompositeMode, GradientExtend, Paint, Painter};
use ttf_parser::{GlyphId, OutlineBuilder, RasterImageFormat, RgbaColor, Transform};

use super::super::super::shapes::{composite, Outline};
use super::super::super::{image_decode, Bitmap, Space, PREMULTIPLIED_LAST};
use super::super::fonts::LoadedFace;

/// Pixels a painted glyph has for the font's size: enough for letters of 60 points on the sharpest screens.
const PAINTED: usize = 160;
/// Room round the letter's own square, for pictures that reach over it, as a share of the size.
const MARGIN: f64 = 0.25;
/// Pictures are not halved below this many pixels.
const SMALLEST: usize = 24;
/// Pieces a layer's curves are cut into.
const CURVE_STEPS: usize = 8;

/// A picture glyph; its place is told as shares of the font's size, up from the line the letters stand on.
pub(crate) struct ColorGlyph {
    /// The picture, then each half as big as the one before.
    pictures: Vec<Bitmap>,
    pub(crate) left: f64,
    pub(crate) bottom: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl ColorGlyph {
    fn new(picture: Bitmap, place: (f64, f64, f64, f64)) -> ColorGlyph {
        let mut pictures = vec![picture];
        while let Some(last) = pictures.last().filter(|last| last.width.min(last.height) > SMALLEST) {
            pictures.push(half(last));
        }
        let (left, bottom, width, height) = place;
        ColorGlyph {
            pictures,
            left,
            bottom,
            width,
            height,
        }
    }

    /// The smallest picture that has at least this many pixels from top to bottom.
    pub(crate) fn picture_for(&self, pixels: f64) -> &Bitmap {
        let big_enough = |picture: &&Bitmap| picture.height as f64 >= pixels;
        self.pictures.iter().rev().find(big_enough).unwrap_or(&self.pictures[0])
    }
}

/// A picture of 8-bit red, green, blue and alpha, colors multiplied by alpha.
fn bitmap(width: usize, height: usize, data: Vec<u8>) -> Bitmap {
    Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    }
}

fn half(picture: &Bitmap) -> Bitmap {
    let (width, height) = (picture.width / 2, picture.height / 2);
    let part =
        |across: usize, down: usize, at: usize| u32::from(picture.data[(down * picture.width + across) * 4 + at]);
    let mut data = Vec::with_capacity(width * height * 4);
    for place in 0..width * height * 4 {
        let (across, down, at) = (place / 4 % width * 2, place / 4 / width * 2, place % 4);
        let sum = part(across, down, at)
            + part(across + 1, down, at)
            + part(across, down + 1, at)
            + part(across + 1, down + 1, at);
        data.push(((sum + 2) / 4) as u8);
    }
    bitmap(width, height, data)
}

/// The picture of a glyph, or None if it is a plain outline.
pub(crate) fn color_glyph(loaded: LoadedFace, glyph: u16) -> Option<Arc<ColorGlyph>> {
    type Store = HashMap<(usize, u16), Option<Arc<ColorGlyph>>>;
    static STORE: Mutex<Option<Store>> = Mutex::new(None);
    let tables = loaded.face.tables();
    if tables.colr.is_none() && tables.cbdt.is_none() && tables.sbix.is_none() {
        return None;
    }
    let mut store = STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (std::ptr::from_ref(loaded.face) as usize, glyph);
    let made = store.get_or_insert_with(HashMap::new).entry(key);
    made.or_insert_with(|| stored(loaded, glyph).or_else(|| painted(loaded, glyph)).map(Arc::new))
        .clone()
}

fn stored(loaded: LoadedFace, glyph: u16) -> Option<ColorGlyph> {
    let image = loaded.face.glyph_raster_image(GlyphId(glyph), u16::MAX)?;
    if image.format != RasterImageFormat::PNG {
        return None;
    }
    let (picture, _) = image_decode::decode(image.data)?;
    let size = f64::from(image.pixels_per_em.max(1));
    let (width, height) = (picture.width, picture.height);
    let mut data = picture.straight_rgba()?;
    for pixel in data.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        for part in &mut pixel[..3] {
            *part = ((u32::from(*part) * alpha + 127) / 255) as u8;
        }
    }
    let place = (
        f64::from(image.x) / size,
        f64::from(image.y) / size,
        width as f64 / size,
        height as f64 / size,
    );
    Some(ColorGlyph::new(bitmap(width, height, data), place))
}

fn painted(loaded: LoadedFace, glyph: u16) -> Option<ColorGlyph> {
    let face = loaded.face;
    if !face.is_color_glyph(GlyphId(glyph)) {
        return None;
    }
    let units = f64::from(face.units_per_em().max(1));
    let wide = f64::from(face.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0)) / units;
    let width = wide.max(1.0) + 2.0 * MARGIN;
    let height = 1.0 + 2.0 * MARGIN;
    let below = (f64::from(-face.descender()) / units).max(0.0) + MARGIN;
    let scale = PAINTED as f64 / units;
    let across = (width * PAINTED as f64).ceil() as usize;
    let up = (height * PAINTED as f64).ceil() as usize;
    let mut layers = Layers {
        loaded,
        width: across,
        height: up,
        to_pixels: Transform::new(
            scale as f32,
            0.0,
            0.0,
            -scale as f32,
            (MARGIN * PAINTED as f64) as f32,
            up as f32 - (below * PAINTED as f64) as f32,
        ),
        transforms: Vec::new(),
        clips: Vec::new(),
        outline: Outline::default(),
        surfaces: vec![(vec![[0.0; 4]; across * up], CompositeMode::SourceOver)],
    };
    let black = RgbaColor::new(0, 0, 0, 255);
    face.paint_color_glyph(GlyphId(glyph), 0, black, &mut layers)?;
    let (surface, _) = layers.surfaces.pop()?;
    let bytes = surface
        .iter()
        .flatten()
        .map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
    let size = PAINTED as f64;
    let place = (-MARGIN, -below, across as f64 / size, up as f64 / size);
    Some(ColorGlyph::new(bitmap(across, up, bytes.collect()), place))
}

/// Paints a glyph's layers one over the other, in pixels from the top; colors carry their alpha already.
struct Layers {
    loaded: LoadedFace,
    width: usize,
    height: usize,
    to_pixels: Transform,
    transforms: Vec<Transform>,
    /// How much of each pixel every clip lets through, the inner ones cut by the outer.
    clips: Vec<Vec<f32>>,
    outline: Outline,
    surfaces: Vec<(Vec<[f32; 4]>, CompositeMode)>,
}

/// Collects an outline, its points moved by a transform.
struct Moved<'a>(&'a mut Outline, Transform, (f32, f32));

impl Moved<'_> {
    fn to(&mut self, x: f32, y: f32) -> (f64, f64) {
        self.2 = (x, y);
        moved(self.1, x, y)
    }

    /// A curve through its points at `CURVE_STEPS` places; two control points, the same twice for a simple curve.
    fn curve(&mut self, point: impl Fn((f32, f32), f32) -> (f32, f32), end: (f32, f32)) {
        let start = self.2;
        for step in 1..=CURVE_STEPS {
            let (x, y) = point(start, step as f32 / CURVE_STEPS as f32);
            let there = moved(self.1, x, y);
            self.0.line_to(there);
        }
        self.2 = end;
    }
}

fn moved(transform: Transform, x: f32, y: f32) -> (f64, f64) {
    let across = transform.a * x + transform.c * y + transform.e;
    let down = transform.b * x + transform.d * y + transform.f;
    (f64::from(across), f64::from(down))
}

impl OutlineBuilder for Moved<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let point = self.to(x, y);
        self.0.move_to(point);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let point = self.to(x, y);
        self.0.line_to(point);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let mix = |from: f32, pull: f32, to: f32, share: f32| {
            let rest = 1.0 - share;
            rest * rest * from + 2.0 * rest * share * pull + share * share * to
        };
        self.curve(
            |from, share| (mix(from.0, x1, x, share), mix(from.1, y1, y, share)),
            (x, y),
        );
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let mix = |from: f32, first: f32, second: f32, to: f32, share: f32| {
            let rest = 1.0 - share;
            let pulls = 3.0 * rest * rest * share * first + 3.0 * rest * share * share * second;
            rest * rest * rest * from + pulls + share * share * share * to
        };
        let place = |from: (f32, f32), share: f32| (mix(from.0, x1, x2, x, share), mix(from.1, y1, y2, y, share));
        self.curve(place, (x, y));
    }

    fn close(&mut self) {
        self.0.close();
    }
}

impl Layers {
    fn transform(&self) -> Transform {
        let inner = self.transforms.last().copied().unwrap_or_default();
        Transform::combine(self.to_pixels, inner)
    }

    fn cover(&self) -> Vec<f32> {
        self.outline.cover(false, self.width, self.height)
    }

    fn clip(&mut self, mut cover: Vec<f32>) {
        if let Some(outer) = self.clips.last() {
            for (part, outer) in cover.iter_mut().zip(outer) {
                *part *= outer;
            }
        }
        self.clips.push(cover);
    }

    /// Fills the outline, or all the clip lets through, with a color for each place in the font's units.
    fn fill(&mut self, color: impl Fn(f32, f32) -> [f32; 4]) {
        let Some(clip) = self.clips.last() else { return };
        let Some(back) = inverted(self.transform()) else { return };
        let Some((surface, _)) = self.surfaces.last_mut() else {
            return;
        };
        for (place, (pixel, &cover)) in surface.iter_mut().zip(clip).enumerate() {
            if cover <= 0.0 {
                continue;
            }
            let (across, down) = (place % self.width, place / self.width);
            let (x, y) = moved(back, across as f32 + 0.5, down as f32 + 0.5);
            let source = color(x as f32, y as f32).map(|part| part * cover);
            *pixel = std::array::from_fn(|at| source[at] + pixel[at] * (1.0 - source[3]));
        }
    }
}

fn inverted(transform: Transform) -> Option<Transform> {
    let Transform { a, b, c, d, e, f } = transform;
    let size = a * d - b * c;
    (size.abs() > f32::EPSILON).then(|| {
        let turned = |x: f32, y: f32| ((d * x - c * y) / size, (a * y - b * x) / size);
        let (back_x, back_y) = turned(e, f);
        Transform::new(d / size, -b / size, -c / size, a / size, -back_x, -back_y)
    })
}

fn color_of(color: RgbaColor) -> [f32; 4] {
    let alpha = f32::from(color.alpha) / 255.0;
    let part = |part: u8| f32::from(part) / 255.0 * alpha;
    [part(color.red), part(color.green), part(color.blue), alpha]
}

/// The color of a row of stops at a place, continued beyond its ends as `extend` says.
fn color_at(stops: &[(f32, [f32; 4])], place: f32, extend: GradientExtend) -> [f32; 4] {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return [0.0; 4];
    };
    let length = last.0 - first.0;
    let place = match extend {
        _ if length <= 0.0 => place,
        GradientExtend::Pad => place,
        GradientExtend::Repeat => first.0 + (place - first.0).rem_euclid(length),
        GradientExtend::Reflect => {
            let turn = (place - first.0).rem_euclid(2.0 * length);
            first.0 + turn.min(2.0 * length - turn)
        }
    };
    let Some(after) = stops.iter().position(|stop| stop.0 > place) else {
        return last.1;
    };
    if after == 0 {
        return first.1;
    }
    let (before, next) = (stops[after - 1], stops[after]);
    let share = (place - before.0) / (next.0 - before.0);
    std::array::from_fn(|at| before.1[at] + (next.1[at] - before.1[at]) * share)
}

/// How far along a gradient between two circles a point lies.
fn between_circles(from: (f32, f32, f32), to: (f32, f32, f32), point: (f32, f32)) -> Option<f32> {
    let (x, y, radius) = (to.0 - from.0, to.1 - from.1, to.2 - from.2);
    let (point_x, point_y) = (point.0 - from.0, point.1 - from.1);
    // The place solves `square * place² - 2 * half * place + rest = 0`.
    let square = x * x + y * y - radius * radius;
    let half = point_x * x + point_y * y + from.2 * radius;
    let rest = point_x * point_x + point_y * point_y - from.2 * from.2;
    let fits = |place: &f32| from.2 + place * radius >= 0.0;
    if square.abs() < 1e-6 {
        return Some(rest / (2.0 * half)).filter(|place| place.is_finite()).filter(fits);
    }
    let under_root = half * half - square * rest;
    (under_root >= 0.0).then(|| under_root.sqrt()).and_then(|root| {
        let (one, other) = ((half + root) / square, (half - root) / square);
        [one.max(other), one.min(other)].into_iter().find(fits)
    })
}

impl<'a> Painter<'a> for Layers {
    fn outline_glyph(&mut self, glyph: GlyphId) {
        self.outline = Outline::default();
        let transform = self.transform();
        let mut into = Moved(&mut self.outline, transform, (0.0, 0.0));
        let _ = self.loaded.face.outline_glyph(glyph, &mut into);
    }

    fn paint(&mut self, paint: Paint<'a>) {
        let coordinates = self.loaded.face.variation_coordinates();
        let sorted = |stops: &mut dyn Iterator<Item = ttf_parser::colr::ColorStop>| {
            let mut stops: Vec<_> = stops.map(|stop| (stop.stop_offset, color_of(stop.color))).collect();
            stops.sort_by(|one, other| one.0.total_cmp(&other.0));
            stops
        };
        match paint {
            Paint::Solid(color) => {
                let color = color_of(color);
                self.fill(|_, _| color);
            }
            Paint::LinearGradient(line) => {
                let stops = sorted(&mut line.stops(0, coordinates));
                // The third point turns the stripes: the way across them is square to the line towards it.
                let (side_x, side_y) = (line.x2 - line.x0, line.y2 - line.y0);
                let (way_x, way_y) = (line.x1 - line.x0, line.y1 - line.y0);
                let (square_x, square_y) = (side_y, -side_x);
                let length = way_x * square_x + way_y * square_y;
                self.fill(|x, y| {
                    let along = (x - line.x0) * square_x + (y - line.y0) * square_y;
                    let place = if length == 0.0 { 1.0 } else { along / length };
                    color_at(&stops, place, line.extend)
                });
            }
            Paint::RadialGradient(circles) => {
                let stops = sorted(&mut circles.stops(0, coordinates));
                let from = (circles.x0, circles.y0, circles.r0);
                let to = (circles.x1, circles.y1, circles.r1);
                self.fill(|x, y| {
                    let place = between_circles(from, to, (x, y));
                    place.map_or([0.0; 4], |place| color_at(&stops, place, circles.extend))
                });
            }
            Paint::SweepGradient(sweep) => {
                let stops = sorted(&mut sweep.stops(0, coordinates));
                // Angles are told in half turns.
                let (start, end) = (sweep.start_angle * 180.0, sweep.end_angle * 180.0);
                self.fill(|x, y| {
                    let angle = (y - sweep.center_y)
                        .atan2(x - sweep.center_x)
                        .to_degrees()
                        .rem_euclid(360.0);
                    let place = if end == start {
                        0.0
                    } else {
                        (angle - start) / (end - start)
                    };
                    color_at(&stops, place, sweep.extend)
                });
            }
        }
    }

    fn push_clip(&mut self) {
        self.clip(self.cover());
    }

    fn push_clip_box(&mut self, clipbox: ClipBox) {
        self.outline = Outline::default();
        let transform = self.transform();
        let mut into = Moved(&mut self.outline, transform, (0.0, 0.0));
        into.move_to(clipbox.x_min, clipbox.y_min);
        into.line_to(clipbox.x_max, clipbox.y_min);
        into.line_to(clipbox.x_max, clipbox.y_max);
        into.line_to(clipbox.x_min, clipbox.y_max);
        into.close();
        self.clip(self.cover());
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        self.surfaces.push((vec![[0.0; 4]; self.width * self.height], mode));
    }

    fn pop_layer(&mut self) {
        let Some((top, mode)) = self.surfaces.pop() else { return };
        if mode == CompositeMode::Destination {
            return;
        }
        if let Some((under, _)) = self.surfaces.last_mut() {
            for (under, top) in under.iter_mut().zip(top) {
                *under = composite(blend_mode(mode), top, *under);
            }
        }
    }

    fn push_transform(&mut self, transform: Transform) {
        let outer = self.transforms.last().copied().unwrap_or_default();
        self.transforms.push(Transform::combine(outer, transform));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }
}

/// `CGBlendMode`'s number for a way of putting layers together.
fn blend_mode(mode: CompositeMode) -> i32 {
    match mode {
        CompositeMode::SourceOver | CompositeMode::Destination => 0,
        CompositeMode::Multiply => 1,
        CompositeMode::Screen => 2,
        CompositeMode::Overlay => 3,
        CompositeMode::Darken => 4,
        CompositeMode::Lighten => 5,
        CompositeMode::ColorDodge => 6,
        CompositeMode::ColorBurn => 7,
        CompositeMode::SoftLight => 8,
        CompositeMode::HardLight => 9,
        CompositeMode::Difference => 10,
        CompositeMode::Exclusion => 11,
        CompositeMode::Hue => 12,
        CompositeMode::Saturation => 13,
        CompositeMode::Color => 14,
        CompositeMode::Luminosity => 15,
        CompositeMode::Clear => 16,
        CompositeMode::Source => 17,
        CompositeMode::SourceIn => 18,
        CompositeMode::SourceOut => 19,
        CompositeMode::SourceAtop => 20,
        CompositeMode::DestinationOver => 21,
        CompositeMode::DestinationIn => 22,
        CompositeMode::DestinationOut => 23,
        CompositeMode::DestinationAtop => 24,
        CompositeMode::Xor => 25,
        CompositeMode::Plus => 27,
    }
}
