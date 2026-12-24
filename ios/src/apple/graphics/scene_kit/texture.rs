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
use std::sync::{Arc, Mutex, Weak};

use super::math::{matrix4_transform_point, ScnMatrix4, ScnVector3};
use crate::apple::graphics::drawing::Bitmap;

/// `SCNWrapModeClamp`.
pub const WRAP_CLAMP: isize = 1;
/// `SCNWrapModeRepeat`.
pub const WRAP_REPEAT: isize = 2;
/// `SCNWrapModeMirror`.
pub const WRAP_MIRROR: isize = 4;

/// Converted pixels by the address of the picture they came from, while that picture lives.
type PixelCache = HashMap<usize, (Weak<Bitmap>, Arc<Vec<u8>>)>;

static STRAIGHT_PIXELS: Mutex<Option<PixelCache>> = Mutex::new(None);

/// Decoded straight-RGBA texture snapshot used by the software 3D rasterizer.
#[derive(Clone)]
pub struct SampledTexture {
    pub width: usize,
    pub height: usize,
    pub rgba: Arc<Vec<u8>>,
    pub wrap_horizontal: isize,
    pub wrap_vertical: isize,
    pub transform: ScnMatrix4,
}

impl SampledTexture {
    /// Samples the texture at UV `(horizontal, vertical)` with bilinear interpolation.
    pub fn sample(&self, horizontal: f32, vertical: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 || self.rgba.len() < self.width * self.height * 4 {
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
        let mapped_x = wrap_coordinate(transformed.x, self.wrap_horizontal);
        let mapped_y = wrap_coordinate(transformed.y, self.wrap_vertical);
        let pixel_x = (mapped_x * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let pixel_y = (mapped_y * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = pixel_x.floor() as usize;
        let y0 = pixel_y.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let frac_x = pixel_x - x0 as f32;
        let frac_y = pixel_y - y0 as f32;
        let fetch = |col: usize, row: usize| -> [f32; 4] {
            let offset = (row * self.width + col) * 4;
            [
                self.rgba[offset] as f32 / 255.0,
                self.rgba[offset + 1] as f32 / 255.0,
                self.rgba[offset + 2] as f32 / 255.0,
                self.rgba[offset + 3] as f32 / 255.0,
            ]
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

/// Gives `bitmap`'s straight RGBA pixels, converting them only the first time.
pub fn straight_pixels(bitmap: &Arc<Bitmap>) -> Option<Arc<Vec<u8>>> {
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
