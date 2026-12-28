//! The fixed-function states of a render pipeline, from Metal's numbers to Vulkan's.
//!
//! Used by `super::vulkan_render`, which says which combination it draws with, and
//! `super::vulkan_pipelines`, which has one built. Uses `super::{backend, constants, vulkan_formats}`.
//!
//! Main parts, in order: `DepthState`, `Variant`, the vertex input, the blend state and `build_render`.

use ash::vk;

use super::backend::{ColorAttachmentBlend, DepthStencilSpec, StencilOpSpec, VertexLayoutSpec};
use super::constants::{
    COMPARE_ALWAYS, PRIMITIVE_LINE, PRIMITIVE_LINE_STRIP, PRIMITIVE_POINT, PRIMITIVE_TRIANGLE_STRIP,
    STEP_FUNCTION_CONSTANT, STEP_FUNCTION_PER_INSTANCE,
};
use super::vulkan_formats::{vertex_format, with_four};
use super::vulkan_passes::PassKey;
use super::vulkan_pipelines::RenderPipeline;
use crate::apple::graphics::vulkan::device::Device;

/// Vulkan's test and operations of one face of the stencil.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Face {
    pub(super) compare: vk::CompareOp,
    pub(super) failure: vk::StencilOp,
    pub(super) depth_failure: vk::StencilOp,
    pub(super) pass: vk::StencilOp,
}

/// An `MTLDepthStencilState` as far as the pass's attachments let it act.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct DepthState {
    pub(super) depth_test: bool,
    pub(super) depth_write: bool,
    pub(super) compare: vk::CompareOp,
    pub(super) stencil_test: bool,
    pub(super) front: Face,
    pub(super) back: Face,
}

impl DepthState {
    pub(super) fn new(spec: &DepthStencilSpec, has_depth: bool, has_stencil: bool) -> Self {
        // `MTLCompareFunction` and `MTLStencilOperation` number theirs as Vulkan does.
        let compare = |function: usize| vk::CompareOp::from_raw(function.min(7) as i32);
        let operation = |operation: usize| vk::StencilOp::from_raw(operation.min(7) as i32);
        let face = |given: Option<StencilOpSpec>| {
            let given = given.unwrap_or_default();
            Face {
                compare: compare(given.compare_function),
                failure: operation(given.stencil_failure),
                depth_failure: operation(given.depth_failure),
                pass: operation(given.depth_stencil_pass),
            }
        };
        Self {
            depth_test: has_depth && (spec.depth_compare != COMPARE_ALWAYS || spec.depth_write_enabled),
            depth_write: has_depth && spec.depth_write_enabled,
            compare: compare(spec.depth_compare),
            stencil_test: has_stencil && (spec.front_stencil.is_some() || spec.back_stencil.is_some()),
            front: face(spec.front_stencil),
            back: face(spec.back_stencil),
        }
    }

    fn op_state(face: Face) -> vk::StencilOpState {
        vk::StencilOpState {
            fail_op: face.failure,
            pass_op: face.pass,
            depth_fail_op: face.depth_failure,
            compare_op: face.compare,
            compare_mask: u32::MAX,
            write_mask: u32::MAX,
            reference: 0,
        }
    }
}

/// What has to be part of the pipeline itself for one combination.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Variant {
    pub(super) pass: PassKey,
    /// The `MTLPrimitiveType`; where topology is set per draw, only its class counts.
    pub(super) primitive: usize,
    pub(super) fill_lines: bool,
    pub(super) depth_clamp: bool,
    pub(super) viewports: u32,
    /// Strides by vertex binding, on chips that cannot set them per draw.
    pub(super) strides: Vec<u32>,
    /// Cull mode, winding and depth rules, on such chips too.
    pub(super) fixed: Option<(usize, usize, DepthState)>,
    /// The pass places its samples itself.
    pub(super) places: bool,
}

/// The pass's sample places as Vulkan takes them.
pub(super) fn sample_spots(places: &[[f32; 2]]) -> Vec<vk::SampleLocationEXT> {
    let most = 15.0 / 16.0;
    places
        .iter()
        .map(|&[x, y]| vk::SampleLocationEXT {
            x: x.clamp(0.0, most),
            y: y.clamp(0.0, most),
        })
        .collect()
}

/// One pixel's places, the same for every pixel.
pub(super) fn sample_info(spots: &[vk::SampleLocationEXT]) -> vk::SampleLocationsInfoEXT<'_> {
    vk::SampleLocationsInfoEXT::default()
        .sample_locations_per_pixel(vk::SampleCountFlags::from_raw(spots.len() as u32))
        .sample_location_grid_size(vk::Extent2D { width: 1, height: 1 })
        .sample_locations(spots)
}

pub(super) fn topology(primitive: usize) -> vk::PrimitiveTopology {
    match primitive {
        PRIMITIVE_POINT => vk::PrimitiveTopology::POINT_LIST,
        PRIMITIVE_LINE => vk::PrimitiveTopology::LINE_LIST,
        PRIMITIVE_LINE_STRIP => vk::PrimitiveTopology::LINE_STRIP,
        PRIMITIVE_TRIANGLE_STRIP => vk::PrimitiveTopology::TRIANGLE_STRIP,
        _ => vk::PrimitiveTopology::TRIANGLE_LIST,
    }
}

/// The list topology of a primitive's class.
pub(super) fn class_of(primitive: usize) -> usize {
    match primitive {
        PRIMITIVE_POINT => PRIMITIVE_POINT,
        PRIMITIVE_LINE | PRIMITIVE_LINE_STRIP => PRIMITIVE_LINE,
        _ => super::constants::PRIMITIVE_TRIANGLE,
    }
}

pub(super) fn cull_mode(mode: usize) -> vk::CullModeFlags {
    // None, front and back, numbered alike.
    vk::CullModeFlags::from_raw(mode.min(2) as u32)
}

pub(super) fn front_face(winding: usize) -> vk::FrontFace {
    // Metal's clockwise (0) is meant in a picture whose rows go down, which the flipped viewport keeps.
    if winding == super::constants::WINDING_CLOCKWISE {
        vk::FrontFace::CLOCKWISE
    } else {
        vk::FrontFace::COUNTER_CLOCKWISE
    }
}

struct VertexInput {
    bindings: Vec<vk::VertexInputBindingDescription>,
    attributes: Vec<vk::VertexInputAttributeDescription>,
    divisors: Vec<vk::VertexInputBindingDivisorDescriptionEXT>,
}

fn layout_of(pipeline: &RenderPipeline, index: Option<usize>) -> Option<&VertexLayoutSpec> {
    let index = index?;
    pipeline
        .given
        .vertex_layouts
        .iter()
        .find(|layout| layout.buffer_index == index)
}

fn vertex_input(device: &Device, pipeline: &RenderPipeline, strides: &[u32]) -> VertexInput {
    let mut input = VertexInput {
        bindings: Vec::new(),
        attributes: Vec::new(),
        divisors: Vec::new(),
    };
    for (binding, &index) in pipeline.bindings.iter().enumerate() {
        let layout = layout_of(pipeline, index);
        let step = layout.map_or(STEP_FUNCTION_CONSTANT, |layout| layout.step_function);
        let rate = if step == STEP_FUNCTION_PER_INSTANCE {
            vk::VertexInputRate::INSTANCE
        } else {
            vk::VertexInputRate::VERTEX
        };
        input.bindings.push(vk::VertexInputBindingDescription {
            binding: binding as u32,
            stride: strides.get(binding).copied().unwrap_or(0),
            input_rate: rate,
        });
        let step_rate = layout.map_or(1, |layout| layout.step_rate) as u32;
        let allowed = device.features.divisor && (step_rate != 0 || device.features.zero_divisor);
        if rate == vk::VertexInputRate::INSTANCE && step_rate != 1 && allowed {
            input.divisors.push(vk::VertexInputBindingDivisorDescriptionEXT {
                binding: binding as u32,
                divisor: step_rate,
            });
        }
    }
    for attribute in &pipeline.inputs {
        let given = pipeline
            .given
            .vertex_attributes
            .iter()
            .find(|given| given.location == attribute.location);
        let index = given.map(|given| given.buffer_index);
        let binding = pipeline.bindings.iter().position(|&known| known == index).unwrap_or(0);
        let (mut format, offset) = match given {
            Some(given) => (vertex_format(given.format, attribute.is_integer).0, given.offset),
            None if attribute.is_integer => (vk::Format::R32G32B32A32_UINT, 0),
            None => (vk::Format::R32G32B32A32_SFLOAT, 0),
        };
        if !device.takes_vertices_of(format) {
            format = with_four(format);
        }
        input.attributes.push(vk::VertexInputAttributeDescription {
            location: attribute.location,
            binding: binding as u32,
            format,
            offset: offset as u32,
        });
    }
    input
}

fn blend_factor(factor: usize, dual: bool) -> vk::BlendFactor {
    use vk::BlendFactor as Factor;
    match factor {
        0 => Factor::ZERO,
        1 => Factor::ONE,
        2 => Factor::SRC_COLOR,
        3 => Factor::ONE_MINUS_SRC_COLOR,
        4 => Factor::SRC_ALPHA,
        5 => Factor::ONE_MINUS_SRC_ALPHA,
        6 => Factor::DST_COLOR,
        7 => Factor::ONE_MINUS_DST_COLOR,
        8 => Factor::DST_ALPHA,
        9 => Factor::ONE_MINUS_DST_ALPHA,
        10 => Factor::SRC_ALPHA_SATURATE,
        11 => Factor::CONSTANT_COLOR,
        12 => Factor::ONE_MINUS_CONSTANT_COLOR,
        13 => Factor::CONSTANT_ALPHA,
        14 => Factor::ONE_MINUS_CONSTANT_ALPHA,
        15 if dual => Factor::SRC1_COLOR,
        16 if dual => Factor::ONE_MINUS_SRC1_COLOR,
        17 if dual => Factor::SRC1_ALPHA,
        18 if dual => Factor::ONE_MINUS_SRC1_ALPHA,
        _ => Factor::ONE,
    }
}

fn blend_state(blend: &ColorAttachmentBlend, dual: bool) -> vk::PipelineColorBlendAttachmentState {
    // Add, subtract, reverse subtract, least and most, numbered alike.
    let operation = |operation: usize| vk::BlendOp::from_raw(operation.min(4) as i32);
    // Metal's write mask counts alpha, blue, green, red from the lowest bit; Vulkan the other way.
    let mask = (blend.write_mask as u32 & 0xF).reverse_bits() >> 28;
    vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(blend.blending_enabled)
        .src_color_blend_factor(blend_factor(blend.source_rgb_factor, dual))
        .dst_color_blend_factor(blend_factor(blend.destination_rgb_factor, dual))
        .color_blend_op(operation(blend.rgb_operation))
        .src_alpha_blend_factor(blend_factor(blend.source_alpha_factor, dual))
        .dst_alpha_blend_factor(blend_factor(blend.destination_alpha_factor, dual))
        .alpha_blend_op(operation(blend.alpha_operation))
        .color_write_mask(vk::ColorComponentFlags::from_raw(mask))
}

/// Whether blending is defined for a format; whole-number targets take none.
fn blends(device: &Device, format: vk::Format) -> bool {
    device
        .format_uses(format)
        .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND)
}

pub(super) fn build_render(
    device: &Device,
    cache: vk::PipelineCache,
    layout: vk::PipelineLayout,
    pass: vk::RenderPass,
    pipeline: &RenderPipeline,
    variant: &Variant,
) -> Result<vk::Pipeline, String> {
    let features = device.features;
    let mut stages = vec![vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::VERTEX)
        .module(pipeline.vertex_module)
        .name(c"main")];
    if pipeline.has_fragment && pipeline.given.rasterization_enabled {
        stages.push(
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(pipeline.fragment_module)
                .name(c"main"),
        );
    }
    if pipeline.patch.is_some() {
        // The module holds the control and evaluation stages under the same name.
        let tessellating = [
            vk::ShaderStageFlags::TESSELLATION_CONTROL,
            vk::ShaderStageFlags::TESSELLATION_EVALUATION,
        ];
        stages.extend(tessellating.map(|stage| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(stage)
                .module(pipeline.vertex_module)
                .name(c"main")
        }));
    }
    let input = vertex_input(device, pipeline, &variant.strides);
    let mut divisors =
        vk::PipelineVertexInputDivisorStateCreateInfoEXT::default().vertex_binding_divisors(&input.divisors);
    let mut vertices = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&input.bindings)
        .vertex_attribute_descriptions(&input.attributes);
    if !input.divisors.is_empty() {
        vertices = vertices.push_next(&mut divisors);
    }
    let strips =
        pipeline.patch.is_none() && matches!(variant.primitive, PRIMITIVE_LINE_STRIP | PRIMITIVE_TRIANGLE_STRIP);
    let shaped = match pipeline.patch {
        Some(_) => vk::PrimitiveTopology::PATCH_LIST,
        None => topology(variant.primitive),
    };
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(shaped)
        .primitive_restart_enable(strips);
    let points = pipeline.patch.map_or(1, |patch| patch.points.clamp(1, 32));
    let tessellation = vk::PipelineTessellationStateCreateInfo::default().patch_control_points(points);
    let viewports = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(variant.viewports.max(1))
        .scissor_count(variant.viewports.max(1));
    let (cull, winding, depth) =
        variant
            .fixed
            .unwrap_or((0, 0, DepthState::new(&DepthStencilSpec::default(), false, false)));
    let fill = if variant.fill_lines && features.fill_lines {
        vk::PolygonMode::LINE
    } else {
        vk::PolygonMode::FILL
    };
    let thin = matches!(
        shaped,
        vk::PrimitiveTopology::LINE_LIST | vk::PrimitiveTopology::LINE_STRIP
    ) || fill == vk::PolygonMode::LINE;
    // Metal's lines follow the diamond-exit rule. Vulkan offers it without multisampling and
    // coverage from alpha only.
    let exact = features.bresenham_lines && thin && variant.pass.samples <= 1 && !pipeline.given.alpha_to_coverage;
    let mut ruled = vk::PipelineRasterizationLineStateCreateInfoKHR::default()
        .line_rasterization_mode(vk::LineRasterizationModeKHR::BRESENHAM);
    let mut raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(fill)
        .cull_mode(cull_mode(cull))
        .front_face(front_face(winding))
        .depth_bias_enable(true)
        .depth_clamp_enable(variant.depth_clamp && features.depth_clamp)
        .rasterizer_discard_enable(!pipeline.given.rasterization_enabled)
        .line_width(1.0);
    if exact {
        raster = raster.push_next(&mut ruled);
    }
    // The places themselves are set per draw.
    let mut placing = vk::PipelineSampleLocationsStateCreateInfoEXT::default().sample_locations_enable(true);
    let mut samples = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::from_raw(variant.pass.samples.max(1)))
        .alpha_to_coverage_enable(pipeline.given.alpha_to_coverage);
    if variant.places {
        samples = samples.push_next(&mut placing);
    }
    let deep = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(depth.depth_test)
        .depth_write_enable(depth.depth_write)
        .depth_compare_op(depth.compare)
        .stencil_test_enable(depth.stencil_test)
        .front(DepthState::op_state(depth.front))
        .back(DepthState::op_state(depth.back));
    let dual = features.dual_source_blend;
    let colors: Vec<vk::PipelineColorBlendAttachmentState> = variant
        .pass
        .colors
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let given = pipeline.given.color_attachments.get(index).copied().unwrap_or_default();
            let mut state = blend_state(&given, dual);
            let Some(color) = color else {
                return state.color_write_mask(vk::ColorComponentFlags::empty());
            };
            if !blends(device, color.format) {
                state = state.blend_enable(false);
            }
            if !pipeline.has_fragment {
                state = state.color_write_mask(vk::ColorComponentFlags::empty());
            }
            state
        })
        .collect();
    let blending = vk::PipelineColorBlendStateCreateInfo::default().attachments(&colors);
    use vk::DynamicState as Set;
    let mut dynamic = vec![
        Set::VIEWPORT,
        Set::SCISSOR,
        Set::DEPTH_BIAS,
        Set::BLEND_CONSTANTS,
        Set::STENCIL_REFERENCE,
        Set::STENCIL_COMPARE_MASK,
        Set::STENCIL_WRITE_MASK,
    ];
    if features.dynamic_state {
        dynamic.extend([
            Set::CULL_MODE,
            Set::FRONT_FACE,
            Set::PRIMITIVE_TOPOLOGY,
            Set::PRIMITIVE_RESTART_ENABLE,
            Set::DEPTH_TEST_ENABLE,
            Set::DEPTH_WRITE_ENABLE,
            Set::DEPTH_COMPARE_OP,
            Set::STENCIL_TEST_ENABLE,
            Set::STENCIL_OP,
        ]);
        if !input.bindings.is_empty() {
            dynamic.push(Set::VERTEX_INPUT_BINDING_STRIDE);
        }
    }
    if variant.places {
        dynamic.push(Set::SAMPLE_LOCATIONS_EXT);
    }
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
    let mut made = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertices)
        .input_assembly_state(&assembly)
        .viewport_state(&viewports)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .depth_stencil_state(&deep)
        .color_blend_state(&blending)
        .dynamic_state(&dynamic)
        .layout(layout)
        .render_pass(pass);
    if pipeline.patch.is_some() {
        made = made.tessellation_state(&tessellation);
    }
    unsafe { device.logical.create_graphics_pipelines(cache, &[made], None) }
        .map(|pipelines| pipelines[0])
        .map_err(|(_, error)| format!("Vulkan: no render pipeline ({error})"))
}
