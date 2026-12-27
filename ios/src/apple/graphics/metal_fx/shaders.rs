//! MetalFX upscaling and frame-interpolation shaders written in Metal Shading Language (MSL).
//!
//! Used by `super` to compile real edge-aware spatial upscaling, jitter-aware temporal reprojection/accumulation,
//! temporal denoising, and motion-compensated frame interpolation pipelines on the app's `MTLDevice`. Uses
//! `crate::apple::core_data::string`, `crate::apple::graphics::metal::buffers`, `crate::apple::shared::counted`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: uniform ABI structs, MSL shader sources, pipeline cache, and
//! `encode_fullscreen_effect` to dispatch a shader pass into an `MTLTexture`.

use std::sync::Mutex;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use rustc_hash::FxHashMap;

/// Uniform parameters passed to the spatial upscaler shader.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SpatialUniforms {
    pub input_scale: [f32; 2],
    pub texel_size: [f32; 2],
    pub sharpness: f32,
    pub color_mode: i32,
    pub padding: [f32; 2],
}

/// Uniform parameters passed to the temporal, denoised, and frame-interpolation shaders.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct TemporalUniforms {
    pub input_scale: [f32; 2],
    pub texel_size: [f32; 2],
    pub jitter_offset: [f32; 2],
    pub motion_scale: [f32; 2],
    pub blend_factor: f32,
    pub denoise_strength: f32,
    pub pre_exposure: f32,
    pub reset_history: i32,
    pub has_normals: i32,
    pub has_depth: i32,
    pub depth_reversed: i32,
    pub has_reactive: i32,
    pub has_exposure: i32,
    pub has_interface: i32,
    pub interface_composited: i32,
    pub padding: i32,
}

/// Spatial upscaler of our own: a 4x4 windowed-sinc filter turned along the nearest edge.
///
/// The gradients around the four nearest source pixels give the edge's direction and how clear it is.
/// The filter is stretched along the edge and narrowed across it, and the result is kept between the
/// four nearest pixels so it cannot ring.
const SPATIAL_MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct SpatialUniforms {
    float2 input_scale;
    float2 texel_size;
    float sharpness;
    int color_mode;
    float2 padding;
};

struct QuadVertex {
    float4 position [[position]];
    float2 uv;
};

vertex QuadVertex metalfx_quad_vertex(uint vertex_id [[vertex_id]]) {
    float2 pos = float2((vertex_id == 1) ? 3.0 : -1.0, (vertex_id == 2) ? 3.0 : -1.0);
    QuadVertex out;
    out.position = float4(pos, 0.0, 1.0);
    out.uv = float2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    return out;
}

fragment float4 metalfx_spatial_fragment(
    QuadVertex in [[stage_in]],
    texture2d<float> color_tex [[texture(0)]],
    sampler linear_sampler [[sampler(0)]],
    constant SpatialUniforms& params [[buffer(0)]]
) {
    float2 step = params.texel_size;
    float2 place = in.uv * params.input_scale / step - 0.5;
    float2 base = floor(place);
    float2 part = place - base;
    float3 luma = float3(0.299, 0.587, 0.114);

    float across_squares = 0.0;
    float down_squares = 0.0;
    float mixed = 0.0;
    for (int j = 0; j < 2; j++) {
        for (int i = 0; i < 2; i++) {
            float2 at = (base + float2(float(i), float(j)) + 0.5) * step;
            float gx = dot(color_tex.sample(linear_sampler, at + float2(step.x, 0.0)).rgb
                - color_tex.sample(linear_sampler, at - float2(step.x, 0.0)).rgb, luma);
            float gy = dot(color_tex.sample(linear_sampler, at + float2(0.0, step.y)).rgb
                - color_tex.sample(linear_sampler, at - float2(0.0, step.y)).rgb, luma);
            float share = (i == 0 ? 1.0 - part.x : part.x) * (j == 0 ? 1.0 - part.y : part.y);
            across_squares += gx * gx * share;
            down_squares += gy * gy * share;
            mixed += gx * gy * share;
        }
    }
    float total = across_squares + down_squares;
    float difference = across_squares - down_squares;
    float clear = sqrt(difference * difference + 4.0 * mixed * mixed) / (total + 0.00001);
    clear = clear * clamp(total * 32.0, 0.0, 1.0);
    float angle = total > 0.00001 ? 0.5 * atan2(2.0 * mixed, difference) : 0.0;
    float2 normal = float2(cos(angle), sin(angle));
    float2 along = float2(-normal.y, normal.x);
    float narrow = 1.0 + 0.4 * clear;
    float wide = 1.0 - 0.45 * clear;

    float4 sum = float4(0.0);
    float weights = 0.0;
    float4 low = float4(1000000.0);
    float4 high = float4(-1000000.0);
    for (int j = -1; j < 3; j++) {
        for (int i = -1; i < 3; i++) {
            float2 offset = float2(float(i), float(j));
            float4 color = color_tex.sample(linear_sampler, (base + offset + 0.5) * step);
            if (params.color_mode == 2) {
                color.rgb = color.rgb / (1.0 + max(max(color.r, color.g), color.b));
            }
            if (i >= 0 && i < 2 && j >= 0 && j < 2) {
                low = min(low, color);
                high = max(high, color);
            }
            float2 away = offset - part;
            float2 turned = float2(dot(away, normal) * narrow, dot(away, along) * wide);
            float radius = length(turned);
            float weight = 0.0;
            if (radius < 0.0001) {
                weight = 1.0;
            } else if (radius < 2.0) {
                float angle_here = 3.14159265 * radius;
                weight = 2.0 * sin(angle_here) * sin(angle_here * 0.5) / (angle_here * angle_here);
            }
            sum += color * weight;
            weights += weight;
        }
    }
    float4 result = clamp(sum / max(weights, 0.0001), low, high);
    if (params.color_mode == 2) {
        result.rgb = result.rgb / max(1.0 - max(max(result.r, result.g), result.b), 0.0001);
    }
    return result;
}
"#;

/// Jitter-aware temporal reprojection + neighborhood-clamped history blend (+ optional bilateral denoise).
///
/// The motion is that of the closest surface around the pixel, so the edges of near things keep their own.
/// The reactive mask takes weight from the history. Colors are compared after the exposure and a
/// reversible squeeze into 0 to 1, so single bright pixels do not flicker.
const TEMPORAL_MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct TemporalUniforms {
    float2 input_scale;
    float2 texel_size;
    float2 jitter_offset;
    float2 motion_scale;
    float blend_factor;
    float denoise_strength;
    float pre_exposure;
    int reset_history;
    int has_normals;
    int has_depth;
    int depth_reversed;
    int has_reactive;
    int has_exposure;
    int has_interface;
    int interface_composited;
    int padding;
};

struct QuadVertex {
    float4 position [[position]];
    float2 uv;
};

vertex QuadVertex metalfx_quad_vertex(uint vertex_id [[vertex_id]]) {
    float2 pos = float2((vertex_id == 1) ? 3.0 : -1.0, (vertex_id == 2) ? 3.0 : -1.0);
    QuadVertex out;
    out.position = float4(pos, 0.0, 1.0);
    out.uv = float2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    return out;
}

float3 squeeze(float3 color, float exposure) {
    float3 lit = color * exposure;
    return lit / (1.0 + max(max(max(lit.r, lit.g), lit.b), 0.0));
}

float3 stretch(float3 color, float exposure) {
    float brightest = max(max(max(color.r, color.g), color.b), 0.0);
    return color / max(1.0 - brightest, 0.0001) / max(exposure, 0.0001);
}

fragment float4 metalfx_temporal_fragment(
    QuadVertex in [[stage_in]],
    texture2d<float> color_tex [[texture(0)]],
    texture2d<float> history_tex [[texture(1)]],
    texture2d<float> motion_tex [[texture(2)]],
    texture2d<float> normal_tex [[texture(3)]],
    depth2d<float> depth_tex [[texture(4)]],
    texture2d<float> reactive_tex [[texture(5)]],
    texture2d<float> exposure_tex [[texture(6)]],
    sampler linear_sampler [[sampler(0)]],
    sampler nearest_sampler [[sampler(1)]],
    constant TemporalUniforms& params [[buffer(0)]]
) {
    float2 sample_uv = clamp(in.uv * params.input_scale + params.jitter_offset * params.texel_size, 0.0, 1.0);
    float2 step = params.texel_size;
    float4 current = color_tex.sample(linear_sampler, sample_uv);
    float3 north = color_tex.sample(linear_sampler, sample_uv + float2(0.0, -step.y)).rgb;
    float3 south = color_tex.sample(linear_sampler, sample_uv + float2(0.0, step.y)).rgb;
    float3 west = color_tex.sample(linear_sampler, sample_uv + float2(-step.x, 0.0)).rgb;
    float3 east = color_tex.sample(linear_sampler, sample_uv + float2(step.x, 0.0)).rgb;

    float3 current_rgb = current.rgb;
    if (params.denoise_strength > 0.001) {
        // A blur that weighs neighbors by how alike their color and surface direction are.
        float3 normal = normal_tex.sample(linear_sampler, sample_uv).rgb;
        float3 sum = float3(0.0);
        float weights = 0.0;
        for (int j = -2; j < 3; j++) {
            for (int i = -2; i < 3; i++) {
                float2 at = sample_uv + float2(float(i), float(j)) * step;
                float3 color = color_tex.sample(linear_sampler, at).rgb;
                float3 away = color - current.rgb;
                float weight = exp(-float(i * i + j * j) * 0.25 - dot(away, away) * 8.0);
                if (params.has_normals != 0) {
                    float3 other = normal_tex.sample(linear_sampler, at).rgb;
                    float3 turn = other - normal;
                    weight *= exp(-dot(turn, turn) * 16.0);
                }
                sum += color * weight;
                weights += weight;
            }
        }
        current_rgb = mix(current_rgb, sum / max(weights, 0.0001), clamp(params.denoise_strength, 0.0, 1.0));
    }

    if (params.reset_history != 0) {
        return float4(current_rgb, current.a);
    }

    float2 motion_uv = in.uv * params.input_scale;
    if (params.has_depth != 0) {
        float closest = depth_tex.sample(nearest_sampler, motion_uv);
        float2 chosen = motion_uv;
        for (int j = -1; j < 2; j++) {
            for (int i = -1; i < 2; i++) {
                float2 at = motion_uv + float2(float(i), float(j)) * step;
                float depth = depth_tex.sample(nearest_sampler, at);
                bool closer = params.depth_reversed != 0 ? depth > closest : depth < closest;
                if (closer) {
                    closest = depth;
                    chosen = at;
                }
            }
        }
        motion_uv = chosen;
    }
    float2 motion = motion_tex.sample(linear_sampler, motion_uv).rg * params.motion_scale;
    float2 prev_uv = in.uv + motion;
    if (prev_uv.x < 0.0 || prev_uv.x > 1.0 || prev_uv.y < 0.0 || prev_uv.y > 1.0) {
        return float4(current_rgb, current.a);
    }

    float given = 1.0;
    if (params.has_exposure != 0) {
        given = exposure_tex.sample(nearest_sampler, float2(0.5, 0.5)).r;
    }
    float exposure = given / max(params.pre_exposure, 0.0001);
    float3 present = squeeze(current_rgb, exposure);
    float3 up = squeeze(north, exposure);
    float3 down = squeeze(south, exposure);
    float3 left = squeeze(west, exposure);
    float3 right = squeeze(east, exposure);
    float3 low = min(present, min(min(up, down), min(left, right)));
    float3 high = max(present, max(max(up, down), max(left, right)));
    float3 earlier = squeeze(history_tex.sample(linear_sampler, prev_uv).rgb, exposure);
    float3 history = clamp(earlier, low, high);
    float blend = clamp(params.blend_factor, 0.05, 1.0);
    if (params.has_reactive != 0) {
        float reactive = clamp(reactive_tex.sample(nearest_sampler, sample_uv).r, 0.0, 1.0);
        blend = mix(blend, 1.0, reactive);
    }
    float3 blended = mix(history, present, blend);
    return float4(stretch(blended, exposure), current.a);
}
"#;

/// Motion-compensated frame interpolation between previous and current color frames.
///
/// The interface texture is laid over the result. When the frames already hold the interface, its places
/// are taken from the current frame instead, so they stand still.
const INTERPOLATE_MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct TemporalUniforms {
    float2 input_scale;
    float2 texel_size;
    float2 jitter_offset;
    float2 motion_scale;
    float blend_factor;
    float denoise_strength;
    float pre_exposure;
    int reset_history;
    int has_normals;
    int has_depth;
    int depth_reversed;
    int has_reactive;
    int has_exposure;
    int has_interface;
    int interface_composited;
    int padding;
};

struct QuadVertex {
    float4 position [[position]];
    float2 uv;
};

vertex QuadVertex metalfx_quad_vertex(uint vertex_id [[vertex_id]]) {
    float2 pos = float2((vertex_id == 1) ? 3.0 : -1.0, (vertex_id == 2) ? 3.0 : -1.0);
    QuadVertex out;
    out.position = float4(pos, 0.0, 1.0);
    out.uv = float2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    return out;
}

fragment float4 metalfx_interpolate_fragment(
    QuadVertex in [[stage_in]],
    texture2d<float> curr_tex [[texture(0)]],
    texture2d<float> prev_tex [[texture(1)]],
    texture2d<float> motion_tex [[texture(2)]],
    texture2d<float> interface_tex [[texture(3)]],
    sampler linear_sampler [[sampler(0)]],
    constant TemporalUniforms& params [[buffer(0)]]
) {
    float2 motion = motion_tex.sample(linear_sampler, in.uv * params.input_scale).rg * params.motion_scale;
    float fraction = clamp(params.blend_factor, 0.0, 1.0);
    float2 prev_uv = clamp((in.uv + motion * (1.0 - fraction)) * params.input_scale, 0.0, 1.0);
    float2 curr_uv = clamp((in.uv - motion * fraction) * params.input_scale, 0.0, 1.0);
    float4 prev_color = prev_tex.sample(linear_sampler, prev_uv);
    float4 curr_color = curr_tex.sample(linear_sampler, curr_uv);
    float4 between = mix(prev_color, curr_color, fraction);
    if (params.has_interface == 0) {
        return between;
    }
    // The interface has its color multiplied by its alpha, and does not move with the scene.
    float4 above = interface_tex.sample(linear_sampler, in.uv);
    float cover = clamp(above.a, 0.0, 1.0);
    if (params.interface_composited != 0) {
        float4 still = curr_tex.sample(linear_sampler, in.uv * params.input_scale);
        return mix(between, still, cover);
    }
    return float4(between.rgb * (1.0 - cover) + above.rgb, between.a * (1.0 - cover) + cover);
}
"#;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum EffectKind {
    Spatial,
    Temporal,
    Interpolate,
}

/// A pipeline with its linear and its nearest sampler.
type Pipeline = (Id, Id, Id);

static PIPELINES: Mutex<Option<FxHashMap<(Id, usize, EffectKind), Pipeline>>> = Mutex::new(None);

/// A sampler that stops at the edges; `filter` is `MTLSamplerMinMagFilter`.
fn make_sampler(device: Id, filter: usize) -> Id {
    let descriptor = runtime::send(
        runtime::send(runtime::class_named("MTLSamplerDescriptor"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(descriptor, "setMinFilter:", &[filter]);
    runtime::send(descriptor, "setMagFilter:", &[filter]);
    runtime::send(descriptor, "setSAddressMode:", &[0]);
    runtime::send(descriptor, "setTAddressMode:", &[0]);
    let sampler = runtime::send(device, "newSamplerStateWithDescriptor:", &[descriptor]);
    counted::release(descriptor);
    sampler
}

/// Compiles (or fetches cached) the pipeline and samplers for `(device, pixel_format, kind)`.
fn pipeline_and_samplers(device: Id, pixel_format: usize, kind: EffectKind) -> Option<Pipeline> {
    let key = (device, pixel_format, kind);
    {
        let guard = PIPELINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(&cached) = guard.as_ref().and_then(|map| map.get(&key)) {
            return Some(cached);
        }
    }
    let (source, fragment_name) = match kind {
        EffectKind::Spatial => (SPATIAL_MSL, "metalfx_spatial_fragment"),
        EffectKind::Temporal => (TEMPORAL_MSL, "metalfx_temporal_fragment"),
        EffectKind::Interpolate => (INTERPOLATE_MSL, "metalfx_interpolate_fragment"),
    };
    let source_text = string::make(source);
    let mut error = 0usize;
    let library = runtime::send(
        device,
        "newLibraryWithSource:options:error:",
        &[source_text, 0, (&mut error as *mut Id) as usize],
    );
    counted::release(source_text);
    if library == 0 {
        return None;
    }
    let vertex_name = string::make("metalfx_quad_vertex");
    let frag_name = string::make(fragment_name);
    let vertex_function = runtime::send(library, "newFunctionWithName:", &[vertex_name]);
    let fragment_function = runtime::send(library, "newFunctionWithName:", &[frag_name]);
    counted::release(vertex_name);
    counted::release(frag_name);
    counted::release(library);
    if vertex_function == 0 || fragment_function == 0 {
        if vertex_function != 0 {
            counted::release(vertex_function);
        }
        if fragment_function != 0 {
            counted::release(fragment_function);
        }
        return None;
    }
    let descriptor = runtime::send(
        runtime::send(runtime::class_named("MTLRenderPipelineDescriptor"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(descriptor, "setVertexFunction:", &[vertex_function]);
    runtime::send(descriptor, "setFragmentFunction:", &[fragment_function]);
    let attachments = runtime::send(descriptor, "colorAttachments", &[]);
    let first = runtime::send(attachments, "objectAtIndexedSubscript:", &[0]);
    runtime::send(first, "setPixelFormat:", &[pixel_format]);
    let pipeline = runtime::send(
        device,
        "newRenderPipelineStateWithDescriptor:error:",
        &[descriptor, (&mut error as *mut Id) as usize],
    );
    counted::release(descriptor);
    counted::release(vertex_function);
    counted::release(fragment_function);
    if pipeline == 0 {
        return None;
    }

    let linear = make_sampler(device, 1);
    let nearest = make_sampler(device, 0);
    if linear == 0 || nearest == 0 {
        for made in [linear, nearest, pipeline] {
            if made != 0 {
                counted::release(made);
            }
        }
        return None;
    }

    PIPELINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .insert(key, (pipeline, linear, nearest));
    Some((pipeline, linear, nearest))
}

/// Encodes a fullscreen MetalFX shader pass into `output_texture` on `command_buffer`.
pub(super) fn encode_fullscreen_effect(
    command_buffer: Id,
    device: Id,
    kind: EffectKind,
    textures: &[Id],
    output_texture: Id,
    uniform_bytes: &[u8],
) -> bool {
    if command_buffer == 0 || device == 0 || output_texture == 0 {
        return false;
    }
    let pixel_format = runtime::send(output_texture, "pixelFormat", &[]);
    let Some((pipeline, linear, nearest)) = pipeline_and_samplers(device, pixel_format, kind) else {
        return false;
    };
    let pass = runtime::send(
        runtime::class_named("MTLRenderPassDescriptor"),
        "renderPassDescriptor",
        &[],
    );
    let attachments = runtime::send(pass, "colorAttachments", &[]);
    let color0 = runtime::send(attachments, "objectAtIndexedSubscript:", &[0]);
    runtime::send(color0, "setTexture:", &[output_texture]);
    runtime::send(color0, "setLoadAction:", &[0]);
    runtime::send(color0, "setStoreAction:", &[1]);

    let encoder = runtime::send(command_buffer, "renderCommandEncoderWithDescriptor:", &[pass]);
    if encoder == 0 {
        return false;
    }
    runtime::send(encoder, "setRenderPipelineState:", &[pipeline]);
    runtime::send(encoder, "setFragmentSamplerState:atIndex:", &[linear, 0]);
    runtime::send(encoder, "setFragmentSamplerState:atIndex:", &[nearest, 1]);
    for (slot, &texture) in textures.iter().enumerate() {
        if texture != 0 {
            runtime::send(encoder, "setFragmentTexture:atIndex:", &[texture, slot]);
        }
    }
    runtime::send(
        encoder,
        "setFragmentBytes:length:atIndex:",
        &[uniform_bytes.as_ptr() as usize, uniform_bytes.len(), 0],
    );
    // MTLPrimitiveTypeTriangle = 3, 3 vertices for fullscreen triangle.
    runtime::send(encoder, "drawPrimitives:vertexStart:vertexCount:", &[3, 0, 3]);
    runtime::send(encoder, "endEncoding", &[]);
    true
}

/// Whether the effect's shader and pipeline build on this device, for 8-bit color.
pub(super) fn builds(device: Id, kind: EffectKind) -> bool {
    device != 0 && pipeline_and_samplers(device, 80, kind).is_some()
}
