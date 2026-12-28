//! Additional Core Image generators and halftone screen filters.
//!
//! Used by `super::filter_list::build`. Uses `super::{color, effect, filter_list, raster,
//! recipe}`, `core_data::{collections, string}`, `graphics::{drawing, geometry}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `build_generator_or_halftone`, blurred/stroked rectangles, HSV wheel,
//! lenticular halo, mesh capsules, text generators, and CMYK/hatched halftone screens.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use super::color::values_of;
use super::effect::{luma_of, painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{centre, grown, is_empty, premultiplied_color, Recipe};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{look_bitmap, rich_box, text_box, Rich, Style, TextLook};
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime;

const MAX_GENERATOR_SIDE: f64 = 16_384.0;
const MAX_BLUR_SIGMA: f64 = 500.0;
const MAX_TEXT_SCALE: f64 = 8.0;
const MAX_TEXT_FONT_SIZE: f64 = 512.0;

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

fn clamped(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

fn rect_of(inputs: &dyn Inputs, key: &'static str) -> Rect {
    let values = inputs.vector(key);
    let read = |index: usize| values.get(index).copied().unwrap_or(0.0);
    Rect::new(
        clamped(read(0), -1.0e6, 1.0e6, 0.0),
        clamped(read(1), -1.0e6, 1.0e6, 0.0),
        clamped(read(2), 0.0, MAX_GENERATOR_SIDE, 0.0),
        clamped(read(3), 0.0, MAX_GENERATOR_SIDE, 0.0),
    )
}

fn point_of(inputs: &dyn Inputs, key: &'static str) -> (f64, f64) {
    let values = inputs.vector(key);
    (
        clamped(values.first().copied().unwrap_or(0.0), -1.0e6, 1.0e6, 0.0),
        clamped(values.get(1).copied().unwrap_or(0.0), -1.0e6, 1.0e6, 0.0),
    )
}

fn null_rect() -> Rect {
    Rect::new(f64::INFINITY, f64::INFINITY, 0.0, 0.0)
}

/// Builds blurred/stroked rectangle, HSV wheel, lenticular halo, mesh, text, and halftone filters.
pub(super) fn build_generator_or_halftone(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    match name {
        "CIBlurredRectangleGenerator" => made(BlurredRectangle {
            around: rect_of(inputs, "inputExtent"),
            sigma: clamped(inputs.number("inputSigma"), 0.0, MAX_BLUR_SIGMA, 10.0),
            color: inputs.color("inputColor"),
        }),
        "CIRoundedRectangleStrokeGenerator" => made(RoundedRectangleStroke {
            around: rect_of(inputs, "inputExtent"),
            radius: clamped(inputs.number("inputRadius"), 0.0, MAX_GENERATOR_SIDE, 10.0),
            width: clamped(inputs.number("inputWidth"), 0.0, MAX_GENERATOR_SIDE, 10.0),
            color: inputs.color("inputColor"),
        }),
        "CIHueSaturationValueGradient" => made(HueSaturationValueWheel {
            radius: clamped(inputs.number("inputRadius"), 0.0, MAX_GENERATOR_SIDE * 0.5, 300.0),
            softness: clamped(inputs.number("inputSoftness"), 0.0, 1.0, 1.0),
            value: clamped(inputs.number("inputValue"), 0.0, 1.0, 1.0),
        }),
        "CILenticularHaloGenerator" => made(LenticularHalo {
            center: point_of(inputs, "inputCenter"),
            color: inputs.color("inputColor"),
            halo_radius: clamped(inputs.number("inputHaloRadius"), 0.0, MAX_GENERATOR_SIDE, 70.0),
            halo_width: clamped(inputs.number("inputHaloWidth"), 0.0, MAX_GENERATOR_SIDE, 87.0),
            halo_overlap: clamped(inputs.number("inputHaloOverlap"), 0.0, 1.0, 0.77),
            striation_strength: clamped(inputs.number("inputStriationStrength"), 0.0, 3.0, 0.5),
            striation_contrast: clamped(inputs.number("inputStriationContrast"), 0.0, 5.0, 1.0),
            time: clamped(inputs.number("inputTime"), -1.0e6, 1.0e6, 0.0),
        }),
        "CIMeshGenerator" => {
            let list = inputs.object("inputMesh");
            let mut segments = Vec::new();
            if list != 0 {
                for item in collections::array_items(list) {
                    if let Some(values) = values_of(item) {
                        if values.len() >= 4 && values[..4].iter().all(|number| number.is_finite()) {
                            segments.push([values[0], values[1], values[2], values[3]]);
                        }
                    }
                }
            }
            made(MeshSegments {
                segments,
                width: clamped(inputs.number("inputWidth"), 0.5, 1000.0, 1.5),
                color: inputs.color("inputColor"),
            })
        }
        "CITextImageGenerator" => {
            let text = inputs.text("inputText")?;
            if text.is_empty() {
                return Some(Arc::new(Recipe::Empty));
            }
            let font_name = inputs
                .text("inputFontName")
                .filter(|font| !font.is_empty())
                .unwrap_or_else(|| "HelveticaNeue".to_string());
            let font_size = clamped(inputs.number("inputFontSize"), 1.0, MAX_TEXT_FONT_SIZE, 12.0);
            let scale = clamped(inputs.number("inputScaleFactor"), 0.25, MAX_TEXT_SCALE, 1.0);
            let padding = clamped(inputs.number("inputPadding"), 0.0, 200.0, 0.0);
            render_text_recipe(&text, &font_name, font_size, scale, padding)
        }
        "CIAttributedTextImageGenerator" => {
            let attributed = inputs.object("inputText");
            if attributed == 0 || !runtime::is_kind_of(attributed, runtime::class_named("NSAttributedString")) {
                return None;
            }
            let usual = Style {
                color: Some([0.0, 0.0, 0.0, 1.0]),
                ..Style::default()
            };
            let rich = Rich::of_attributed(attributed, usual);
            if rich.units.is_empty() {
                return Some(Arc::new(Recipe::Empty));
            }
            let scale = clamped(inputs.number("inputScaleFactor"), 0.25, MAX_TEXT_SCALE, 1.0);
            let padding = clamped(inputs.number("inputPadding"), 0.0, 200.0, 0.0);
            render_rich_recipe(rich, scale, padding)
        }
        "CICMYKHalftone" => made(CmykHalftone {
            input: inputs.image("inputImage")?,
            center: point_of(inputs, "inputCenter"),
            width: clamped(inputs.number("inputWidth"), 1.0, 1000.0, 6.0),
            angle: clamped(inputs.number("inputAngle"), -1.0e6, 1.0e6, 0.0),
            sharpness: clamped(inputs.number("inputSharpness"), 0.0, 0.999, 0.7),
            gray_replace: clamped(inputs.number("inputGCR"), 0.0, 1.0, 1.0) as f32,
            under_remove: clamped(inputs.number("inputUCR"), 0.0, 1.0, 0.5) as f32,
        }),
        "CIHatchedScreen" => made(HatchedScreen {
            input: inputs.image("inputImage")?,
            center: point_of(inputs, "inputCenter"),
            angle: clamped(inputs.number("inputAngle"), -1.0e6, 1.0e6, 0.0),
            width: clamped(inputs.number("inputWidth"), 1.0, 1000.0, 6.0),
            sharpness: clamped(inputs.number("inputSharpness"), 0.0, 0.999, 0.7),
        }),
        _ => None,
    }
}

fn render_rich_recipe(rich: Rich, scale: f64, padding: f64) -> Option<Arc<Recipe>> {
    let (measured_width, measured_height) = rich_box(&rich, f64::INFINITY, 0, 0);
    let width = (measured_width.ceil() + padding * 2.0).max(1.0);
    let height = (measured_height.ceil() + padding * 2.0).max(1.0);
    let sized = TextLook {
        text: String::new(),
        font: rich.usual.font.clone(),
        color: [0.0, 0.0, 0.0, 1.0],
        shadow: None,
        alignment: 0,
        line_break: 0,
        lines: 0,
        size: (width, height),
        minimum_font_size: None,
        rich: Some(Arc::new(rich)),
    };
    let bitmap = look_bitmap(&sized, scale)?;
    Some(Arc::new(Recipe::Bitmap(Arc::new(bitmap))))
}

fn render_text_recipe(text: &str, font_name: &str, font_size: f64, scale: f64, padding: f64) -> Option<Arc<Recipe>> {
    let font = (font_name.to_string(), font_size);
    let (measured_width, measured_height) = text_box(text, &font, f64::INFINITY, 0, 0);
    let width = (measured_width.ceil() + padding * 2.0).max(1.0);
    let height = (measured_height.ceil() + padding * 2.0).max(1.0);
    let sized = TextLook {
        text: text.to_string(),
        font,
        color: [0.0, 0.0, 0.0, 1.0],
        shadow: None,
        alignment: 0,
        line_break: 0,
        lines: 0,
        size: (width, height),
        minimum_font_size: None,
        rich: None,
    };
    let bitmap = look_bitmap(&sized, scale)?;
    Some(Arc::new(Recipe::Bitmap(Arc::new(bitmap))))
}

/// Abramowitz & Stegun 7.1.26 approximation to the error function `erf(x)`.
fn error_function(value: f64) -> f64 {
    let sign = if value < 0.0 { -1.0 } else { 1.0 };
    let abs = value.abs();
    let step = 1.0 / (1.0 + 0.327_591_1 * abs);
    let poly = ((((1.061_405_429 * step - 1.453_152_027) * step + 1.421_413_741) * step - 0.284_496_736) * step
        + 0.254_829_592)
        * step;
    sign * (1.0 - poly * (-abs * abs).exp())
}

struct BlurredRectangle {
    around: Rect,
    sigma: f64,
    color: [f64; 4],
}

impl Effect for BlurredRectangle {
    fn extent(&self) -> Rect {
        if is_empty(self.around) {
            return Rect::default();
        }
        grown(self.around, (self.sigma * 3.0).ceil())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let mut out = Raster::new(area)?;
        if is_empty(extent) {
            return Some(out);
        }
        let tint = premultiplied_color(self.color, linear);
        let (x0, y0) = (self.around.origin.x, self.around.origin.y);
        let (x1, y1) = (x0 + self.around.size.width, y0 + self.around.size.height);
        let inv_scale = if self.sigma > 1.0e-6 {
            1.0 / (self.sigma * std::f64::consts::SQRT_2)
        } else {
            0.0
        };
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (px, py) = centre(area, index);
            let cover = if inv_scale == 0.0 {
                if px >= x0 && px <= x1 && py >= y0 && py <= y1 {
                    1.0
                } else {
                    0.0
                }
            } else {
                let wx = 0.5 * (error_function((x1 - px) * inv_scale) - error_function((x0 - px) * inv_scale));
                let wy = 0.5 * (error_function((y1 - py) * inv_scale) - error_function((y0 - py) * inv_scale));
                (wx * wy).clamp(0.0, 1.0)
            } as f32;
            *pixel = tint.map(|channel| channel * cover);
        }
        Some(out)
    }
}

struct RoundedRectangleStroke {
    around: Rect,
    radius: f64,
    width: f64,
    color: [f64; 4],
}

impl Effect for RoundedRectangleStroke {
    fn extent(&self) -> Rect {
        self.around
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        if is_empty(self.around) || self.width <= 0.0 {
            return Some(out);
        }
        let tint = premultiplied_color(self.color, linear);
        let half_width = self.around.size.width * 0.5;
        let half_height = self.around.size.height * 0.5;
        let radius = self.radius.clamp(0.0, half_width.min(half_height));
        let center_x = self.around.origin.x + half_width;
        let center_y = self.around.origin.y + half_height;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (px, py) = centre(area, index);
            let dx = (px - center_x).abs() - (half_width - radius);
            let dy = (py - center_y).abs() - (half_height - radius);
            let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            let outer = (0.5 - distance).clamp(0.0, 1.0);
            let inner = (0.5 - (-distance - self.width)).clamp(0.0, 1.0);
            let cover = (outer * inner) as f32;
            *pixel = tint.map(|channel| channel * cover);
        }
        Some(out)
    }
}

struct HueSaturationValueWheel {
    radius: f64,
    softness: f64,
    value: f64,
}

fn hsv_to_rgb(hue: f64, saturation: f64, value: f64) -> [f64; 3] {
    let sector = (hue.rem_euclid(1.0) * 6.0).floor();
    let fraction = hue.rem_euclid(1.0) * 6.0 - sector;
    let low = value * (1.0 - saturation);
    let fall = value * (1.0 - fraction * saturation);
    let rise = value * (1.0 - (1.0 - fraction) * saturation);
    match (sector as i32).rem_euclid(6) {
        0 => [value, rise, low],
        1 => [fall, value, low],
        2 => [low, value, rise],
        3 => [low, fall, value],
        4 => [rise, low, value],
        _ => [value, low, fall],
    }
}

impl Effect for HueSaturationValueWheel {
    fn extent(&self) -> Rect {
        if self.radius <= 0.0 {
            return Rect::default();
        }
        let side = (self.radius * 2.0).ceil();
        Rect::new(0.0, 0.0, side, side)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let mut out = Raster::new(area)?;
        if is_empty(extent) {
            return Some(out);
        }
        let radius = self.radius.max(1.0e-6);
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (px, py) = centre(area, index);
            let dx = px - radius;
            let dy = py - radius;
            let dist = dx.hypot(dy);
            if dist > radius + 1.0 {
                continue;
            }
            let alpha = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let hue = dy.atan2(dx).rem_euclid(TAU) / TAU;
            let saturation = (dist / radius).clamp(0.0, 1.0);
            let smooth = saturation.powf(self.softness.max(0.05));
            let [red, green, blue] = hsv_to_rgb(hue, smooth, self.value);
            *pixel = premultiplied_color([red, green, blue, alpha], linear);
        }
        Some(out)
    }
}

struct LenticularHalo {
    center: (f64, f64),
    color: [f64; 4],
    halo_radius: f64,
    halo_width: f64,
    halo_overlap: f64,
    striation_strength: f64,
    striation_contrast: f64,
    time: f64,
}

impl Effect for LenticularHalo {
    fn extent(&self) -> Rect {
        let span = (self.halo_radius + self.halo_width * (1.0 + self.halo_overlap * 0.61)).ceil();
        if span <= 0.0 {
            return Rect::default();
        }
        Rect::new(self.center.0 - span, self.center.1 - span, span * 2.0, span * 2.0)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let tint = premultiplied_color(self.color, linear);
        let half_width = (self.halo_width * 0.5).max(1.0);
        let spread = half_width * (1.0 - self.halo_overlap).clamp(0.05, 1.0);
        painted(area, extent, |x, y| {
            let dx = x as f64 + 0.5 - self.center.0;
            let dy = y as f64 + 0.5 - self.center.1;
            let dist = dx.hypot(dy);
            let angle = dy.atan2(dx);
            let ray = ((angle * 17.0 + self.time * TAU).sin() * 0.5 + 0.5).powf(self.striation_contrast.max(0.1));
            let boost = 1.0 + self.striation_strength * (ray - 0.5);
            let band = |offset: f64| -> f32 {
                let delta = (dist - (self.halo_radius + offset)) / half_width;
                ((-delta * delta * 4.0).exp() * boost).clamp(0.0, 1.0) as f32
            };
            let red = band(spread) * tint[0];
            let green = band(0.0) * tint[1];
            let blue = band(-spread) * tint[2];
            let alpha = red.max(green).max(blue).min(1.0);
            [red, green, blue, alpha]
        })
    }
}

struct MeshSegments {
    segments: Vec<[f64; 4]>,
    width: f64,
    color: [f64; 4],
}

impl Effect for MeshSegments {
    fn extent(&self) -> Rect {
        if self.segments.is_empty() {
            return null_rect();
        }
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &[x0, y0, x1, y1] in &self.segments {
            min_x = min_x.min(x0).min(x1);
            min_y = min_y.min(y0).min(y1);
            max_x = max_x.max(x0).max(x1);
            max_y = max_y.max(y0).max(y1);
        }
        let pad = self.width.ceil();
        Rect::new(
            min_x - pad,
            min_y - pad,
            max_x - min_x + pad * 2.0,
            max_y - min_y + pad * 2.0,
        )
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        if self.segments.is_empty() {
            return Some(out);
        }
        let tint = premultiplied_color(self.color, linear);
        let half = self.width * 0.5;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (px, py) = centre(area, index);
            let mut best = f64::INFINITY;
            for &[x0, y0, x1, y1] in &self.segments {
                let (vx, vy) = (x1 - x0, y1 - y0);
                let len_sq = vx * vx + vy * vy;
                let proj = if len_sq > 1.0e-12 {
                    (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dist = (px - (x0 + vx * proj)).hypot(py - (y0 + vy * proj));
                best = best.min(dist);
            }
            let cover = (half + 0.5 - best).clamp(0.0, 1.0) as f32;
            *pixel = tint.map(|channel| channel * cover);
        }
        Some(out)
    }
}

struct CmykHalftone {
    input: Arc<Recipe>,
    center: (f64, f64),
    width: f64,
    angle: f64,
    sharpness: f64,
    gray_replace: f32,
    under_remove: f32,
}

fn screen_dot(dx: f64, dy: f64, angle: f64, width: f64, ink: f32, sharpness: f64) -> f32 {
    let (sine, cosine) = angle.sin_cos();
    let rx = dx * cosine + dy * sine;
    let ry = -dx * sine + dy * cosine;
    let freq = TAU / width;
    let pattern = (-0.5 * ((rx * freq).sin() + (ry * freq).sin())) as f32;
    let light = 1.0 - ink;
    let sharp = sharpness as f32;
    let shade = ((light - 0.5 + pattern * 0.5 * sharp) / (1.0 - sharp).max(1.0e-4) + 0.5).clamp(0.0, 1.0);
    1.0 - shade
}

impl Effect for CmykHalftone {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let angles = [
            self.angle + 15.0 * PI / 180.0,
            self.angle + 75.0 * PI / 180.0,
            self.angle,
            self.angle + 45.0 * PI / 180.0,
        ];
        painted(area, self.extent(), |x, y| {
            let pixel = source.get(x, y);
            let alpha = pixel[3];
            if alpha <= 0.0 {
                return [0.0; 4];
            }
            let red = (pixel[0] / alpha).clamp(0.0, 1.0);
            let green = (pixel[1] / alpha).clamp(0.0, 1.0);
            let blue = (pixel[2] / alpha).clamp(0.0, 1.0);
            let mut cyan = 1.0 - red;
            let mut magenta = 1.0 - green;
            let mut yellow = 1.0 - blue;
            let min_cmy = cyan.min(magenta).min(yellow);
            let black = min_cmy * self.gray_replace;
            let remove = min_cmy * self.under_remove;
            cyan = (cyan - remove).clamp(0.0, 1.0);
            magenta = (magenta - remove).clamp(0.0, 1.0);
            yellow = (yellow - remove).clamp(0.0, 1.0);
            let dx = x as f64 + 0.5 - self.center.0;
            let dy = y as f64 + 0.5 - self.center.1;
            let dot_cyan = screen_dot(dx, dy, angles[0], self.width, cyan, self.sharpness);
            let dot_magenta = screen_dot(dx, dy, angles[1], self.width, magenta, self.sharpness);
            let dot_yellow = screen_dot(dx, dy, angles[2], self.width, yellow, self.sharpness);
            let dot_black = screen_dot(dx, dy, angles[3], self.width, black, self.sharpness);
            let out_red = (1.0 - dot_cyan) * (1.0 - dot_black);
            let out_green = (1.0 - dot_magenta) * (1.0 - dot_black);
            let out_blue = (1.0 - dot_yellow) * (1.0 - dot_black);
            [out_red * alpha, out_green * alpha, out_blue * alpha, alpha]
        })
    }
}

struct HatchedScreen {
    input: Arc<Recipe>,
    center: (f64, f64),
    angle: f64,
    width: f64,
    sharpness: f64,
}

fn triangle_wave(phase: f64) -> f64 {
    1.0 - 4.0 * ((phase + 0.5).rem_euclid(1.0) - 0.5).abs()
}

impl Effect for HatchedScreen {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let sharp = self.sharpness as f32;
        let denom = (1.0 - sharp).max(1.0e-4);
        let (sine, cosine) = self.angle.sin_cos();
        painted(area, self.extent(), |x, y| {
            let pixel = source.get(x, y);
            let alpha = pixel[3];
            if alpha <= 0.0 {
                return [0.0; 4];
            }
            let dx = x as f64 + 0.5 - self.center.0;
            let dy = y as f64 + 0.5 - self.center.1;
            let rx = dx * cosine + dy * sine;
            let ry = -dx * sine + dy * cosine;
            let pattern = triangle_wave(rx / self.width).max(triangle_wave(ry / self.width)) as f32;
            let shade = ((luma_of(pixel) - 0.5 + pattern * 0.5) / denom + 0.5).clamp(0.0, 1.0);
            [shade * alpha, shade * alpha, shade * alpha, alpha]
        })
    }
}
