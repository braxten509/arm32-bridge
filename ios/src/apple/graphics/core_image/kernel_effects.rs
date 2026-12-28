//! Core Image custom kernel `Effect` implementations and all 42 `CIBlendKernel` built-in modes.
//!
//! Used by `super::custom_kernels` and `super::render_target`. Uses `super::{custom_kernels,
//! kernel_bitcode, kernel_language, kernels, looks, raster, recipe}` and `apple_objects::runtime`.
//!
//! Main parts, in order: bound effect structs, built-in blend kernel factories, Porter-Duff/PDF
//! blend math (`mix_builtin`), and `Effect` trait implementations.

use std::sync::Arc;

use super::custom_kernels::{store_kernel, BuiltinBlend, KernelKind, KernelProgram, KernelState, RoiBlock};
use super::effect::Effect;
use super::kernel_language::{evaluate_kernel, BoundSampler, Value};
use super::kernels::Blend;
use super::looks::Taken;
use super::raster::{Area, Raster};
use super::recipe::{area_within, centre, covering, is_empty, is_endless, union, Recipe};
use super::shapes::{FilterMode, SamplerState};
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::{Class, Id, Sel};

#[derive(Clone)]
pub(super) enum BoundArg {
    Sampler(SamplerState),
    Image(Arc<Recipe>),
    Value(Value),
}

pub(super) struct GeneralKernelEffect {
    pub(super) extent: Rect,
    pub(super) program: KernelProgram,
    pub(super) arguments: Vec<BoundArg>,
    pub(super) roi_block: Option<Arc<RoiBlock>>,
}

pub(super) struct ColorKernelEffect {
    pub(super) extent: Rect,
    pub(super) program: KernelProgram,
    pub(super) arguments: Vec<BoundArg>,
}

pub(super) struct WarpKernelEffect {
    pub(super) extent: Rect,
    pub(super) program: KernelProgram,
    pub(super) input: Arc<Recipe>,
    pub(super) arguments: Vec<BoundArg>,
    pub(super) roi_block: Option<Arc<RoiBlock>>,
}

pub(super) struct BuiltinBlendEffect {
    pub(super) front: Arc<Recipe>,
    pub(super) back: Arc<Recipe>,
    pub(super) blend: BuiltinBlend,
}

fn builtin_blend(class: Class, name: &str, mode: BuiltinBlend) -> Id {
    store_kernel(
        class,
        KernelState {
            name: name.to_string(),
            kind: KernelKind::Blend,
            program: KernelProgram::BuiltinBlend(mode),
        },
    )
}

macro_rules! blend_factory {
    ($fn_name:ident, $label:literal, $mode:expr) => {
        pub(super) extern "C" fn $fn_name(class: Class, _: Sel) -> Id {
            builtin_blend(class, $label, $mode)
        }
    };
}

blend_factory!(blend_component_add, "_add", BuiltinBlend::Standard(Blend::Addition));
blend_factory!(
    blend_component_multiply,
    "_multiply",
    BuiltinBlend::Standard(Blend::MultiplyParts)
);
blend_factory!(blend_component_min, "_min", BuiltinBlend::Standard(Blend::Minimum));
blend_factory!(blend_component_max, "_max", BuiltinBlend::Standard(Blend::Maximum));
blend_factory!(blend_clear, "_clear", BuiltinBlend::Clear);
blend_factory!(blend_source, "_src", BuiltinBlend::Source);
blend_factory!(blend_destination, "_dst", BuiltinBlend::Destination);
blend_factory!(blend_source_over, "_srcOver", BuiltinBlend::Standard(Blend::SourceOver));
blend_factory!(blend_destination_over, "_dstOver", BuiltinBlend::DestinationOver);
blend_factory!(blend_source_in, "_srcIn", BuiltinBlend::Standard(Blend::SourceIn));
blend_factory!(blend_destination_in, "_dstIn", BuiltinBlend::DestinationIn);
blend_factory!(blend_source_out, "_srcOut", BuiltinBlend::Standard(Blend::SourceOut));
blend_factory!(blend_destination_out, "_dstOut", BuiltinBlend::DestinationOut);
blend_factory!(blend_source_atop, "_srcAtop", BuiltinBlend::Standard(Blend::SourceAtop));
blend_factory!(blend_destination_atop, "_dstAtop", BuiltinBlend::DestinationAtop);
blend_factory!(blend_exclusive_or, "_exclusiveOr", BuiltinBlend::ExclusiveOr);
blend_factory!(
    blend_multiply,
    "_multiplyBlendMode",
    BuiltinBlend::Standard(Blend::Multiply)
);
blend_factory!(blend_screen, "_screenBlendMode", BuiltinBlend::Standard(Blend::Screen));
blend_factory!(
    blend_overlay,
    "_overlayBlendMode",
    BuiltinBlend::Standard(Blend::Overlay)
);
blend_factory!(blend_darken, "_darkenBlendMode", BuiltinBlend::Standard(Blend::Darken));
blend_factory!(
    blend_lighten,
    "_lightenBlendMode",
    BuiltinBlend::Standard(Blend::Lighten)
);
blend_factory!(
    blend_color_dodge,
    "_colorDodgeBlendMode",
    BuiltinBlend::Standard(Blend::ColorDodge)
);
blend_factory!(
    blend_color_burn,
    "_colorBurnBlendMode",
    BuiltinBlend::Standard(Blend::ColorBurn)
);
blend_factory!(
    blend_hard_light,
    "_hardLightBlendMode",
    BuiltinBlend::Standard(Blend::HardLight)
);
blend_factory!(
    blend_soft_light,
    "_softLightBlendMode",
    BuiltinBlend::Standard(Blend::SoftLight)
);
blend_factory!(
    blend_difference,
    "_differenceBlendMode",
    BuiltinBlend::Standard(Blend::Difference)
);
blend_factory!(
    blend_exclusion,
    "_exclusionBlendMode",
    BuiltinBlend::Standard(Blend::Exclusion)
);
blend_factory!(
    blend_hue,
    "_hueBlendMode",
    BuiltinBlend::Standard(Blend::Whole(Taken::Hue))
);
blend_factory!(
    blend_saturation,
    "_saturationBlendMode",
    BuiltinBlend::Standard(Blend::Whole(Taken::Saturation))
);
blend_factory!(
    blend_color,
    "_colorBlendMode",
    BuiltinBlend::Standard(Blend::Whole(Taken::Color))
);
blend_factory!(
    blend_luminosity,
    "_luminosityBlendMode",
    BuiltinBlend::Standard(Blend::Whole(Taken::Brightness))
);
blend_factory!(
    blend_subtract,
    "_subtractBlendMode",
    BuiltinBlend::Standard(Blend::Subtract)
);
blend_factory!(blend_divide, "_divideBlendMode", BuiltinBlend::Standard(Blend::Divide));
blend_factory!(
    blend_linear_burn,
    "_linearBurnBlendMode",
    BuiltinBlend::Standard(Blend::LinearBurn)
);
blend_factory!(
    blend_linear_dodge,
    "_linearDodgeBlendMode",
    BuiltinBlend::Standard(Blend::LinearDodge)
);
blend_factory!(
    blend_linear_light,
    "_linearLightBlendMode",
    BuiltinBlend::Standard(Blend::LinearLight)
);
blend_factory!(
    blend_pin_light,
    "_pinLightBlendMode",
    BuiltinBlend::Standard(Blend::PinLight)
);
blend_factory!(
    blend_vivid_light,
    "_vividLightBlendMode",
    BuiltinBlend::Standard(Blend::VividLight)
);
blend_factory!(blend_hard_mix, "_hardMixBlendMode", BuiltinBlend::HardMix);
blend_factory!(blend_darker_color, "_darkerColorBlendMode", BuiltinBlend::DarkerColor);
blend_factory!(
    blend_lighter_color,
    "_lighterColorBlendMode",
    BuiltinBlend::LighterColor
);

pub(super) fn mix_builtin(mode: BuiltinBlend, front: [f32; 4], back: [f32; 4]) -> [f32; 4] {
    let front_alpha = front[3];
    let back_alpha = back[3];
    match mode {
        BuiltinBlend::Standard(blend) => blend.mix(front, back),
        BuiltinBlend::Clear => [0.0; 4],
        BuiltinBlend::Source => front,
        BuiltinBlend::Destination => back,
        BuiltinBlend::DestinationOver => std::array::from_fn(|i| back[i] + front[i] * (1.0 - back_alpha)),
        BuiltinBlend::DestinationIn => std::array::from_fn(|i| back[i] * front_alpha),
        BuiltinBlend::DestinationOut => std::array::from_fn(|i| back[i] * (1.0 - front_alpha)),
        BuiltinBlend::DestinationAtop => std::array::from_fn(|i| back[i] * front_alpha + front[i] * (1.0 - back_alpha)),
        BuiltinBlend::ExclusiveOr => {
            std::array::from_fn(|i| front[i] * (1.0 - back_alpha) + back[i] * (1.0 - front_alpha))
        }
        BuiltinBlend::HardMix => {
            let mut output = [0.0; 4];
            for i in 0..3 {
                let top = if front_alpha > 0.0 { front[i] / front_alpha } else { 0.0 };
                let bottom = if back_alpha > 0.0 { back[i] / back_alpha } else { 0.0 };
                let mixed = if top + bottom >= 1.0 { 1.0 } else { 0.0 };
                output[i] =
                    (1.0 - back_alpha) * front[i] + (1.0 - front_alpha) * back[i] + front_alpha * back_alpha * mixed;
            }
            output[3] = front_alpha + back_alpha - front_alpha * back_alpha;
            output
        }
        BuiltinBlend::DarkerColor => {
            let front_straight = if front_alpha > 0.0 {
                [front[0] / front_alpha, front[1] / front_alpha, front[2] / front_alpha]
            } else {
                [0.0; 3]
            };
            let back_straight = if back_alpha > 0.0 {
                [back[0] / back_alpha, back[1] / back_alpha, back[2] / back_alpha]
            } else {
                [0.0; 3]
            };
            let front_luma = 0.3 * front_straight[0] + 0.59 * front_straight[1] + 0.11 * front_straight[2];
            let back_luma = 0.3 * back_straight[0] + 0.59 * back_straight[1] + 0.11 * back_straight[2];
            let chosen = if front_luma < back_luma {
                front_straight
            } else {
                back_straight
            };
            let alpha = front_alpha + back_alpha - front_alpha * back_alpha;
            [
                (1.0 - back_alpha) * front[0] + (1.0 - front_alpha) * back[0] + front_alpha * back_alpha * chosen[0],
                (1.0 - back_alpha) * front[1] + (1.0 - front_alpha) * back[1] + front_alpha * back_alpha * chosen[1],
                (1.0 - back_alpha) * front[2] + (1.0 - front_alpha) * back[2] + front_alpha * back_alpha * chosen[2],
                alpha,
            ]
        }
        BuiltinBlend::LighterColor => {
            let front_straight = if front_alpha > 0.0 {
                [front[0] / front_alpha, front[1] / front_alpha, front[2] / front_alpha]
            } else {
                [0.0; 3]
            };
            let back_straight = if back_alpha > 0.0 {
                [back[0] / back_alpha, back[1] / back_alpha, back[2] / back_alpha]
            } else {
                [0.0; 3]
            };
            let front_luma = 0.3 * front_straight[0] + 0.59 * front_straight[1] + 0.11 * front_straight[2];
            let back_luma = 0.3 * back_straight[0] + 0.59 * back_straight[1] + 0.11 * back_straight[2];
            let chosen = if front_luma > back_luma {
                front_straight
            } else {
                back_straight
            };
            let alpha = front_alpha + back_alpha - front_alpha * back_alpha;
            [
                (1.0 - back_alpha) * front[0] + (1.0 - front_alpha) * back[0] + front_alpha * back_alpha * chosen[0],
                (1.0 - back_alpha) * front[1] + (1.0 - front_alpha) * back[1] + front_alpha * back_alpha * chosen[1],
                (1.0 - back_alpha) * front[2] + (1.0 - front_alpha) * back[2] + front_alpha * back_alpha * chosen[2],
                alpha,
            ]
        }
    }
}

fn eval_program(program: &KernelProgram, coord: [f32; 2], samplers: &[BoundSampler<'_>], values: &[Value]) -> Value {
    match program {
        KernelProgram::Source(parsed) => evaluate_kernel(parsed, coord, samplers, values),
        KernelProgram::Bitcode(bitcode) => bitcode.evaluate(coord, samplers, values),
        KernelProgram::BuiltinBlend(mode) => {
            let front = values.first().map_or([0.0; 4], |item| item.as_vec4());
            let back = values.get(1).map_or([0.0; 4], |item| item.as_vec4());
            Value::Vec4(mix_builtin(*mode, front, back))
        }
    }
}

impl Effect for GeneralKernelEffect {
    fn extent(&self) -> Rect {
        self.extent
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        let dest_rect = Rect::new(area.x as f64, area.y as f64, area.width as f64, area.height as f64);
        let mut owned_rasters: Vec<(Raster, FilterMode, [f32; 2], [f32; 2])> = Vec::new();
        let mut arg_values: Vec<Value> = Vec::with_capacity(self.arguments.len());
        let mut image_index = 0i32;
        for argument in &self.arguments {
            match argument {
                BoundArg::Sampler(sampler) => {
                    let roi = self
                        .roi_block
                        .as_ref()
                        .map_or(dest_rect, |block| block.query(image_index, dest_rect));
                    let sample_area = if is_endless(roi) || is_empty(roi) {
                        area
                    } else {
                        covering(roi)
                    };
                    let raster = sampler.render_source(sample_area, linear)?;
                    let extent = sampler.extent();
                    let slot = owned_rasters.len();
                    owned_rasters.push((
                        raster,
                        sampler.filter,
                        [extent.origin.x as f32, extent.origin.y as f32],
                        [extent.size.width as f32, extent.size.height as f32],
                    ));
                    arg_values.push(Value::SamplerIndex(slot));
                    image_index += 1;
                }
                BoundArg::Image(recipe) => {
                    let roi = self
                        .roi_block
                        .as_ref()
                        .map_or(dest_rect, |block| block.query(image_index, dest_rect));
                    let sample_area = if is_endless(roi) || is_empty(roi) {
                        area
                    } else {
                        covering(roi)
                    };
                    let raster = recipe.render(sample_area, linear)?;
                    let extent = recipe.extent();
                    let slot = owned_rasters.len();
                    owned_rasters.push((
                        raster,
                        FilterMode::Linear,
                        [extent.origin.x as f32, extent.origin.y as f32],
                        [extent.size.width as f32, extent.size.height as f32],
                    ));
                    arg_values.push(Value::SamplerIndex(slot));
                    image_index += 1;
                }
                BoundArg::Value(value) => arg_values.push(*value),
            }
        }
        let bound: Vec<BoundSampler<'_>> = owned_rasters
            .iter()
            .map(|(raster, filter, origin, size)| BoundSampler {
                raster,
                filter: *filter,
                origin: *origin,
                size: *size,
            })
            .collect();
        let inside = area_within(area, self.extent);
        for y in inside.y..inside.top() {
            for x in inside.x..inside.right() {
                let coord = [x as f32 + 0.5, y as f32 + 0.5];
                let pixel = eval_program(&self.program, coord, &bound, &arg_values).as_vec4();
                out.pixels[(y - area.y) as usize * area.width + (x - area.x) as usize] = pixel;
            }
        }
        Some(out)
    }
}

impl Effect for ColorKernelEffect {
    fn extent(&self) -> Rect {
        self.extent
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        let mut rendered_inputs: Vec<Option<Raster>> = Vec::with_capacity(self.arguments.len());
        for argument in &self.arguments {
            match argument {
                BoundArg::Image(recipe) => rendered_inputs.push(Some(recipe.render(area, linear)?)),
                BoundArg::Sampler(sampler) => rendered_inputs.push(Some(sampler.render_source(area, linear)?)),
                BoundArg::Value(_) => rendered_inputs.push(None),
            }
        }
        let inside = area_within(area, self.extent);
        let mut per_pixel = vec![Value::Float(0.0); self.arguments.len()];
        for y in inside.y..inside.top() {
            for x in inside.x..inside.right() {
                let offset = (y - area.y) as usize * area.width + (x - area.x) as usize;
                for (index, argument) in self.arguments.iter().enumerate() {
                    per_pixel[index] = match (argument, &rendered_inputs[index]) {
                        (_, Some(raster)) => Value::Vec4(raster.pixels[offset]),
                        (BoundArg::Value(value), None) => *value,
                        _ => Value::Vec4([0.0; 4]),
                    };
                }
                let coord = [x as f32 + 0.5, y as f32 + 0.5];
                out.pixels[offset] = eval_program(&self.program, coord, &[], &per_pixel).as_vec4();
            }
        }
        Some(out)
    }
}

impl Effect for WarpKernelEffect {
    fn extent(&self) -> Rect {
        self.extent
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        let dest_rect = Rect::new(area.x as f64, area.y as f64, area.width as f64, area.height as f64);
        let roi = self
            .roi_block
            .as_ref()
            .map_or(self.input.extent(), |block| block.query(0, dest_rect));
        let source_area = if is_endless(roi) || is_empty(roi) {
            covering(self.input.extent())
        } else {
            covering(roi)
        };
        let source = self.input.render(source_area, linear)?;
        let values: Vec<Value> = self
            .arguments
            .iter()
            .map(|item| match item {
                BoundArg::Value(value) => *value,
                _ => Value::Float(0.0),
            })
            .collect();
        let inside = area_within(area, self.extent);
        for y in inside.y..inside.top() {
            for x in inside.x..inside.right() {
                let offset = (y - area.y) as usize * area.width + (x - area.x) as usize;
                let (cx, cy) = centre(area, offset);
                let sampled = eval_program(&self.program, [cx as f32, cy as f32], &[], &values).as_vec2();
                out.pixels[offset] = source.sample(sampled[0] as f64, sampled[1] as f64);
            }
        }
        Some(out)
    }
}

impl Effect for BuiltinBlendEffect {
    fn extent(&self) -> Rect {
        match self.blend {
            BuiltinBlend::Clear => Rect::default(),
            BuiltinBlend::Source => self.front.extent(),
            BuiltinBlend::Destination => self.back.extent(),
            _ => union(self.front.extent(), self.back.extent()),
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        let front = self.front.render(area, linear)?;
        let back = self.back.render(area, linear)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            *pixel = mix_builtin(self.blend, front.pixels[index], back.pixels[index]);
        }
        Some(out)
    }
}
