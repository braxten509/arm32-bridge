//! Render and compute pipeline states over Vulkan: the shaders once, a pipeline for each state they meet.
//!
//! Used by `super::vulkan_backend`, `super::vulkan_render` and `super::vulkan_compute`. Uses
//! `super::{vulkan_origins, vulkan_spirv, vulkan_states}` and `crate::apple::graphics::vulkan`.
//!
//! What Vulkan 1.3 can set for each draw is set there; on older chips it is part of the pipeline, and
//! a new one is made the first time a combination is drawn.
//!
//! Main parts, in order: `RenderPipeline` and `ComputePipeline`, creating and dropping them, and the
//! variants `render_variant` and `compute_variant`.

use std::collections::HashMap;
use std::sync::Arc;

use ash::vk;

use super::backend::{
    ColorAttachmentBlend, ComputePipelineSpec, RenderPipelineSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::constants::{BLEND_FACTOR_ONE, BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA};
use super::gles_samplers::written_settings;
use super::vulkan_backend::{said, State};
use super::vulkan_origins::{self, Asked};
use super::vulkan_patches::PatchShape;
use super::vulkan_picture_shaders;
use super::vulkan_spirv::{bind_root_table, reads_members, writes_built_in, BUILT_IN_LAYER, BUILT_IN_VIEWPORT};
use super::vulkan_states::{build_render, Variant};
use crate::apple::graphics::metal_shaders::root_table::{FIRST_INSTANCE_AT, FIRST_VERTEX_AT, IMAGEBLOCK_AT};
use crate::apple::graphics::metal_shaders::{
    SpirvGeometry, SpirvShader, VertexAttribute, TARGET_LAYER, TARGET_VIEWPORT,
};
use crate::apple::graphics::vulkan::recorder::Trash;

/// The samplers written in a shader, made for one pipeline.
#[derive(Default)]
pub(super) struct FixedSamplers {
    handles: Vec<u64>,
    pub(super) places: Vec<u32>,
}

/// What a pipeline is made of besides its shaders.
pub(super) struct Given {
    pub(super) vertex_attributes: Vec<VertexAttributeSpec>,
    pub(super) vertex_layouts: Vec<VertexLayoutSpec>,
    pub(super) color_attachments: Vec<ColorAttachmentBlend>,
    pub(super) alpha_to_coverage: bool,
    pub(super) rasterization_enabled: bool,
}

pub(super) struct RenderPipeline {
    pub(super) given: Given,
    /// The values the vertex shader reads from buffers.
    pub(super) inputs: Vec<VertexAttribute>,
    pub(super) has_fragment: bool,
    pub(super) reads_colors: bool,
    pub(super) writes_images: bool,
    pub(super) vertex_module: vk::ShaderModule,
    pub(super) fragment_module: vk::ShaderModule,
    /// The Metal buffer index behind each vertex binding; `None` for attributes nothing was given for.
    pub(super) bindings: Vec<Option<usize>>,
    pub(super) fixed: [FixedSamplers; 2],
    /// The vertex shader writes the viewport of what it draws.
    pub(super) writes_viewport: bool,
    /// And the layer.
    pub(super) writes_layer: bool,
    /// A shader reads the draw's first vertex or instance, which the root table holds.
    pub(super) reads_numbers: bool,
    /// Set for a pipeline that tessellates patches.
    pub(super) patch: Option<PatchShape>,
    /// It was written to be drawn once for each, keeping only what belongs there.
    pub(super) loops_layers: bool,
    pub(super) loops_viewports: bool,
    variants: HashMap<Variant, vk::Pipeline>,
}

pub(super) struct ComputePipeline {
    pub(super) shader: Arc<SpirvShader>,
    module: vk::ShaderModule,
    /// The threadgroup memory slots, in the order of their specialization constants.
    pub(super) shared_slots: Vec<u32>,
    pub(super) fixed: FixedSamplers,
    /// A tile kernel that lays its imageblock out itself, in a buffer.
    pub(super) imageblock: bool,
    variants: HashMap<([u32; 3], Vec<u32>), vk::Pipeline>,
}

impl State {
    fn shader_module(&self, shader: &SpirvShader, binding: u32) -> Result<vk::ShaderModule, String> {
        let mut words = shader.words.clone();
        bind_root_table(&mut words, binding);
        self.module_of(&words)
    }

    fn module_of(&self, words: &[u32]) -> Result<vk::ShaderModule, String> {
        let made = vk::ShaderModuleCreateInfo::default().code(words);
        unsafe { self.device.logical.create_shader_module(&made, None) }.map_err(said)
    }

    fn fixed_samplers(&mut self, written: &[u64]) -> Result<FixedSamplers, String> {
        let mut fixed = FixedSamplers::default();
        for &packed in written {
            let handle = self.make_sampler(&written_settings(packed))?;
            fixed.places.push(self.sampler_place(handle));
            fixed.handles.push(handle);
        }
        Ok(fixed)
    }

    pub(super) fn make_render_pipeline(&mut self, spec: &RenderPipelineSpec) -> Result<u64, String> {
        let features = self.device.features;
        let extras = &spec.extras;
        let mut asked = Asked {
            points: extras.draws_points,
            samples: extras.samples as u32,
            multiview: extras.amplification > 1,
            // Whole numbers for `pow2` and `integer`, then fractional odd and even.
            spacing: extras.partition.saturating_sub(1).min(2) as u8,
            clockwise: extras.clockwise,
            linked: extras.linked.clone(),
            ..Asked::default()
        };
        let mut vertex = vulkan_origins::spirv(&spec.vertex_function, &features, &asked)?;
        let patch = match vertex.geometry {
            None => None,
            Some(SpirvGeometry::Patch { quads, control_points }) => Some(PatchShape {
                quads,
                points: control_points,
                factor_step: extras.factor_step,
                factor_scaled: extras.factor_scaled,
                control_index: extras.control_index,
            }),
            Some(_) => return Err("Vulkan: object and mesh shaders are not supported".to_string()),
        };
        // Patches are never points, whatever the pipeline left unsaid.
        if patch.is_some() && asked.points {
            asked.points = false;
            vertex = vulkan_origins::spirv(&spec.vertex_function, &features, &asked)?;
        }
        asked.varyings = vertex
            .varyings
            .iter()
            .map(|varying| (varying.name.clone(), varying.location))
            .collect();
        let fragment = match &spec.fragment_function {
            Some(function) => Some(vulkan_origins::spirv(function, &features, &asked)?),
            None => None,
        };
        let numbers = [FIRST_VERTEX_AT, FIRST_INSTANCE_AT];
        let reads_numbers = [Some(&vertex), fragment.as_ref()]
            .into_iter()
            .flatten()
            .any(|shader| reads_members(&shader.words, &numbers));
        let writes_layer = writes_built_in(&vertex.words, BUILT_IN_LAYER);
        let writes_viewport = writes_built_in(&vertex.words, BUILT_IN_VIEWPORT);
        if writes_layer && !self.device.features.output_layer {
            return Err("Vulkan: the chip takes no layer from a vertex shader".to_string());
        }
        if writes_viewport && !self.device.features.output_viewport {
            return Err("Vulkan: the chip takes no viewport from a vertex shader".to_string());
        }
        let routed = &spec.vertex_function.glsl_source;
        let vertex_module = self.shader_module(&vertex, 0)?;
        let fragment_module = match &fragment {
            Some(shader) => self.shader_module(shader, 1)?,
            None => vk::ShaderModule::null(),
        };
        let mut bindings: Vec<Option<usize>> = Vec::new();
        for attribute in &vertex.attributes {
            let given = spec
                .vertex_attributes
                .iter()
                .find(|given| given.location == attribute.location);
            let index = given.map(|given| given.buffer_index);
            if !bindings.contains(&index) {
                bindings.push(index);
            }
        }
        let vertex_fixed = self.fixed_samplers(&vertex.fixed_samplers)?;
        let fragment_fixed = match &fragment {
            Some(shader) => self.fixed_samplers(&shader.fixed_samplers)?,
            None => FixedSamplers::default(),
        };
        let pipeline = RenderPipeline {
            given: Given {
                vertex_attributes: spec.vertex_attributes.clone(),
                vertex_layouts: spec.vertex_layouts.clone(),
                color_attachments: spec.color_attachments.clone(),
                alpha_to_coverage: spec.alpha_to_coverage,
                rasterization_enabled: spec.rasterization_enabled,
            },
            inputs: vertex.attributes.clone(),
            has_fragment: fragment.is_some(),
            reads_colors: fragment.as_ref().is_some_and(|shader| shader.reads_colors != 0),
            writes_images: vertex.writes_images || fragment.as_ref().is_some_and(|shader| shader.writes_images),
            writes_viewport,
            writes_layer,
            reads_numbers,
            patch,
            loops_layers: !writes_layer && routed.contains(TARGET_LAYER),
            loops_viewports: !writes_viewport && routed.contains(TARGET_VIEWPORT),
            vertex_module,
            fragment_module,
            bindings,
            fixed: [vertex_fixed, fragment_fixed],
            variants: HashMap::new(),
        };
        let handle = self.take_handle();
        self.render_pipelines.insert(handle, pipeline);
        Ok(handle)
    }

    /// The pipeline that lays a picture over what a pass has drawn so far, made once.
    pub(super) fn make_picture_pipeline(&mut self) -> Result<u64, String> {
        let vertex_module = self.module_of(&vulkan_picture_shaders::vertex())?;
        let fragment_module = self.module_of(&vulkan_picture_shaders::fragment())?;
        let over = ColorAttachmentBlend {
            blending_enabled: true,
            source_rgb_factor: BLEND_FACTOR_ONE,
            destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
            source_alpha_factor: BLEND_FACTOR_ONE,
            destination_alpha_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
            ..ColorAttachmentBlend::default()
        };
        let pipeline = RenderPipeline {
            given: Given {
                vertex_attributes: Vec::new(),
                vertex_layouts: Vec::new(),
                color_attachments: vec![over],
                alpha_to_coverage: false,
                rasterization_enabled: true,
            },
            inputs: Vec::new(),
            has_fragment: true,
            reads_colors: false,
            writes_images: false,
            vertex_module,
            fragment_module,
            bindings: Vec::new(),
            fixed: [FixedSamplers::default(), FixedSamplers::default()],
            writes_viewport: false,
            writes_layer: false,
            reads_numbers: false,
            patch: None,
            loops_layers: false,
            loops_viewports: false,
            variants: HashMap::new(),
        };
        let handle = self.take_handle();
        self.render_pipelines.insert(handle, pipeline);
        Ok(handle)
    }

    pub(super) fn drop_render_pipeline(&mut self, handle: u64) {
        let Some(pipeline) = self.render_pipelines.remove(&handle) else {
            return;
        };
        for &made in pipeline.variants.values() {
            self.discard(Trash::Pipeline(made));
        }
        for sampler in pipeline.fixed.iter().flat_map(|fixed| &fixed.handles) {
            self.drop_sampler(*sampler);
        }
        // Modules are only read while a pipeline is made.
        unsafe {
            let logical = &self.device.logical;
            logical.destroy_shader_module(pipeline.vertex_module, None);
            logical.destroy_shader_module(pipeline.fragment_module, None);
        }
    }

    /// The pipeline for one combination of state, made the first time it is drawn.
    pub(super) fn render_variant(&mut self, handle: u64, variant: &Variant) -> Result<vk::Pipeline, String> {
        let gone = || "Vulkan: the render pipeline is gone".to_string();
        let pipeline = self.render_pipelines.get(&handle).ok_or_else(gone)?;
        if let Some(&made) = pipeline.variants.get(variant) {
            return Ok(made);
        }
        let pass = self.render_pass(&variant.pass)?;
        let pipeline = self.render_pipelines.get(&handle).ok_or_else(gone)?;
        let made = build_render(
            &self.device,
            self.store.cache,
            self.big_set.pipeline_layout,
            pass,
            pipeline,
            variant,
        )?;
        self.store.note_made();
        if let Some(pipeline) = self.render_pipelines.get_mut(&handle) {
            pipeline.variants.insert(variant.clone(), made);
        }
        Ok(made)
    }

    pub(super) fn make_compute_pipeline(&mut self, spec: &ComputePipelineSpec) -> Result<u64, String> {
        let features = self.device.features;
        let asked = Asked {
            linked: spec.linked.clone(),
            stage_in: spec
                .compute_function
                .stage_in
                .as_ref()
                .and_then(|used| used.layout.clone()),
            ..Asked::default()
        };
        let shader = vulkan_origins::spirv(&spec.compute_function, &features, &asked)?;
        let module = self.shader_module(&shader, 0)?;
        let fixed = self.fixed_samplers(&shader.fixed_samplers)?;
        let shared_slots = shader.shared_buffers.clone();
        let pipeline = ComputePipeline {
            imageblock: reads_members(&shader.words, &[IMAGEBLOCK_AT]),
            shader,
            module,
            shared_slots,
            fixed,
            variants: HashMap::new(),
        };
        let handle = self.take_handle();
        self.compute_pipelines.insert(handle, pipeline);
        Ok(handle)
    }

    pub(super) fn drop_compute_pipeline(&mut self, handle: u64) {
        let Some(pipeline) = self.compute_pipelines.remove(&handle) else {
            return;
        };
        for &made in pipeline.variants.values() {
            self.discard(Trash::Pipeline(made));
        }
        for &sampler in &pipeline.fixed.handles {
            self.drop_sampler(sampler);
        }
        unsafe { self.device.logical.destroy_shader_module(pipeline.module, None) };
    }

    /// The pipeline for one group size and one set of shared memory lengths, in words.
    pub(super) fn compute_variant(
        &mut self,
        handle: u64,
        group: [u32; 3],
        shared_words: &[u32],
    ) -> Result<vk::Pipeline, String> {
        let pipeline = self
            .compute_pipelines
            .get(&handle)
            .ok_or_else(|| "Vulkan: the compute pipeline is gone".to_string())?;
        let key = (group, shared_words.to_vec());
        if let Some(&made) = pipeline.variants.get(&key) {
            return Ok(made);
        }
        // A tile kernel's set 2 holds the pass's colours.
        let layout = if pipeline.shader.reads_colors == 0 {
            self.big_set.pipeline_layout
        } else {
            self.big_set.tile_layout
        };
        // Constants 0 to 2 are the group's size; from 3 on, each shared slot's words.
        let mut entries: Vec<vk::SpecializationMapEntry> = Vec::new();
        let mut values: Vec<u32> = group.to_vec();
        let mut entry = |constant_id: u32, place: usize| {
            entries.push(vk::SpecializationMapEntry {
                constant_id,
                offset: (place * 4) as u32,
                size: 4,
            });
        };
        for axis in 0..3 {
            entry(axis, axis as usize);
        }
        for (&slot, &words) in pipeline.shared_slots.iter().zip(shared_words) {
            entry(3 + slot, values.len());
            values.push(words.max(1));
        }
        let data: Vec<u8> = values.iter().flat_map(|value| value.to_ne_bytes()).collect();
        let special = vk::SpecializationInfo::default().map_entries(&entries).data(&data);
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(pipeline.module)
            .name(c"main")
            .specialization_info(&special);
        // A grid's far edges are dispatched from a place further along.
        let made = [vk::ComputePipelineCreateInfo::default()
            .flags(vk::PipelineCreateFlags::DISPATCH_BASE)
            .stage(stage)
            .layout(layout)];
        let made = unsafe {
            self.device
                .logical
                .create_compute_pipelines(self.store.cache, &made, None)
        }
        .map_err(|(_, error)| said(error))?[0];
        self.store.note_made();
        if let Some(pipeline) = self.compute_pipelines.get_mut(&handle) {
            pipeline.variants.insert(key, made);
        }
        Ok(made)
    }
}
