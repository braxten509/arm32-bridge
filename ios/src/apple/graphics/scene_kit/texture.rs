//! Texture snapshots for the software rasterizer: straight RGBA pixels and bilinear sampling.
//!
//! Used by `super::material` to resolve image contents and by `super::shading` to colour
//! pixels. Keeps each picture's converted pixels for as long as the picture itself lives.
//!
//! Uses `super::math` and `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: wrap-mode constants and pixel cache, `SampledTexture`,
//! `straight_pixels`, and UV wrapping.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use super::light_space::is_linear;
use super::math::{matrix4_transform_point, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY};
use crate::apple::graphics::core_image::to_linear;
use crate::apple::graphics::drawing::Bitmap;

/// `SCNWrapModeClamp`.
pub const WRAP_CLAMP: isize = 1;
/// `SCNWrapModeRepeat`.
pub const WRAP_REPEAT: isize = 2;
/// `SCNWrapModeMirror`.
pub const WRAP_MIRROR: isize = 4;
/// `SCNWrapModeClampToBorder`: nothing beyond the edge, which is black where nothing shows through.
pub const WRAP_BORDER: isize = 3;

/// Converted pixels by the address of the picture they came from, while that picture lives.
type PixelCache = HashMap<usize, (Weak<Bitmap>, Arc<Vec<u8>>)>;

static STRAIGHT_PIXELS: Mutex<Option<PixelCache>> = Mutex::new(None);

/// Decoded straight-RGBA texture snapshot used by the software 3D rasterizer.
#[derive(Clone)]
pub struct SampledTexture {
    pub width: usize,
    pub height: usize,
    pub bitmap: Arc<Bitmap>,
    /// The bitmap's straight pixels, once the processor has needed them.
    pub(super) straight: OnceLock<Arc<Vec<u8>>>,
    pub wrap_horizontal: isize,
    pub wrap_vertical: isize,
    pub transform: ScnMatrix4,
    /// Whether colors flow into each other between pixels.
    pub smooth: bool,
    /// Whether smaller copies are used from afar.
    pub shrinks: bool,
    /// Whether it lies as the mesh's second set of spots says.
    pub on_second: bool,
    /// Whether its colors are turned into light when they are read.
    pub in_light: bool,
}

/// Whether something shows through a picture, by its address, while that picture lives.
type SeenThrough = HashMap<usize, (Weak<Bitmap>, bool)>;

static SEEN_THROUGH: Mutex<Option<SeenThrough>> = Mutex::new(None);

impl SampledTexture {
    /// Whether any part of the picture lets something behind it show through.
    pub fn shows_through(&self) -> bool {
        const OPAQUE: u8 = u8::MAX;
        let mut known = SEEN_THROUGH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let known = known.get_or_insert_with(HashMap::new);
        let address = Arc::as_ptr(&self.bitmap) as usize;
        if let Some((_, answer)) = known.get(&address).filter(|(bitmap, _)| bitmap.strong_count() > 0) {
            return *answer;
        }
        known.retain(|_, (bitmap, _)| bitmap.strong_count() > 0);
        let pixels = self.bitmap.straight_rgba().unwrap_or_default();
        let answer = pixels.chunks_exact(4).any(|pixel| pixel[3] != OPAQUE);
        known.insert(address, (Arc::downgrade(&self.bitmap), answer));
        answer
    }

    /// A picture as it is, held at its edges.
    pub fn new(bitmap: Arc<Bitmap>) -> Self {
        Self {
            width: bitmap.width,
            height: bitmap.height,
            bitmap,
            straight: OnceLock::new(),
            wrap_horizontal: WRAP_CLAMP,
            wrap_vertical: WRAP_CLAMP,
            transform: MATRIX4_IDENTITY,
            smooth: true,
            shrinks: false,
            on_second: false,
            in_light: false,
        }
    }

    /// A picture whose colors the scene reckons with.
    pub(super) fn of_colors(bitmap: Arc<Bitmap>) -> Self {
        Self {
            in_light: is_linear(),
            ..Self::new(bitmap)
        }
    }

    /// The one of a corner's two spots that counts for this picture.
    pub(super) fn spot_in(&self, [across, down, second_across, second_down]: [f32; 4]) -> [f32; 2] {
        if self.on_second {
            [second_across, second_down]
        } else {
            [across, down]
        }
    }

    /// Samples the texture where a corner's spots of both sets say.
    pub(super) fn sample_on(&self, spots: [f32; 4]) -> [f32; 4] {
        let [across, down] = self.spot_in(spots);
        self.sample(across, down)
    }

    /// Samples the texture at UV `(horizontal, vertical)` with bilinear interpolation.
    pub fn sample(&self, horizontal: f32, vertical: f32) -> [f32; 4] {
        let rgba = self
            .straight
            .get_or_init(|| straight_pixels(&self.bitmap).unwrap_or_default());
        if self.width == 0 || self.height == 0 || rgba.len() < self.width * self.height * 4 {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let transformed = matrix4_transform_point(
            self.transform,
            ScnVector3 {
                x: horizontal,
                y: vertical,
                z: 0.0,
            },
        );
        let is_beyond = |place: f32, mode: isize| mode == WRAP_BORDER && !(0.0..=1.0).contains(&place);
        if is_beyond(transformed.x, self.wrap_horizontal) || is_beyond(transformed.y, self.wrap_vertical) {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let mapped_x = wrap_coordinate(transformed.x, self.wrap_horizontal);
        let mapped_y = wrap_coordinate(transformed.y, self.wrap_vertical);
        let mut pixel_x = (mapped_x * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let mut pixel_y = (mapped_y * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        if !self.smooth {
            (pixel_x, pixel_y) = (pixel_x.round(), pixel_y.round());
        }
        let x0 = pixel_x.floor() as usize;
        let y0 = pixel_y.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let frac_x = pixel_x - x0 as f32;
        let frac_y = pixel_y - y0 as f32;
        let fetch = |col: usize, row: usize| -> [f32; 4] {
            let offset = (row * self.width + col) * 4;
            let part = |channel: usize| match channel {
                0..3 if self.in_light => light_of_byte(rgba[offset + channel]),
                _ => rgba[offset + channel] as f32 / 255.0,
            };
            [0, 1, 2, 3].map(part)
        };
        let top_left = fetch(x0, y0);
        let top_right = fetch(x1, y0);
        let bottom_left = fetch(x0, y1);
        let bottom_right = fetch(x1, y1);
        let mut color = [0.0f32; 4];
        for channel in 0..4 {
            let top = top_left[channel] + (top_right[channel] - top_left[channel]) * frac_x;
            let bottom = bottom_left[channel] + (bottom_right[channel] - bottom_left[channel]) * frac_x;
            color[channel] = top + (bottom - top) * frac_y;
        }
        color
    }
}

pub(super) fn light_of_byte(value: u8) -> f32 {
    static ALL: OnceLock<[f32; 256]> = OnceLock::new();
    let all = ALL.get_or_init(|| std::array::from_fn(|value| to_linear(value as f32 / 255.0)));
    all[value as usize]
}

/// Gives `bitmap`'s straight RGBA pixels, converting them only the first time.
fn straight_pixels(bitmap: &Arc<Bitmap>) -> Option<Arc<Vec<u8>>> {
    let address = Arc::as_ptr(bitmap) as usize;
    let mut guard = STRAIGHT_PIXELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some((source, pixels)) = cache.get(&address) {
        if source.upgrade().is_some() {
            return Some(pixels.clone());
        }
    }
    let pixels = Arc::new(bitmap.straight_rgba()?);
    cache.retain(|_, (source, _)| source.strong_count() > 0);
    cache.insert(address, (Arc::downgrade(bitmap), pixels.clone()));
    Some(pixels)
}

fn wrap_coordinate(value: f32, mode: isize) -> f32 {
    match mode {
        WRAP_REPEAT => value.rem_euclid(1.0),
        WRAP_MIRROR => {
            let period = value.rem_euclid(2.0);
            if period > 1.0 {
                2.0 - period
            } else {
                period
            }
        }
        _ => value.clamp(0.0, 1.0),
    }
}
