//! Specialty wrap, Droste, glass, and torus lens distortions for Core Image.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`
//! and `graphics::geometry`.
//!
//! Main parts, in order: `build_lens_distortion`, needed-region rendering helper,
//! `CircularWrap`, `Droste`, `GlassDistortion`, `GlassLozenge`, and `TorusLens`.

use std::f64::consts::TAU;
use std::sync::Arc;

use super::effect::{painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, endless, grown, is_empty, is_endless, union, Recipe};
use crate::apple::graphics::geometry::Rect;

const MAX_SPAN: f64 = 16_384.0;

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

fn point_of(inputs: &dyn Inputs, key: &'static str) -> (f64, f64) {
    let values = inputs.vector(key);
    (
        clamped(values.first().copied().unwrap_or(0.0), -1.0e6, 1.0e6, 0.0),
        clamped(values.get(1).copied().unwrap_or(0.0), -1.0e6, 1.0e6, 0.0),
    )
}

/// Renders only the source region required by `map(x, y)` over `inside`, supporting endless inputs.
fn render_mapped(
    input: &Recipe,
    area: Area,
    extent: Rect,
    linear: bool,
    map: impl Fn(f64, f64) -> Option<(f64, f64)> + Sync,
) -> Option<Raster> {
    let whole = input.extent();
    let inside = area_within(area, extent);
    if is_empty(whole) || inside.width == 0 || inside.height == 0 {
        return Raster::new(area);
    }
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for y in inside.y..inside.top() {
        for x in inside.x..inside.right() {
            if let Some((sample_x, sample_y)) = map(x as f64 + 0.5, y as f64 + 0.5) {
                if sample_x.is_finite() && sample_y.is_finite() {
                    min_x = min_x.min(sample_x);
                    min_y = min_y.min(sample_y);
                    max_x = max_x.max(sample_x);
                    max_y = max_y.max(sample_y);
                }
            }
        }
    }
    if min_x > max_x {
        return Raster::new(area);
    }
    let seen = Rect::new(min_x - 1.0, min_y - 1.0, max_x - min_x + 2.0, max_y - min_y + 2.0);
    let needed = if is_endless(whole) {
        covering(seen)
    } else {
        area_within(covering(seen), grown(whole, 1.0))
    };
    if needed.width == 0 || needed.height == 0 {
        return Raster::new(area);
    }
    let source = input.render(needed, linear)?;
    painted(area, extent, |x, y| match map(x as f64 + 0.5, y as f64 + 0.5) {
        Some((sample_x, sample_y)) if sample_x.is_finite() && sample_y.is_finite() => source.sample(sample_x, sample_y),
        _ => [0.0; 4],
    })
}

/// Builds circular wrap, Droste, glass distortion, glass lozenge, and torus lens filters.
pub(super) fn build_lens_distortion(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    let center = point_of(inputs, "inputCenter");
    let angle = clamped(inputs.number("inputAngle"), -1.0e6, 1.0e6, 0.0);
    match name {
        "CICircularWrap" => made(CircularWrap {
            input,
            center,
            radius: clamped(inputs.number("inputRadius"), 1.0, MAX_SPAN, 150.0),
            angle,
        }),
        "CIDroste" => made(Droste {
            input,
            inset0: point_of(inputs, "inputInsetPoint0"),
            inset1: point_of(inputs, "inputInsetPoint1"),
            strands: clamped(inputs.number("inputStrands"), -10.0, 10.0, 1.0),
            periodicity: clamped(inputs.number("inputPeriodicity"), 0.1, 10.0, 1.0),
            rotation: clamped(inputs.number("inputRotation"), -1.0e6, 1.0e6, 0.0),
            zoom: clamped(inputs.number("inputZoom"), 0.01, 100.0, 1.0),
        }),
        "CIGlassDistortion" => made(GlassDistortion {
            input,
            texture: inputs.image("inputTexture")?,
            center,
            scale: clamped(inputs.number("inputScale"), 0.0, MAX_SPAN, 200.0),
        }),
        "CIGlassLozenge" => made(GlassLozenge {
            input,
            point0: point_of(inputs, "inputPoint0"),
            point1: point_of(inputs, "inputPoint1"),
            radius: clamped(inputs.number("inputRadius"), 1.0, MAX_SPAN, 100.0),
            refraction: clamped(inputs.number("inputRefraction"), 0.1, 10.0, 1.7),
        }),
        "CITorusLensDistortion" => made(TorusLens {
            input,
            center,
            radius: clamped(inputs.number("inputRadius"), 1.0, MAX_SPAN, 160.0),
            width: clamped(inputs.number("inputWidth"), 1.0, MAX_SPAN, 80.0),
            refraction: clamped(inputs.number("inputRefraction"), 0.1, 10.0, 1.7),
        }),
        _ => None,
    }
}

struct CircularWrap {
    input: Arc<Recipe>,
    center: (f64, f64),
    radius: f64,
    angle: f64,
}

impl Effect for CircularWrap {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return whole;
        }
        let outer = self.radius + whole.size.height;
        let arc_span = (whole.size.width / self.radius.max(1.0)).min(TAU);
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for step in 0..=16 {
            let theta = self.angle + arc_span * (step as f64 / 16.0);
            let (sine, cosine) = theta.sin_cos();
            for distance in [self.radius, outer] {
                let point_x = self.center.0 + distance * cosine;
                let point_y = self.center.1 + distance * sine;
                min_x = min_x.min(point_x);
                min_y = min_y.min(point_y);
                max_x = max_x.max(point_x);
                max_y = max_y.max(point_y);
            }
        }
        let x0 = min_x.floor();
        let y0 = min_y.floor();
        Rect::new(x0, y0, max_x.ceil() - x0, max_y.ceil() - y0)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        let infinite = is_endless(whole);
        let origin_x = if infinite { 0.0 } else { whole.origin.x };
        let origin_y = if infinite { 0.0 } else { whole.origin.y };
        let max_radial = if infinite { f64::INFINITY } else { whole.size.height };
        render_mapped(&self.input, area, self.extent(), linear, |pixel_x, pixel_y| {
            let offset_x = pixel_x - self.center.0;
            let offset_y = pixel_y - self.center.1;
            let radial = offset_x.hypot(offset_y) - self.radius;
            if radial < 0.0 || radial > max_radial {
                return None;
            }
            let theta = (offset_y.atan2(offset_x) - self.angle).rem_euclid(TAU);
            Some((origin_x + theta * self.radius, origin_y + radial))
        })
    }
}

struct Droste {
    input: Arc<Recipe>,
    inset0: (f64, f64),
    inset1: (f64, f64),
    strands: f64,
    periodicity: f64,
    rotation: f64,
    zoom: f64,
}

impl Effect for Droste {
    fn extent(&self) -> Rect {
        if is_empty(self.input.extent()) {
            Rect::default()
        } else {
            endless()
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        if is_empty(whole) {
            return Raster::new(area);
        }
        let infinite = is_endless(whole);
        let finite_bounds = if infinite {
            None
        } else {
            let covered = covering(whole);
            if covered.width == 0 || covered.height == 0 {
                return Raster::new(area);
            }
            Some((
                covered.x as f64 + 0.5,
                (covered.right() - 1) as f64 + 0.5,
                covered.y as f64 + 0.5,
                (covered.top() - 1) as f64 + 0.5,
            ))
        };
        let center_x = (self.inset0.0 + self.inset1.0) * 0.5;
        let center_y = (self.inset0.1 + self.inset1.1) * 0.5;
        let inner_radius = ((self.inset1.0 - self.inset0.0)
            .abs()
            .min((self.inset1.1 - self.inset0.1).abs())
            * 0.5)
            .max(1.0);
        let outer_radius = if infinite {
            (self.inset1.0 - self.inset0.0)
                .abs()
                .max((self.inset1.1 - self.inset0.1).abs())
                .max(inner_radius * 2.0)
        } else {
            (whole.size.width.max(whole.size.height) * 0.5).max(inner_radius * 1.5)
        };
        let log_ratio = (outer_radius / inner_radius).ln().max(0.1);
        let spiral_angle = (self.strands * log_ratio / (TAU * self.periodicity)).atan();
        let scale_factor = spiral_angle.cos();
        let (mid_x, mid_y) = if infinite {
            (center_x, center_y)
        } else {
            (
                whole.origin.x + whole.size.width * 0.5,
                whole.origin.y + whole.size.height * 0.5,
            )
        };
        render_mapped(&self.input, area, endless(), linear, |pixel_x, pixel_y| {
            let offset_x = (pixel_x - center_x) / self.zoom;
            let offset_y = (pixel_y - center_y) / self.zoom;
            let distance = offset_x.hypot(offset_y).max(1.0e-6);
            let theta = offset_y.atan2(offset_x) - self.rotation;
            let log_radius = (distance / inner_radius).ln();
            let (sine, cosine) = spiral_angle.sin_cos();
            let spiral_radius = ((log_radius * cosine + theta * sine) * scale_factor).rem_euclid(log_ratio);
            let spiral_theta = (-log_radius * sine + theta * cosine) * scale_factor;
            let mapped_radius = inner_radius * spiral_radius.exp();
            let (mapped_sine, mapped_cosine) = spiral_theta.sin_cos();
            let raw_x = mid_x + mapped_radius * mapped_cosine;
            let raw_y = mid_y + mapped_radius * mapped_sine;
            match finite_bounds {
                Some((min_x, max_x, min_y, max_y)) => Some((raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))),
                None => Some((raw_x, raw_y)),
            }
        })
    }
}

struct GlassDistortion {
    input: Arc<Recipe>,
    texture: Arc<Recipe>,
    center: (f64, f64),
    scale: f64,
}

impl Effect for GlassDistortion {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let texture_extent = self.texture.extent();
        if is_empty(texture_extent) || is_endless(texture_extent) {
            return self.input.render(area, linear);
        }
        let texture_area = covering(texture_extent);
        if texture_area.width == 0 || texture_area.height == 0 {
            return self.input.render(area, linear);
        }
        let texture = self.texture.render(texture_area, false)?;
        let reach = self.scale.ceil() as i64 + 2;
        let needed = if is_endless(extent) {
            inside.grown(reach)
        } else {
            area_within(inside.grown(reach), grown(extent, 1.0))
        };
        let source = self.input.render(needed, linear)?;
        let texture_width = texture_area.width as i64;
        let texture_height = texture_area.height as i64;
        painted(area, extent, |x, y| {
            let wrap_x = texture_area.x + (x - self.center.0 as i64).rem_euclid(texture_width);
            let wrap_y = texture_area.y + (y - self.center.1 as i64).rem_euclid(texture_height);
            let sample = texture.get(wrap_x, wrap_y);
            let sample_x = x as f64 + 0.5 + (f64::from(sample[0]) - 0.5) * self.scale;
            let sample_y = y as f64 + 0.5 + (f64::from(sample[1]) - 0.5) * self.scale;
            source.sample(sample_x, sample_y)
        })
    }
}

struct GlassLozenge {
    input: Arc<Recipe>,
    point0: (f64, f64),
    point1: (f64, f64),
    radius: f64,
    refraction: f64,
}

impl Effect for GlassLozenge {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return whole;
        }
        let min_x = self.point0.0.min(self.point1.0) - self.radius;
        let min_y = self.point0.1.min(self.point1.1) - self.radius;
        let max_x = self.point0.0.max(self.point1.0) + self.radius;
        let max_y = self.point0.1.max(self.point1.1) + self.radius;
        union(whole, Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let (segment_x, segment_y) = (self.point1.0 - self.point0.0, self.point1.1 - self.point0.1);
        let length_squared = segment_x * segment_x + segment_y * segment_y;
        let bend = 1.0 - 1.0 / self.refraction.max(0.1);
        render_mapped(&self.input, area, self.extent(), linear, |pixel_x, pixel_y| {
            let projection = if length_squared > 1.0e-12 {
                (((pixel_x - self.point0.0) * segment_x + (pixel_y - self.point0.1) * segment_y) / length_squared)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let closest_x = self.point0.0 + segment_x * projection;
            let closest_y = self.point0.1 + segment_y * projection;
            let (offset_x, offset_y) = (pixel_x - closest_x, pixel_y - closest_y);
            let distance = offset_x.hypot(offset_y);
            if distance >= self.radius {
                Some((pixel_x, pixel_y))
            } else {
                let ratio = distance / self.radius;
                let shift = bend * (1.0 - ratio * ratio).sqrt();
                Some((pixel_x - offset_x * shift, pixel_y - offset_y * shift))
            }
        })
    }
}

struct TorusLens {
    input: Arc<Recipe>,
    center: (f64, f64),
    radius: f64,
    width: f64,
    refraction: f64,
}

impl Effect for TorusLens {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return whole;
        }
        let box_rect = Rect::new(
            self.center.0 - self.radius,
            self.center.1 - self.radius,
            self.radius * 2.0,
            self.radius * 2.0,
        );
        union(whole, box_rect)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let inner = (self.radius - self.width).max(0.0);
        let middle = (self.radius + inner) * 0.5;
        let half = ((self.radius - inner) * 0.5).max(1.0);
        let bend = 1.0 - 1.0 / self.refraction.max(0.1);
        render_mapped(&self.input, area, self.extent(), linear, |pixel_x, pixel_y| {
            let (offset_x, offset_y) = (pixel_x - self.center.0, pixel_y - self.center.1);
            let distance = offset_x.hypot(offset_y);
            if distance <= inner || distance >= self.radius || distance < 1.0e-6 {
                Some((pixel_x, pixel_y))
            } else {
                let ring = (distance - middle) / half;
                let push = bend * half * ring * (1.0 - ring * ring).max(0.0).sqrt();
                Some((
                    pixel_x - offset_x / distance * push,
                    pixel_y - offset_y / distance * push,
                ))
            }
        })
    }
}
