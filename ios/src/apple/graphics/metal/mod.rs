//! Metal Objective-C framework, its OpenGL ES 3 and Vulkan backends, `CAMetalLayer`, and live `MTKView`.
//!
//! Used by `crate::apple::register` and `crate::apple::media::core_video::metal_texture_cache` to
//! provide a real Metal device, shader library/pipeline compilation via `super::metal_shaders`,
//! GPU buffers/textures/samplers, command encoders, and frame presentation. The `vulkan_*` files are
//! used when `METAL_WAY=vulkan`; everything this project draws itself stays on OpenGL ES.
//!
//! Uses `super::{eagl, geometry, layers, metal_shaders, opengl, pvrtc}`, `crate::apple::core_data`,
//! `crate::apple::screens::views`, `crate::apple::shared`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, public re-exports, property macros, Metal C ABI
//! structs, `register`, and shared error, protocol, allocation, and class-definition utilities.

mod amplification;
mod argument_encoders;
mod backend;
mod backend_extras;
mod blit_encoder;
mod buffers;
mod chip_pictures;
mod command_order;
mod commands;
mod compute_encoder;
mod constants;
mod descriptor_parts;
mod device;
mod device_answers;
mod device_async;
mod draws_from_buffers;
mod events;
mod flat_pictures;
mod fourth;
mod function_constants;
mod gles_backend;
mod gles_blit;
mod gles_compile_pool;
mod gles_compute;
mod gles_context;
mod gles_corners;
mod gles_depth_resolve;
mod gles_draw;
mod gles_draw_layers;
mod gles_framebuffers;
mod gles_groups;
mod gles_held;
mod gles_images;
mod gles_indexed_draw;
mod gles_joined_depth;
mod gles_present;
mod gles_readback;
mod gles_repack;
mod gles_samplers;
mod gles_setup;
mod gles_shaders;
mod gles_state;
mod gles_symbols;
mod gles_textures;
mod gles_uniforms;
mod gles_values;
mod gles_varyings;
mod gles_views;
mod gles_visibility;
mod handlers;
mod indirect_commands;
mod lamp_pictures;
pub(crate) mod layer_frames;
mod layer_pool;
mod libraries;
mod linear_textures;
mod mesh_kit;
mod metal_layer;
mod metal_view;
mod metal_view_pass;
mod newer;
mod pass_descriptors;
mod pass_samples;
mod picture_passes;
mod pipeline_descriptors;
mod pipelines;
mod reflection;
mod render_bindings;
mod render_encoder;
mod samplers_sync;
mod solid_custom;
mod solid_meshes;
mod solid_modifiers;
mod solid_shaders;
mod stage_input;
mod surface_textures;
mod surface_writes;
mod tessellation;
mod texture_descriptor;
mod texture_files;
mod texture_loader;
mod texture_views;
mod textures;
mod transfer_layout;
mod view_frames;
mod vulkan_backend;
mod vulkan_bindings;
mod vulkan_blit;
mod vulkan_buffers;
mod vulkan_compute;
mod vulkan_draws;
mod vulkan_formats;
mod vulkan_frame;
mod vulkan_helper_words;
mod vulkan_helpers;
mod vulkan_joined;
mod vulkan_origins;
mod vulkan_passes;
mod vulkan_patches;
mod vulkan_picture_shaders;
mod vulkan_pipelines;
mod vulkan_present;
mod vulkan_present_android;
mod vulkan_queries;
mod vulkan_read_draws;
mod vulkan_readback;
mod vulkan_render;
mod vulkan_samplers;
mod vulkan_spirv;
mod vulkan_states;
mod vulkan_texels;
mod vulkan_textures;
mod vulkan_tiles;
mod vulkan_transfer;
mod vulkan_widening;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods, register_empty_protocol};
use crate::apple::shared::{counted, properties, type_ids};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

pub(crate) use backend::replay_last_frame;
pub(crate) use chip_pictures::{
    copy_as, copy_of, owns_window_frames, show_waiting_frames, shown_frame, ChipPicture, Manner, Targets,
};
pub(crate) use constants::pixel_format_info;
pub(crate) use device::system_default_device;
pub(crate) use gles_samplers::written_level_bounds;
pub(crate) use layer_frames::HeldLayerFrame;
pub(crate) use libraries::function_from_library;
pub(crate) use metal_layer::{notify_surface_available, notify_surface_lost, wake_layer_waiters};

/// Runs `work` on the CPU once the GPU work of `command_buffer` has run.
pub(crate) fn run_after_commands(command_buffer: Id, work: impl FnOnce() + Send + 'static) {
    commands::add_after_run(command_buffer, Box::new(move |_, _| work()));
}
/// Records `work` for the processor at this place of `command_buffer`.
///
/// `reads` and `writes` are the `MTLBuffer`s it uses through `read_buffer_bytes` and `write_buffer_bytes`,
/// and `held` whatever else has to live until it has run.
pub(crate) fn record_processor_step(
    command_buffer: Id,
    reads: &[Id],
    writes: &[Id],
    held: &[Id],
    work: impl Fn() + Send + Sync + 'static,
) {
    let command_buffer = plain_command_buffer(command_buffer);
    for &resource in reads.iter().chain(writes).chain(held) {
        commands::hold_resource(command_buffer, resource);
    }
    let mut sync_in: Vec<Id> = reads.to_vec();
    sync_in.extend_from_slice(writes);
    let step = backend::ProcessorStep(std::sync::Arc::new(work));
    let command = backend::RecordedCommand::Processor(step);
    commands::append_recorded_command(command_buffer, command, sync_in, writes.to_vec());
}

/// The `MTLCommandBuffer` behind what a game may hand in: itself, a Metal 4 buffer's, or a wrapper's.
pub(crate) fn plain_command_buffer(command_buffer: Id) -> Id {
    if command_buffer == 0 {
        return 0;
    }
    for wrapper in ["MTL4CommandBuffer", "MPSCommandBuffer"] {
        let class = runtime::class_named(wrapper);
        if class != 0 && runtime::is_kind_of(command_buffer, class) {
            let inner = properties::property_get(command_buffer, "inner").unwrap_or(0) as Id;
            return plain_command_buffer(inner);
        }
    }
    command_buffer
}

/// Copies what the chip holds of an `MTLBuffer` from `offset` on into `output`.
pub(crate) fn read_buffer_bytes(buffer: Id, offset: usize, output: &mut [u8]) {
    let Some((handle, length)) = buffers::buffer_info(buffer) else {
        return;
    };
    let count = output.len().min(length.saturating_sub(offset));
    backend::backend().read_buffer(handle, offset, &mut output[..count]);
}

/// Writes `bytes` into what the chip holds of an `MTLBuffer`, from `offset` on.
pub(crate) fn write_buffer_bytes(buffer: Id, offset: usize, bytes: &[u8]) {
    let Some((handle, length)) = buffers::buffer_info(buffer) else {
        return;
    };
    let count = bytes.len().min(length.saturating_sub(offset));
    backend::backend().update_buffer(handle, offset, &bytes[..count]);
}

pub(crate) use flat_pictures::{draw_passes, Cut, Filling, FlatPass, FlatPiece, FlatShader, Mixing};
pub(crate) use lamp_pictures::{Caster, LampView, MOST_LAMPS};
pub(crate) use picture_passes::{begin_pass, draw_chip_picture, draw_picture, end_pass};
pub(crate) use render_encoder::pass_size;
pub(crate) use solid_custom::{
    make_target_picture, program_pipeline, run_quad_pass, CustomDraw, TextureSource, MODIFIER_ARGS_SLOT,
};
pub(crate) use solid_meshes::{
    draw_solid, Covering, Layers, MeshBuffers, Shape, SolidDraw, SolidFrame, SolidMixing, Unseen, CORNER_NUMBERS,
};
pub(crate) use solid_modifiers::ShaderModifiers;
pub(crate) use solid_shaders::MOST_LIGHTS;
pub(crate) use surface_textures::{flush_surface, flush_surface_plane};
pub(crate) use textures::{
    create_texture_for_surface, create_texture_with_spec, read_texture_region, texture_handle_and_type,
    upload_texture_region,
};
pub(crate) use view_frames::{forget_view, owned_picture, present_view, ViewFrame};

const METAL_INSTANCE_SIZE: usize = 8;

/// Unsigned integer property type (`NSUInteger`) recognized unambiguously by `build/method_types.rs`.
pub(super) type MetalUnsigned = usize;

/// Defines a `usize` Objective-C getter/setter pair stored in the shared property table.
macro_rules! define_usize_property {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        extern "C" fn $get(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
        ) -> $crate::apple::graphics::metal::MetalUnsigned {
            $crate::apple::shared::properties::property_get(this, $key).unwrap_or($default as u64) as usize
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $crate::apple::graphics::metal::MetalUnsigned,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, value as u64);
        }
    };
}

/// Defines a `u32` Objective-C getter/setter pair stored in the shared property table.
macro_rules! define_u32_property {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> u32 {
            $crate::apple::shared::properties::property_get(this, $key).unwrap_or(u64::from($default as u32)) as u32
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: u32,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, u64::from(value));
        }
    };
}

pub(super) use define_u32_property;
pub(super) use define_usize_property;

/// Apple's `MTLSize` ABI layout (3 pointer-sized unsigned dimensions).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MetalSize {
    pub width: usize,
    pub height: usize,
    pub depth: usize,
}

/// Apple's `MTLOrigin` ABI layout (3 pointer-sized unsigned coordinates).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MetalOrigin {
    pub x: usize,
    pub y: usize,
    pub z: usize,
}

/// Apple's `MTLRegion` ABI layout (`origin` + `size`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MetalRegion {
    pub origin: MetalOrigin,
    pub size: MetalSize,
}

/// Apple's `MTLClearColor` ABI layout (4 `f64` channels in floating-point registers).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MetalClearColor {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

impl Default for MetalClearColor {
    fn default() -> Self {
        Self {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
            alpha: 1.0,
        }
    }
}

/// Apple's `MTLViewport` ABI layout (6 `f64` fields).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MetalViewport {
    pub origin_x: f64,
    pub origin_y: f64,
    pub width: f64,
    pub height: f64,
    pub znear: f64,
    pub zfar: f64,
}

/// Apple's `MTLScissorRect` ABI layout (4 pointer-sized unsigned fields).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MetalScissorRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Apple's `NSRange` ABI layout (`location` + `length`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MetalRange {
    pub location: usize,
    pub length: usize,
}

/// Apple's `MTLSizeAndAlign` ABI layout (2 pointer-sized unsigned fields).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MetalSizeAndAlign {
    pub size: usize,
    pub align: usize,
}

/// Builds a 2D `TextureSpec` for external modules such as `CVMetalTextureCache`.
pub(crate) fn texture_spec_2d(pixel_format: usize, width: usize, height: usize) -> backend::TextureSpec {
    backend::TextureSpec {
        texture_type: constants::TEXTURE_TYPE_TWO_DIMENSIONAL,
        pixel_format,
        width,
        height,
        usage: constants::TEXTURE_USAGE_SHADER_READ | constants::TEXTURE_USAGE_RENDER_TARGET,
        ..backend::TextureSpec::default()
    }
}

/// Registers Metal C entry points, error constants, protocols, classes, `CAMetalLayer`, and `MTKView`.
pub fn register(registry: &mut Registry) {
    constants::register_constants(registry);
    register_protocols();
    device::register(registry);
    buffers::register();
    texture_descriptor::register();
    textures::register();
    device_answers::register();
    texture_loader::register();
    samplers_sync::register();
    events::register();
    pipeline_descriptors::register();
    pass_descriptors::register();
    function_constants::register();
    libraries::register();
    argument_encoders::register();
    indirect_commands::register();
    pipelines::register();
    reflection::register();
    commands::register();
    render_encoder::register();
    blit_encoder::register();
    compute_encoder::register();
    metal_layer::register();
    metal_view::register();
    mesh_kit::register(registry);
    newer::register(registry);
    fourth::register();
}

/// Registers standard Metal Objective-C protocols so `conformsToProtocol:` succeeds.
fn register_protocols() {
    for name in [
        "MTLDevice",
        "MTLResource",
        "MTLBuffer",
        "MTLTexture",
        "MTLSamplerState",
        "MTLHeap",
        "MTLFence",
        "MTLEvent",
        "MTLSharedEvent",
        "MTLLibrary",
        "MTLFunction",
        "MTLRenderPipelineState",
        "MTLComputePipelineState",
        "MTLDepthStencilState",
        "MTLCommandQueue",
        "MTLCommandBuffer",
        "MTLCommandEncoder",
        "MTLRenderCommandEncoder",
        "MTLBlitCommandEncoder",
        "MTLComputeCommandEncoder",
        "MTLArgumentEncoder",
        "MTLIndirectCommandBuffer",
        "MTLIndirectRenderCommand",
        "MTLBinding",
        "MTLBufferBinding",
        "MTLDrawable",
        "CAMetalDrawable",
    ] {
        register_empty_protocol(name);
    }
}

/// Defines a reference-counted Metal Objective-C class and attaches the named protocols.
pub(super) fn define_metal_class(name: &str, parent: &str, protocols: &[&str]) -> Class {
    let class = define_class(name, parent, METAL_INSTANCE_SIZE);
    type_ids::bind_counted_class(class);
    methods(class, &[("init", tracked_init as usize)]);
    let protocol_ids: Vec<usize> = protocols
        .iter()
        .map(|&protocol_name| register_empty_protocol(protocol_name))
        .collect();
    if !protocol_ids.is_empty() {
        runtime::add_protocols(class, &protocol_ids);
    }
    class
}

/// Copies stored settings from one object to another; one never set stays that way.
pub(super) fn copy_properties(from: Id, to: Id, names: &[&'static str]) {
    for &name in names {
        if let Some(value) = properties::property_get(from, name) {
            properties::property_set(to, name, value);
        }
    }
}

/// Allocates an instance of a registered Metal class holding one reference.
pub(super) fn alloc_tracked(class_name: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track(object, |_| {});
    object
}

/// Starts reference counting for objects the game builds with `[[Class alloc] init]`.
extern "C" fn tracked_init(this: Id, _: Sel) -> Id {
    if this != 0 && !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    this
}

/// Builds an autoreleased `NSError` with `domain`, `code`, and `NSLocalizedDescriptionKey`.
pub(super) fn make_error(domain: &str, code: isize, description: &str) -> Id {
    let key = string::hand_out("NSLocalizedDescription");
    let value = string::hand_out(description);
    let user_info = counted::autorelease(collections::dictionary_from(&[(key, value)]));
    runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::hand_out(domain), code as usize, user_info],
    )
}

/// Writes an `NSError` into an optional `NSError **` out-parameter.
pub(super) fn write_error(out_error: *mut Id, domain: &str, code: isize, description: &str) {
    if !out_error.is_null() {
        unsafe { *out_error = make_error(domain, code, description) };
    }
}
