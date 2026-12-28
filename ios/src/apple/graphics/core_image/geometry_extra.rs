//! Geometry, keystone, nine-part, stretch-crop, accordion, and shadowed page-curl filters.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe,
//! warps}` and `graphics::geometry`.
//!
//! Main parts, in order: `build_geometry_or_transition`, accordion fold and shadowed page curl,
//! keystone and perspective rotate/extent transforms, maximum scale, nine-part stretch/tile,
//! and stretch crop.

use std::sync::Arc;

use super::effect::{eased, mixed, painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, grown, is_empty, is_endless, union, Recipe};
use super::warps::{onto_corners, Resized, Warped};
use crate::apple::graphics::geometry::Rect;

const MAX_OUTPUT_SIDE: f64 = 16_384.0;
const LEAST_SCALE: f64 = 1.0e-3;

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

fn rect_of(inputs: &dyn Inputs, key: &'static str) -> Rect {
    let values = inputs.vector(key);
    let read = |index: usize| values.get(index).copied().unwrap_or(0.0);
    Rect::new(
        clamped(read(0), -1.0e6, 1.0e6, 0.0),
        clamped(read(1), -1.0e6, 1.0e6, 0.0),
        clamped(read(2), 0.0, MAX_OUTPUT_SIDE, 0.0),
        clamped(read(3), 0.0, MAX_OUTPUT_SIDE, 0.0),
    )
}

/// Builds keystone, perspective, nine-part, stretch-crop, accordion, and shadowed page-curl filters.
pub(super) fn build_geometry_or_transition(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    match name {
        "CIAccordionFoldTransition" => made(AccordionFold {
            from: input,
            to: inputs.image("inputTargetImage")?,
            bottom_height: clamped(inputs.number("inputBottomHeight"), 0.0, MAX_OUTPUT_SIDE, 0.0),
            folds: clamped(inputs.number("inputNumberOfFolds"), 1.0, 50.0, 3.0).round() as usize,
            shadow: clamped(inputs.number("inputFoldShadowAmount"), 0.0, 1.0, 0.1) as f32,
            time: clamped(inputs.number("inputTime"), 0.0, 1.0, 0.0),
        }),
        "CIPageCurlWithShadowTransition" => made(PageCurlWithShadow {
            from: input,
            to: inputs.image("inputTargetImage")?,
            backside: inputs.image("inputBacksideImage"),
            extent: rect_of(inputs, "inputExtent"),
            time: clamped(inputs.number("inputTime"), 0.0, 1.0, 0.0),
            angle: clamped(inputs.number("inputAngle"), -1.0e6, 1.0e6, 0.0),
            radius: clamped(inputs.number("inputRadius"), 1.0, MAX_OUTPUT_SIDE, 100.0),
            shadow_size: clamped(inputs.number("inputShadowSize"), 0.0, 1.0, 0.5),
            shadow_amount: clamped(inputs.number("inputShadowAmount"), 0.0, 1.0, 0.7) as f32,
        }),
        "CIKeystoneCorrectionCombined" | "CIKeystoneCorrectionHorizontal" | "CIKeystoneCorrectionVertical" => {
            let corners = [
                point_of(inputs, "inputTopLeft"),
                point_of(inputs, "inputTopRight"),
                point_of(inputs, "inputBottomRight"),
                point_of(inputs, "inputBottomLeft"),
            ];
            let all_zero = corners.iter().all(|&(x, y)| x == 0.0 && y == 0.0);
            if all_zero {
                return Some(input);
            }
            let top_width = (corners[1].0 - corners[0].0).hypot(corners[1].1 - corners[0].1);
            let bottom_width = (corners[2].0 - corners[3].0).hypot(corners[2].1 - corners[3].1);
            let left_height = (corners[0].0 - corners[3].0).hypot(corners[0].1 - corners[3].1);
            let right_height = (corners[1].0 - corners[2].0).hypot(corners[1].1 - corners[2].1);
            let width = clamped((top_width + bottom_width) * 0.5, 1.0, MAX_OUTPUT_SIDE, 1.0).round();
            let height = clamped((left_height + right_height) * 0.5, 1.0, MAX_OUTPUT_SIDE, 1.0).round();
            made(KeystoneRectify {
                input,
                corners,
                size: (width, height),
            })
        }
        "CIPerspectiveRotate" => {
            let pitch = clamped(inputs.number("inputPitch"), -1.4, 1.4, 0.0);
            let yaw = clamped(inputs.number("inputYaw"), -1.4, 1.4, 0.0);
            let roll = clamped(inputs.number("inputRoll"), -1.0e6, 1.0e6, 0.0);
            if pitch.abs() < 1.0e-7 && yaw.abs() < 1.0e-7 && roll.abs() < 1.0e-7 {
                return Some(input);
            }
            let focal = clamped(inputs.number("inputFocalLength"), 1.0, 1000.0, 28.0);
            made(PerspectiveRotate {
                input,
                focal,
                pitch,
                yaw,
                roll,
            })
        }
        "CIPerspectiveTransformWithExtent" => {
            let crop_rect = rect_of(inputs, "inputExtent");
            let corners = [
                point_of(inputs, "inputTopLeft"),
                point_of(inputs, "inputTopRight"),
                point_of(inputs, "inputBottomRight"),
                point_of(inputs, "inputBottomLeft"),
            ];
            let cropped = Arc::new(Recipe::Cropped(input, crop_rect));
            let warp = onto_corners(corners)?;
            made(Warped { input: cropped, warp })
        }
        "CIMaximumScaleTransform" => {
            let scale = clamped(inputs.number("inputScale"), 0.0, 100.0, 1.0);
            let aspect = clamped(inputs.number("inputAspectRatio"), 0.0, 100.0, 1.0);
            let pair = (scale * aspect, scale);
            if !(pair.0 >= LEAST_SCALE && pair.1 >= LEAST_SCALE) {
                return None;
            }
            if (pair.0 - 1.0).abs() < 1.0e-7 && (pair.1 - 1.0).abs() < 1.0e-7 {
                return Some(input);
            }
            made(Resized { input, scale: pair })
        }
        "CINinePartStretched" | "CINinePartTiled" => {
            let grow = point_of(inputs, "inputGrowAmount");
            let bp0 = point_of(inputs, "inputBreakpoint0");
            let bp1 = point_of(inputs, "inputBreakpoint1");
            if grow.0 == 0.0 && grow.1 == 0.0 {
                return Some(input);
            }
            made(NinePart {
                input,
                grow: (
                    clamped(grow.0, -MAX_OUTPUT_SIDE, MAX_OUTPUT_SIDE, 0.0),
                    clamped(grow.1, -MAX_OUTPUT_SIDE, MAX_OUTPUT_SIDE, 0.0),
                ),
                break0: bp0,
                break1: bp1,
                tiled: name == "CINinePartTiled",
            })
        }
        "CIStretchCrop" => {
            let size = point_of(inputs, "inputSize");
            let width = clamped(size.0, 1.0, MAX_OUTPUT_SIDE, 1280.0);
            let height = clamped(size.1, 1.0, MAX_OUTPUT_SIDE, 720.0);
            made(StretchCrop {
                input,
                size: (width, height),
                crop_amount: clamped(inputs.number("inputCropAmount"), 0.0, 1.0, 0.25),
                center_stretch: clamped(inputs.number("inputCenterStretchAmount"), 0.0, 1.0, 0.25),
            })
        }
        _ => None,
    }
}

struct AccordionFold {
    from: Arc<Recipe>,
    to: Arc<Recipe>,
    bottom_height: f64,
    folds: usize,
    shadow: f32,
    time: f64,
}

impl Effect for AccordionFold {
    fn extent(&self) -> Rect {
        union(self.from.extent(), self.to.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        if self.time <= 0.0 {
            return self.from.render(area, linear);
        }
        if self.time >= 1.0 {
            return self.to.render(area, linear);
        }
        let extent = self.extent();
        if is_empty(extent) || is_endless(extent) {
            return Raster::new(area);
        }
        let inside = area_within(area, extent);
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let split_x = extent.origin.x + extent.size.width * (1.0 - self.time);
        let fold_span = (extent.size.width - (split_x - extent.origin.x)).max(1.0);
        let count = self.folds.max(1) as f64;
        let map_from_x = |pixel_x: f64| {
            let normalized = (pixel_x - extent.origin.x) / (split_x - extent.origin.x).max(1.0e-4);
            extent.origin.x + normalized * extent.size.width
        };
        let map_to_x = |pixel_x: f64| {
            let normalized = (pixel_x - split_x) / fold_span;
            extent.origin.x + normalized * extent.size.width
        };
        let (mut from_min, mut from_max) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut to_min, mut to_max) = (f64::INFINITY, f64::NEG_INFINITY);
        for x in inside.x..inside.right() {
            let pixel_x = x as f64 + 0.5;
            if pixel_x <= split_x {
                let sample_x = map_from_x(pixel_x);
                from_min = from_min.min(sample_x);
                from_max = from_max.max(sample_x);
            } else {
                let sample_x = map_to_x(pixel_x);
                to_min = to_min.min(sample_x);
                to_max = to_max.max(sample_x);
            }
        }
        let row_min = inside.y as f64 - 1.0;
        let row_height = inside.height as f64 + 2.0;
        let from_needed = if from_min <= from_max {
            area_within(
                covering(Rect::new(
                    from_min - 1.0,
                    row_min,
                    from_max - from_min + 2.0,
                    row_height,
                )),
                grown(self.from.extent(), 1.0),
            )
        } else {
            Area::EMPTY
        };
        let to_needed = if to_min <= to_max {
            area_within(
                covering(Rect::new(to_min - 1.0, row_min, to_max - to_min + 2.0, row_height)),
                grown(self.to.extent(), 1.0),
            )
        } else {
            Area::EMPTY
        };
        let from_raster = self.from.render(from_needed, linear)?;
        let to_raster = self.to.render(to_needed, linear)?;
        painted(area, extent, |x, y| {
            let (pixel_x, pixel_y) = (x as f64 + 0.5, y as f64 + 0.5);
            if pixel_x <= split_x {
                let norm_x = (pixel_x - extent.origin.x) / (split_x - extent.origin.x).max(1.0e-4);
                let source_x = extent.origin.x + norm_x * extent.size.width;
                let phase = (norm_x * count).fract();
                let tilt = if ((norm_x * count).floor() as i64) % 2 == 0 {
                    1.0 - self.shadow * (self.time as f32) * (1.0 - phase as f32)
                } else {
                    1.0 - self.shadow * (self.time as f32) * (phase as f32)
                };
                let vertical_scale = if self.bottom_height > 0.0 {
                    let ratio = (pixel_y - extent.origin.y) / extent.size.height.max(1.0);
                    extent.origin.y + ratio * extent.size.height
                } else {
                    pixel_y
                };
                let sample = from_raster.sample(source_x, vertical_scale);
                [sample[0] * tilt, sample[1] * tilt, sample[2] * tilt, sample[3]]
            } else {
                let target_x = map_to_x(pixel_x);
                to_raster.sample(target_x, pixel_y)
            }
        })
    }
}

struct PageCurlWithShadow {
    from: Arc<Recipe>,
    to: Arc<Recipe>,
    backside: Option<Arc<Recipe>>,
    extent: Rect,
    time: f64,
    angle: f64,
    radius: f64,
    shadow_size: f64,
    shadow_amount: f32,
}

impl Effect for PageCurlWithShadow {
    fn extent(&self) -> Rect {
        let base = union(self.from.extent(), self.to.extent());
        if is_empty(base) || is_endless(base) {
            return base;
        }
        let grow = (self.radius * self.shadow_size * 0.6).ceil().min(64.0);
        grown(base, grow)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        if self.time <= 0.0 {
            return self.from.render(area, linear);
        }
        if self.time >= 1.0 {
            return self.to.render(area, linear);
        }
        let extent = self.extent();
        let from_raster = self.from.render(area, linear)?;
        let to_raster = self.to.render(area, linear)?;
        let back_raster = match &self.backside {
            Some(recipe) => Some(recipe.render(area, linear)?),
            None => None,
        };
        let (sine, cosine) = self.angle.sin_cos();
        let active = if is_empty(self.extent) {
            union(self.from.extent(), self.to.extent())
        } else {
            self.extent
        };
        let span = active.size.width.hypot(active.size.height).max(1.0);
        let edge = self.time * (span + self.radius) - self.radius * 0.5;
        let shadow_band = (self.radius * self.shadow_size).max(4.0);
        let shadow_fade = (eased(self.time * 10.0) * eased((1.0 - self.time) * 10.0)) as f32;
        painted(area, extent, |x, y| {
            let (pixel_x, pixel_y) = (x as f64 + 0.5, y as f64 + 0.5);
            let along = (pixel_x - active.origin.x) * cosine + (pixel_y - active.origin.y) * sine;
            let delta = along - edge;
            let base_from = from_raster.get(x, y);
            let base_to = to_raster.get(x, y);
            if delta < 0.0 {
                let proximity = (1.0 + delta / shadow_band).clamp(0.0, 1.0) as f32;
                let shade = 1.0 - self.shadow_amount * shadow_fade * proximity * 0.25;
                [base_to[0] * shade, base_to[1] * shade, base_to[2] * shade, base_to[3]]
            } else if delta < self.radius * 0.5 {
                let curl_share = eased(delta / (self.radius * 0.5)) as f32;
                let back = back_raster.as_ref().map_or(base_from, |raster| raster.get(x, y));
                mixed(back, base_from, curl_share)
            } else {
                base_from
            }
        })
    }
}

struct KeystoneRectify {
    input: Arc<Recipe>,
    corners: [(f64, f64); 4],
    size: (f64, f64),
}

impl Effect for KeystoneRectify {
    fn extent(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        let inside = area_within(area, self.extent());
        if is_empty(whole) || inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let [top_left, top_right, bottom_right, bottom_left] = self.corners;
        let map_point = |x: f64, y: f64| {
            let across = x / self.size.0.max(1.0);
            let up = y / self.size.1.max(1.0);
            let bottom_x = bottom_left.0 + (bottom_right.0 - bottom_left.0) * across;
            let bottom_y = bottom_left.1 + (bottom_right.1 - bottom_left.1) * across;
            let top_x = top_left.0 + (top_right.0 - top_left.0) * across;
            let top_y = top_left.1 + (top_right.1 - top_left.1) * across;
            (bottom_x + (top_x - bottom_x) * up, bottom_y + (top_y - bottom_y) * up)
        };
        let corners = [
            map_point(inside.x as f64, inside.y as f64),
            map_point(inside.right() as f64, inside.y as f64),
            map_point(inside.x as f64, inside.top() as f64),
            map_point(inside.right() as f64, inside.top() as f64),
        ];
        let min_x = corners.iter().fold(f64::INFINITY, |low, point| low.min(point.0));
        let max_x = corners.iter().fold(f64::NEG_INFINITY, |high, point| high.max(point.0));
        let min_y = corners.iter().fold(f64::INFINITY, |low, point| low.min(point.1));
        let max_y = corners.iter().fold(f64::NEG_INFINITY, |high, point| high.max(point.1));
        let seen = Rect::new(min_x - 1.0, min_y - 1.0, max_x - min_x + 2.0, max_y - min_y + 2.0);
        let needed = if is_endless(whole) {
            covering(seen)
        } else {
            area_within(covering(seen), grown(whole, 1.0))
        };
        let source = self.input.render(needed, linear)?;
        painted(area, self.extent(), |x, y| {
            let (sample_x, sample_y) = map_point(x as f64 + 0.5, y as f64 + 0.5);
            source.sample(sample_x, sample_y)
        })
    }
}

struct PerspectiveRotate {
    input: Arc<Recipe>,
    focal: f64,
    pitch: f64,
    yaw: f64,
    roll: f64,
}

impl PerspectiveRotate {
    fn project(&self, point: (f64, f64), center: (f64, f64), depth: f64) -> (f64, f64) {
        let mut vx = point.0 - center.0;
        let mut vy = point.1 - center.1;
        let mut vz = 0.0;
        let (sr, cr) = self.roll.sin_cos();
        let (rx, ry) = (vx * cr - vy * sr, vx * sr + vy * cr);
        vx = rx;
        vy = ry;
        let (sp, cp) = self.pitch.sin_cos();
        let (py, pz) = (vy * cp - vz * sp, vy * sp + vz * cp);
        vy = py;
        vz = pz;
        let (sy, cy) = self.yaw.sin_cos();
        let (yx, yz) = (vx * cy + vz * sy, -vx * sy + vz * cy);
        let scale = depth / (depth + yz).max(1.0);
        (center.0 + yx * scale, center.1 + vy * scale)
    }

    fn projected_corners(&self, whole: Rect) -> [(f64, f64); 4] {
        let center = (
            whole.origin.x + whole.size.width * 0.5,
            whole.origin.y + whole.size.height * 0.5,
        );
        let depth = whole.size.width.max(whole.size.height) * (self.focal / 28.0).max(0.5);
        let (x0, y0) = (whole.origin.x, whole.origin.y);
        let (x1, y1) = (x0 + whole.size.width, y0 + whole.size.height);
        [
            self.project((x0, y1), center, depth),
            self.project((x1, y1), center, depth),
            self.project((x1, y0), center, depth),
            self.project((x0, y0), center, depth),
        ]
    }
}

impl Effect for PerspectiveRotate {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return whole;
        }
        onto_corners(self.projected_corners(whole))
            .map(|warp| Warped {
                input: self.input.clone(),
                warp,
            })
            .map_or(whole, |warped| warped.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return self.input.render(area, linear);
        }
        let Some(warp) = onto_corners(self.projected_corners(whole)) else {
            return self.input.render(area, linear);
        };
        Warped {
            input: self.input.clone(),
            warp,
        }
        .render(area, linear)
    }
}

struct NinePart {
    input: Arc<Recipe>,
    grow: (f64, f64),
    break0: (f64, f64),
    break1: (f64, f64),
    tiled: bool,
}

fn map_nine_axis(coord: f64, origin: f64, size: f64, grow: f64, low_cut: f64, high_cut: f64, tiled: bool) -> f64 {
    let local = coord - origin;
    let first = (low_cut - origin).clamp(0.0, size);
    let second = (high_cut - origin).clamp(first, size);
    let middle_in = second - first;
    let middle_out = (middle_in + grow).max(0.0);
    if local < first {
        origin + local
    } else if local < first + middle_out {
        if middle_in <= 1.0e-6 {
            origin + first
        } else if tiled {
            origin + first + (local - first).rem_euclid(middle_in)
        } else {
            origin + first + (local - first) * (middle_in / middle_out.max(1.0e-6))
        }
    } else {
        origin + second + (local - (first + middle_out))
    }
}

impl Effect for NinePart {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return whole;
        }
        let width = (whole.size.width + self.grow.0).max(0.0);
        let height = (whole.size.height + self.grow.1).max(0.0);
        Rect::new(whole.origin.x, whole.origin.y, width, height)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        if is_endless(whole) {
            return self.input.render(area, linear);
        }
        let extent = self.extent();
        let inside = area_within(area, extent);
        if is_empty(whole) || is_empty(extent) || inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
        for x in inside.x..inside.right() {
            let sample_x = map_nine_axis(
                x as f64 + 0.5,
                whole.origin.x,
                whole.size.width,
                self.grow.0,
                self.break0.0,
                self.break1.0,
                self.tiled,
            );
            min_x = min_x.min(sample_x);
            max_x = max_x.max(sample_x);
        }
        let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
        for y in inside.y..inside.top() {
            let sample_y = map_nine_axis(
                y as f64 + 0.5,
                whole.origin.y,
                whole.size.height,
                self.grow.1,
                self.break0.1,
                self.break1.1,
                self.tiled,
            );
            min_y = min_y.min(sample_y);
            max_y = max_y.max(sample_y);
        }
        let seen = Rect::new(min_x - 1.0, min_y - 1.0, max_x - min_x + 2.0, max_y - min_y + 2.0);
        let needed = area_within(covering(seen), grown(whole, 1.0));
        let source = self.input.render(needed, linear)?;
        painted(area, extent, |x, y| {
            let sample_x = map_nine_axis(
                x as f64 + 0.5,
                whole.origin.x,
                whole.size.width,
                self.grow.0,
                self.break0.0,
                self.break1.0,
                self.tiled,
            );
            let sample_y = map_nine_axis(
                y as f64 + 0.5,
                whole.origin.y,
                whole.size.height,
                self.grow.1,
                self.break0.1,
                self.break1.1,
                self.tiled,
            );
            source.sample(sample_x, sample_y)
        })
    }
}

struct StretchCrop {
    input: Arc<Recipe>,
    size: (f64, f64),
    crop_amount: f64,
    center_stretch: f64,
}

impl Effect for StretchCrop {
    fn extent(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return Raster::new(area);
        }
        let inside = area_within(area, self.extent());
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let input_aspect = whole.size.width / whole.size.height.max(1.0);
        let output_aspect = self.size.0 / self.size.1.max(1.0);
        let (crop_x, crop_y) = if output_aspect > input_aspect {
            let full_crop_y = 1.0 - input_aspect / output_aspect;
            (0.0, full_crop_y * self.crop_amount)
        } else {
            let full_crop_x = 1.0 - output_aspect / input_aspect;
            (full_crop_x * self.crop_amount, 0.0)
        };
        let keep_x = (1.0 - crop_x).max(0.01);
        let keep_y = (1.0 - crop_y).max(0.01);
        let warp_axis = |norm: f64| -> f64 {
            let centered = norm * 2.0 - 1.0;
            let curved = centered * (1.0 - self.center_stretch) + centered.powi(3) * self.center_stretch;
            curved * 0.5 + 0.5
        };
        let map_x =
            |x: f64| whole.origin.x + ((1.0 - keep_x) * 0.5 + warp_axis(x / self.size.0) * keep_x) * whole.size.width;
        let map_y =
            |y: f64| whole.origin.y + ((1.0 - keep_y) * 0.5 + warp_axis(y / self.size.1) * keep_y) * whole.size.height;
        let min_x = map_x(inside.x as f64);
        let max_x = map_x(inside.right() as f64);
        let min_y = map_y(inside.y as f64);
        let max_y = map_y(inside.top() as f64);
        let seen = Rect::new(min_x - 1.0, min_y - 1.0, max_x - min_x + 2.0, max_y - min_y + 2.0);
        let source = self
            .input
            .render(area_within(covering(seen), grown(whole, 1.0)), linear)?;
        painted(area, self.extent(), |x, y| {
            source.sample(map_x(x as f64 + 0.5), map_y(y as f64 + 0.5))
        })
    }
}
