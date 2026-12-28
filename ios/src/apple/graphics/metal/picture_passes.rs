//! Puts a finished picture into a Metal pass, over what the pass has drawn so far.
//!
//! Used by `crate::apple::graphics::{sprite_kit, scene_kit}`, whose scenes are drawn by this
//! project's own code and not by Metal, when a game wants them inside its own pass.
//!
//! Uses `super::{backend, chip_pictures, constants, render_encoder, textures}`,
//! `crate::apple::graphics::{drawing, geometry, metal_shaders}`, `crate::apple::shared::counted`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the two shaders, `begin_pass` and `end_pass`, `draw_picture` and
//! `draw_chip_picture`, and the pipeline and sampler all
//! pictures share.
//!
//! The colors go in as they are, also into a target that stores them with gamma: so do Apple's.

use std::sync::OnceLock;

use super::backend::{
    backend, vulkan, ColorAttachmentBlend, DepthStencilSpec, RenderAction, RenderPipelineSpec, SamplerSpec, TextureSpec,
};
use super::chip_pictures::ChipPicture;
use super::constants::{
    BLEND_FACTOR_ONE, BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA, CULL_NONE, PIXEL_FORMAT_RGBA8_UNORM,
    PRIMITIVE_TRIANGLE_STRIP, SAMPLER_FILTER_LINEAR, TEXTURE_TYPE_TWO_DIMENSIONAL,
};
use super::render_encoder::{hold, hold_chip_picture, push_action};
use super::textures::{create_texture_with_spec, texture_info, upload_texture_region};
use super::{MetalOrigin, MetalRegion, MetalScissorRect, MetalSize, MetalViewport};
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::metal_shaders::compile_msl;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const BYTES_PER_PIXEL: usize = 4;
const CORNERS: usize = 4;
/// More than any target is wide or high.
const LARGEST_SIDE: usize = 1 << 20;
const SHADERS: &str = "
#include <metal_stdlib>
using namespace metal;
struct Corner { float4 position [[position]]; float2 spot; };
vertex Corner picture_corner(uint number [[vertex_id]]) {
    float2 spot = float2(number & 1, number >> 1);
    Corner corner;
    corner.position = float4(spot.x * 2.0 - 1.0, 1.0 - spot.y * 2.0, 0.0, 1.0);
    corner.spot = spot;
    return corner;
}
fragment float4 picture_color(Corner corner [[stage_in]], texture2d<float> picture [[texture(0)]],
                              sampler smooth [[sampler(0)]]) {
    return picture.sample(smooth, corner.spot);
}
";

/// An encoder for the pass a descriptor describes.
pub(crate) fn begin_pass(command_buffer: Id, descriptor: Id) -> Id {
    runtime::send(command_buffer, "renderCommandEncoderWithDescriptor:", &[descriptor])
}

pub(crate) fn end_pass(encoder: Id) {
    runtime::send(encoder, "endEncoding", &[]);
}

/// Draws `picture`, whose colors are multiplied by their alpha, over the part `place` of the target.
pub(crate) fn draw_picture(encoder: Id, picture: &Bitmap, place: Rect) {
    let device = runtime::send(encoder, "device", &[]);
    let spec = TextureSpec {
        pixel_format: PIXEL_FORMAT_RGBA8_UNORM,
        width: picture.width,
        height: picture.height,
        ..TextureSpec::default()
    };
    let texture = create_texture_with_spec(device, spec, false);
    let Some((handle, _)) = texture_info(texture) else {
        return;
    };
    let whole = MetalRegion {
        origin: MetalOrigin { x: 0, y: 0, z: 0 },
        size: MetalSize {
            width: picture.width,
            height: picture.height,
            depth: 1,
        },
    };
    debug_assert_eq!(picture.bits_per_pixel, BYTES_PER_PIXEL * 8);
    let row = picture.bytes_per_row;
    upload_texture_region(texture, whole, 0, 0, &picture.data, row, row * picture.height);
    hold(encoder, texture);
    counted::release(texture);
    draw_texture(encoder, handle, place);
}

/// Like `draw_picture`, for a picture already on the chip.
pub(crate) fn draw_chip_picture(encoder: Id, picture: &ChipPicture, place: Rect) {
    // A chip picture is an OpenGL ES texture, which a Vulkan encoder can only be given a copy of.
    if vulkan().is_some() {
        draw_picture(encoder, &picture.bitmap(), place);
        return;
    }
    hold_chip_picture(encoder, picture);
    draw_texture(encoder, picture.handle(), place);
}

fn draw_texture(encoder: Id, handle: u64, place: Rect) {
    let Some(&(pipeline, sampler)) = shared().as_ref() else {
        return;
    };
    let viewport = MetalViewport {
        origin_x: place.origin.x,
        origin_y: place.origin.y,
        width: place.size.width,
        height: place.size.height,
        znear: 0.0,
        zfar: 1.0,
    };
    let everywhere = MetalScissorRect {
        x: 0,
        y: 0,
        width: LARGEST_SIDE,
        height: LARGEST_SIDE,
    };
    let actions = vec![
        RenderAction::SetPipeline(pipeline),
        RenderAction::SetScissor(everywhere),
        RenderAction::SetDepthStencil(DepthStencilSpec::default()),
        RenderAction::SetCullMode(CULL_NONE),
        RenderAction::SetViewport(viewport),
        RenderAction::SetFragmentTexture {
            index: 0,
            handle,
            texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        },
        RenderAction::SetFragmentSampler {
            index: 0,
            handle: sampler,
        },
        RenderAction::DrawPrimitives {
            primitive_type: PRIMITIVE_TRIANGLE_STRIP,
            vertex_start: 0,
            vertex_count: CORNERS,
            instance_count: 1,
            base_instance: 0,
        },
    ];
    push_action(encoder, RenderAction::Group(actions));
}

/// The pipeline and the sampler every picture is drawn with; `None` if they cannot be made.
fn shared() -> &'static Option<(u64, u64)> {
    static SHARED: OnceLock<Option<(u64, u64)>> = OnceLock::new();
    SHARED.get_or_init(|| {
        let made = make_pipeline();
        if let Err(problem) = &made {
            crate::log!("Metal: a scene cannot be drawn into a pass: {problem}");
        }
        let smooth = SamplerSpec {
            min_filter: SAMPLER_FILTER_LINEAR,
            mag_filter: SAMPLER_FILTER_LINEAR,
            ..SamplerSpec::default()
        };
        Some((made.ok()?, backend().create_sampler(&smooth)))
    })
}

fn make_pipeline() -> Result<u64, String> {
    if let Some(vulkan) = vulkan() {
        return vulkan.state().make_picture_pipeline();
    }
    let library = compile_msl(SHADERS, &[])?;
    let function = |name: &str| {
        let known = library.functions.iter().find(|function| function.name == name);
        known.cloned().ok_or(format!("no shader {name}"))
    };
    let over = ColorAttachmentBlend {
        blending_enabled: true,
        source_rgb_factor: BLEND_FACTOR_ONE,
        destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
        source_alpha_factor: BLEND_FACTOR_ONE,
        destination_alpha_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
        ..ColorAttachmentBlend::default()
    };
    backend().create_render_pipeline(&RenderPipelineSpec {
        vertex_function: function("picture_corner")?,
        fragment_function: Some(function("picture_color")?),
        vertex_attributes: Vec::new(),
        vertex_layouts: Vec::new(),
        color_attachments: vec![over],
        alpha_to_coverage: false,
        rasterization_enabled: true,
        extras: Default::default(),
    })
}
