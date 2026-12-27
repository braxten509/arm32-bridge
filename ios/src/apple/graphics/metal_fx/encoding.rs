//! `encodeToCommandBuffer:` of the four MetalFX effects.
//!
//! Used by `super::register`. Uses `super::shaders` and `graphics::metal`.
//!
//! A temporal scaler keeps the picture it made last, and each effect reads its settings off the object
//! when it is encoded.
//!
//! Main parts, in order: what a scaler keeps, the helpers, then the spatial, temporal and interpolating
//! effects.

use super::shaders::{encode_fullscreen_effect, EffectKind, SpatialUniforms, TemporalUniforms};
use crate::apple::graphics::metal::{plain_command_buffer, upload_texture_region, MetalOrigin, MetalRegion, MetalSize};
use crate::apple::shared::counted;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLTextureUsageShaderRead`.
const USAGE_READ: usize = 1;
/// Shader read, shader write and render target.
const USAGE_OUTPUT: usize = 1 | 2 | 4;

/// What a scaler keeps between frames.
#[derive(Clone, Copy, Default)]
struct History {
    earlier: Id,
    zeros: Id,
    has_history: bool,
}

static HISTORIES: PerObject<History> = PerObject::new();

/// Lets go of what a finished scaler kept.
pub(super) fn forget(object: Id) {
    if let Some(history) = HISTORIES.forget(object) {
        for texture in [history.earlier, history.zeros] {
            if texture != 0 {
                counted::release(texture);
            }
        }
    }
}

/// A `float` setting, kept as the described classes keep them.
fn read_f32(object: Id, key: &'static str, default: f32) -> f32 {
    property_get(object, key).map_or(default, |bits| f64::from_bits(bits) as f32)
}

fn read_usize(object: Id, key: &'static str, default: usize) -> usize {
    property_get(object, key).map(|value| value as usize).unwrap_or(default)
}

/// A one-pixel texture of zeros, kept for `scaler`: no motion, or no normals.
fn zero_texture(scaler: Id, device: Id) -> Id {
    let kept = HISTORIES.read(scaler, |history| history.zeros).unwrap_or(0);
    if kept != 0 {
        return kept;
    }
    let texture = new_texture(device, 80, 1, 1, USAGE_READ);
    if texture != 0 {
        let pixel = MetalRegion {
            origin: MetalOrigin { x: 0, y: 0, z: 0 },
            size: MetalSize {
                width: 1,
                height: 1,
                depth: 1,
            },
        };
        upload_texture_region(texture, pixel, 0, 0, &[0; 4], 4, 4);
    }
    HISTORIES.with(scaler, |history| history.zeros = texture);
    texture
}

fn new_texture(device: Id, format: usize, width: usize, height: usize, usage: usize) -> Id {
    let descriptor = runtime::send(
        runtime::class_named("MTLTextureDescriptor"),
        "texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
        &[format, width.max(1), height.max(1), 0],
    );
    runtime::send(descriptor, "setUsage:", &[usage]);
    runtime::send(device, "newTextureWithDescriptor:", &[descriptor])
}

/// The scaler's texture for its earlier picture, its texture of zeros, and whether the former holds one.
fn ensure_temporal_textures(scaler: Id, device: Id, width: usize, height: usize, format: usize) -> (Id, Id, bool) {
    let zeros = zero_texture(scaler, device);
    let (mut earlier, has_history) = HISTORIES
        .read(scaler, |history| (history.earlier, history.has_history))
        .unwrap_or((0, false));
    if earlier == 0 {
        earlier = new_texture(device, format, width, height, USAGE_OUTPUT);
        HISTORIES.with(scaler, |history| history.earlier = earlier);
    }
    (earlier, zeros, has_history)
}

fn copy_output_to_history(command_buffer: Id, output_texture: Id, history_texture: Id) {
    let blit = runtime::send(command_buffer, "blitCommandEncoder", &[]);
    if blit != 0 {
        runtime::send(blit, "copyFromTexture:toTexture:", &[output_texture, history_texture]);
        runtime::send(blit, "endEncoding", &[]);
    }
}

pub(super) extern "C" fn encode_spatial(this: Id, _: Sel, raw_buffer: Id) {
    let command_buffer = plain_command_buffer(raw_buffer);
    let device = property_get(this, "device").unwrap_or(0) as Id;
    let color = property_get(this, "colorTexture").unwrap_or(0) as Id;
    let output = property_get(this, "outputTexture").unwrap_or(0) as Id;
    if command_buffer == 0 || color == 0 || output == 0 {
        return;
    }
    let tex_width = runtime::send(color, "width", &[]).max(1);
    let tex_height = runtime::send(color, "height", &[]).max(1);
    let content_w = read_usize(this, "inputContentWidth", 0);
    let content_h = read_usize(this, "inputContentHeight", 0);
    let active_w = if content_w > 0 {
        content_w
    } else {
        read_usize(this, "inputWidth", tex_width)
    };
    let active_h = if content_h > 0 {
        content_h
    } else {
        read_usize(this, "inputHeight", tex_height)
    };
    let uniforms = SpatialUniforms {
        input_scale: [active_w as f32 / tex_width as f32, active_h as f32 / tex_height as f32],
        texel_size: [1.0 / tex_width as f32, 1.0 / tex_height as f32],
        sharpness: 0.45,
        color_mode: read_usize(this, "colorProcessingMode", 0) as i32,
        padding: [0.0, 0.0],
    };
    let bytes = unsafe {
        std::slice::from_raw_parts(
            (&uniforms as *const SpatialUniforms).cast::<u8>(),
            std::mem::size_of::<SpatialUniforms>(),
        )
    };
    let _ = encode_fullscreen_effect(command_buffer, device, EffectKind::Spatial, &[color], output, bytes);
}

fn run_temporal_pass(this: Id, raw_buffer: Id, denoise_strength: f32, reset_key: &'static str) {
    let command_buffer = plain_command_buffer(raw_buffer);
    let device = property_get(this, "device").unwrap_or(0) as Id;
    let color = property_get(this, "colorTexture").unwrap_or(0) as Id;
    let motion = property_get(this, "motionTexture").unwrap_or(0) as Id;
    let output = property_get(this, "outputTexture").unwrap_or(0) as Id;
    if command_buffer == 0 || color == 0 || output == 0 {
        return;
    }
    let normals = property_get(this, "normalTexture").unwrap_or(0) as Id;
    let depth = property_get(this, "depthTexture").unwrap_or(0) as Id;
    let reactive = property_get(this, "reactiveMaskTexture").unwrap_or(0) as Id;
    let exposure = property_get(this, "exposureTexture").unwrap_or(0) as Id;
    let out_w = runtime::send(output, "width", &[]).max(1);
    let out_h = runtime::send(output, "height", &[]).max(1);
    let out_fmt = runtime::send(output, "pixelFormat", &[]);
    let (history_tex, fallback_motion, has_history) = ensure_temporal_textures(this, device, out_w, out_h, out_fmt);
    let reset = property_get(this, reset_key).unwrap_or(0) != 0 || !has_history;

    let tex_w = runtime::send(color, "width", &[]).max(1);
    let tex_h = runtime::send(color, "height", &[]).max(1);
    let content_w = read_usize(this, "inputContentWidth", 0);
    let content_h = read_usize(this, "inputContentHeight", 0);
    let active_w = if content_w > 0 {
        content_w
    } else {
        read_usize(this, "inputWidth", tex_w)
    };
    let active_h = if content_h > 0 {
        content_h
    } else {
        read_usize(this, "inputHeight", tex_h)
    };

    let uniforms = TemporalUniforms {
        input_scale: [active_w as f32 / tex_w as f32, active_h as f32 / tex_h as f32],
        texel_size: [1.0 / tex_w as f32, 1.0 / tex_h as f32],
        jitter_offset: [
            read_f32(this, "jitterOffsetX", 0.0),
            read_f32(this, "jitterOffsetY", 0.0),
        ],
        motion_scale: [
            read_f32(this, "motionVectorScaleX", 1.0) / active_w.max(1) as f32,
            read_f32(this, "motionVectorScaleY", 1.0) / active_h.max(1) as f32,
        ],
        blend_factor: 0.15,
        denoise_strength,
        pre_exposure: read_f32(this, "preExposure", 1.0),
        reset_history: i32::from(reset),
        has_normals: i32::from(normals != 0),
        has_depth: i32::from(depth != 0),
        depth_reversed: i32::from(property_get(this, "isDepthReversed").unwrap_or(0) != 0),
        has_reactive: i32::from(reactive != 0),
        has_exposure: i32::from(exposure != 0),
        has_interface: 0,
        interface_composited: 0,
        padding: 0,
    };
    let bytes = unsafe {
        std::slice::from_raw_parts(
            (&uniforms as *const TemporalUniforms).cast::<u8>(),
            std::mem::size_of::<TemporalUniforms>(),
        )
    };
    // A texture the app did not give is one pixel of zeros, which the shader does not read.
    let given = |texture: Id| if texture != 0 { texture } else { fallback_motion };
    if encode_fullscreen_effect(
        command_buffer,
        device,
        EffectKind::Temporal,
        &[
            color,
            history_tex,
            given(motion),
            given(normals),
            given(depth),
            given(reactive),
            given(exposure),
        ],
        output,
        bytes,
    ) {
        copy_output_to_history(command_buffer, output, history_tex);
        HISTORIES.with(this, |history| history.has_history = true);
    }
}

pub(super) extern "C" fn encode_temporal(this: Id, _: Sel, command_buffer: Id) {
    run_temporal_pass(this, command_buffer, 0.0, "reset");
}

pub(super) extern "C" fn encode_denoised(this: Id, _: Sel, command_buffer: Id) {
    run_temporal_pass(this, command_buffer, 0.35, "shouldResetHistory");
}

/// The frame halfway between the earlier one and this one.
pub(super) extern "C" fn encode_interpolator(this: Id, _: Sel, raw_buffer: Id) {
    let command_buffer = plain_command_buffer(raw_buffer);
    let device = property_get(this, "device").unwrap_or(0) as Id;
    let color = property_get(this, "colorTexture").unwrap_or(0) as Id;
    let earlier = property_get(this, "prevColorTexture").unwrap_or(0) as Id;
    let motion = property_get(this, "motionTexture").unwrap_or(0) as Id;
    let output = property_get(this, "outputTexture").unwrap_or(0) as Id;
    if command_buffer == 0 || color == 0 || output == 0 {
        return;
    }
    let motion_width = if motion != 0 {
        runtime::send(motion, "width", &[])
    } else {
        1
    };
    let motion_height = if motion != 0 {
        runtime::send(motion, "height", &[])
    } else {
        1
    };
    let motion_bound = if motion != 0 {
        motion
    } else {
        zero_texture(this, device)
    };
    let earlier_bound = if earlier != 0 { earlier } else { color };
    let interface = property_get(this, "uiTexture").unwrap_or(0) as Id;
    let interface_bound = if interface != 0 {
        interface
    } else {
        zero_texture(this, device)
    };
    let width = runtime::send(color, "width", &[]).max(1);
    let height = runtime::send(color, "height", &[]).max(1);
    let uniforms = TemporalUniforms {
        input_scale: [1.0, 1.0],
        texel_size: [1.0 / width as f32, 1.0 / height as f32],
        jitter_offset: [0.0, 0.0],
        motion_scale: [
            read_f32(this, "motionVectorScaleX", 1.0) / motion_width.max(1) as f32,
            read_f32(this, "motionVectorScaleY", 1.0) / motion_height.max(1) as f32,
        ],
        blend_factor: 0.5,
        denoise_strength: 0.0,
        pre_exposure: 1.0,
        reset_history: 0,
        has_normals: 0,
        has_depth: 0,
        depth_reversed: 0,
        has_reactive: 0,
        has_exposure: 0,
        has_interface: i32::from(interface != 0),
        interface_composited: i32::from(property_get(this, "isUITextureComposited").unwrap_or(0) != 0),
        padding: 0,
    };
    // SAFETY: the struct is plain numbers, read as the bytes the shader gets.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            (&uniforms as *const TemporalUniforms).cast::<u8>(),
            std::mem::size_of::<TemporalUniforms>(),
        )
    };
    encode_fullscreen_effect(
        command_buffer,
        device,
        EffectKind::Interpolate,
        &[color, earlier_bound, motion_bound, interface_bound],
        output,
        bytes,
    );
}
