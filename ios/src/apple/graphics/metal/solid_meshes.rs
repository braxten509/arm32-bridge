//! Draws lit meshes with depth on the graphics chip.
//!
//! Used by `crate::apple::graphics::scene_kit`. Uses `super::{backend, chip_pictures, constants, solid_shaders}`
//! and `crate::apple::graphics::metal_shaders`.
//!
//! Main parts, in order: `MeshBuffers`, what a draw is made of (`SolidLook`, `SolidDraw`), `SolidFrame` with
//! `draw_solid`, and the pipelines and samplers.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use super::backend::MetalBackend;
use super::backend::{
    own_backend, BoundBuffer, ColorAttachmentBlend, DepthStencilSpec, RecordedCommand, RenderAction,
    RenderAttachmentSpec, RenderPassSpec, RenderPipelineSpec, SamplerSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::chip_pictures::{white_picture, ChipPicture, Targets};
use super::constants::{
    BLEND_FACTOR_DESTINATION_COLOR, BLEND_FACTOR_ONE, BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
    BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR, BLEND_FACTOR_SOURCE_ALPHA, BLEND_FACTOR_ZERO,
    BLEND_OPERATION_REVERSE_SUBTRACT, COMPARE_ALWAYS, COMPARE_LESS_EQUAL, CULL_BACK, CULL_FRONT, CULL_NONE,
    LOAD_ACTION_CLEAR, PRIMITIVE_LINE, PRIMITIVE_POINT, SAMPLER_ADDRESS_CLAMP_TO_EDGE,
    SAMPLER_BORDER_TRANSPARENT_BLACK, SAMPLER_FILTER_LINEAR, SAMPLER_FILTER_NEAREST, SAMPLER_MIP_LINEAR,
    SAMPLER_MIP_NOT_MIPMAPPED, STEP_FUNCTION_PER_VERTEX, STORE_ACTION_DONT_CARE, STORE_ACTION_MULTISAMPLE_RESOLVE,
    STORE_ACTION_STORE, TEXTURE_TYPE_TWO_DIMENSIONAL, WINDING_CLOCKWISE,
};
use super::lamp_pictures::{lamp_pass, numbers_of, pictures_for, readable, LampView};
use super::solid_custom::{bind_custom_resources, modified_pipeline, record_program_draw, CustomDraw};
use super::solid_shaders::{shaders_for, Looks};
use super::MetalClearColor;
use crate::apple::graphics::metal_shaders::{compile_msl, ShaderLibrary, TranslatedFunction};

pub(super) const NUMBER_BYTES: usize = 4;
/// How many numbers a corner's place, direction, two spots in pictures and color take up.
const ATTRIBUTES: [usize; 4] = [3, 3, 4, 4];
pub(crate) const CORNER_NUMBERS: usize = 14;
/// `MTLVertexFormatFloat`, one less than that of two numbers.
pub(super) const ONE_NUMBER: usize = 28;
pub(super) const INDEX_TYPE_UINT32: usize = 1;
pub(super) const PRIMITIVE_TRIANGLE: usize = 3;
const WINDING_COUNTERCLOCKWISE: usize = 1;
/// Where settings may begin in a buffer on every chip.
const SETTINGS_STEP: usize = 256;
/// Buffer places of the shaders.
pub(super) const CORNERS_AT: usize = 0;
const FRAME_AT: usize = 1;
const LOOK_AT: usize = 2;
const LAYERS_AT: usize = 3;
const LAMPS_AT: usize = 4;
/// The picture and sampler of the first layer; the surface's own is before it.
const FIRST_LAYER: usize = 1;

/// Corners and their order, kept on the chip.
pub(crate) struct MeshBuffers {
    pub(super) corners: u64,
    pub(super) corner_bytes: usize,
    pub(super) order: u64,
}

impl MeshBuffers {
    /// `corners` has `CORNER_NUMBERS` for each corner; `None` when there is nothing to draw.
    pub(crate) fn new(corners: &[f32], order: &[u32]) -> Option<Self> {
        if corners.is_empty() || order.is_empty() {
            return None;
        }
        let corner_bytes: Vec<u8> = corners.iter().flat_map(|number| number.to_ne_bytes()).collect();
        let order_bytes: Vec<u8> = order.iter().flat_map(|number| number.to_ne_bytes()).collect();
        Some(Self {
            corners: own_backend().create_buffer(corner_bytes.len(), Some(&corner_bytes)),
            corner_bytes: corner_bytes.len(),
            order: own_backend().create_buffer(order_bytes.len(), Some(&order_bytes)),
        })
    }
}

impl Drop for MeshBuffers {
    fn drop(&mut self) {
        own_backend().destroy_buffer(self.corners);
        own_backend().destroy_buffer(self.order);
    }
}

/// How colors go together with those already there.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum SolidMixing {
    Over,
    /// Like `Over`, but how clear a color is counts twice.
    ClearColor,
    /// Per-channel RGB transparency (`SCNTransparencyModeRGBZero`).
    ChannelAlpha,
    Add,
    Subtract,
    Multiply,
    Screen,
    Replace,
}

/// What an order of corners stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Shape {
    Triangles,
    Lines,
    Points,
}

/// The sides of triangles that are left out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unseen {
    Nothing,
    Backs,
    Fronts,
}

/// A picture on a mesh and how it is read.
#[derive(Clone)]
pub(crate) struct Covering {
    pub(crate) picture: ChipPicture,
    pub(crate) smooth: bool,
    /// The `MTLSamplerAddressMode` across and down.
    pub(crate) beyond: [usize; 2],
}

/// Pictures of the parts of a surface, each at the place its part has in the shaders.
pub(crate) struct Layers {
    /// The numbers of the shaders' `Layers`.
    pub(crate) numbers: Vec<f32>,
    pub(crate) coverings: Vec<Option<Covering>>,
}

pub(crate) struct SolidDraw {
    pub(crate) mesh: Arc<MeshBuffers>,
    pub(crate) shape: Shape,
    pub(crate) part: Range<usize>,
    /// The numbers of the shaders' `Look`.
    pub(crate) look: Vec<f32>,
    pub(crate) covering: Option<Covering>,
    pub(crate) layers: Option<Layers>,
    /// Whether the lamps' shadows fall on it.
    pub(crate) takes_shadows: bool,
    pub(crate) mixing: SolidMixing,
    pub(crate) reads_depth: bool,
    pub(crate) writes_depth: bool,
    pub(crate) unseen: Unseen,
    /// Whether the mesh is turned inside out.
    pub(crate) mirrored: bool,
    /// Whether fully clear places must leave no depth.
    pub(crate) has_holes: bool,
    /// Optional custom `SCNProgram` or shader-modifier pipeline and bindings.
    pub(crate) custom: Option<CustomDraw>,
}

/// One frame of a scene.
pub(crate) struct SolidFrame {
    /// A color multiplied by its alpha.
    pub(crate) background: [f64; 4],
    /// Whether all colors are light, which becomes colors only in the target.
    pub(crate) in_light: bool,
    /// How many samples each pixel's edges are smoothed with; 1 for none.
    pub(crate) samples: usize,
    /// The numbers of the shaders' `Frame`.
    pub(crate) settings: Vec<f32>,
    pub(crate) draws: Vec<SolidDraw>,
    /// The lamps that cast shadows, `MOST_LAMPS` at the most.
    pub(crate) lamps: Vec<LampView>,
}

/// Draws `frame` into `target`; `false` when the chip cannot.
pub(crate) fn draw_solid(frame: &SolidFrame, target: &ChipPicture, targets: &mut Targets) -> bool {
    let seen_as_light = if frame.in_light {
        let Some(seen) = target.in_light() else {
            return false;
        };
        Some(seen)
    } else {
        None
    };
    let target = seen_as_light.as_ref().unwrap_or(target);
    let size = (target.width(), target.height());
    let Some(depth) = targets.take_depth(size, frame.samples) else {
        return false;
    };
    let smoothed = if frame.samples > 1 {
        let Some(smoothed) = targets.take_samples(target, frame.samples) else {
            return false;
        };
        Some(smoothed)
    } else {
        None
    };
    let mut bytes = Vec::new();
    let mut place = |numbers: &[f32]| {
        bytes.resize(bytes.len().next_multiple_of(SETTINGS_STEP), 0);
        let start = bytes.len();
        bytes.extend(numbers.iter().flat_map(|number| number.to_ne_bytes()));
        start
    };
    let settings_at = place(&frame.settings);
    let looks_at: Vec<(usize, Option<usize>)> = frame
        .draws
        .iter()
        .map(|draw| {
            let layers_at = draw.layers.as_ref().map(|layers| place(&layers.numbers));
            (place(&draw.look), layers_at)
        })
        .collect();
    let lamps_at = place(&numbers_of(&frame.lamps));
    let casters_at: Vec<Vec<usize>> = frame
        .lamps
        .iter()
        .map(|lamp| lamp.casters.iter().map(|caster| place(&caster.to_lamp)).collect())
        .collect();
    let Some(lamp_pictures) = pictures_for(&frame.lamps, targets) else {
        return false;
    };
    let buffer = own_backend().create_buffer(bytes.len(), Some(&bytes));
    let shared = (buffer, bytes.len());
    let mut actions = Vec::with_capacity(frame.draws.len() * 8 + 2);
    actions.push(RenderAction::SetVertexBuffer {
        index: FRAME_AT,
        binding: Some(bound(shared, settings_at)),
    });
    actions.push(RenderAction::SetFragmentBuffer {
        index: FRAME_AT,
        binding: Some(bound(shared, settings_at)),
    });
    if !frame.lamps.is_empty() {
        actions.push(RenderAction::SetFragmentBuffer {
            index: LAMPS_AT,
            binding: Some(bound(shared, lamps_at)),
        });
        actions.extend(readable(&lamp_pictures));
    }
    let recorded = frame
        .draws
        .iter()
        .zip(looks_at)
        .try_for_each(|(draw, (look_at, layers_at))| {
            if let (Some(layers), Some(at)) = (&draw.layers, layers_at) {
                record_layers(layers, bound(shared, at), &mut actions)?;
            }
            let lamps = if draw.takes_shadows { frame.lamps.len() } else { 0 };
            record(
                draw,
                lamps,
                bound(shared, look_at),
                bound(shared, look_at),
                &mut actions,
            )
        });
    let done = recorded.and_then(|()| {
        let mut commands = Vec::with_capacity(frame.lamps.len() + 1);
        for ((lamp, picture), places) in frame.lamps.iter().zip(&lamp_pictures).zip(&casters_at) {
            commands.push(lamp_pass(lamp, picture, places, shared)?);
        }
        let pass = pass_of(frame, target, smoothed.as_ref(), &depth);
        commands.push(RecordedCommand::RenderPass { pass, actions });
        own_backend().execute_commands(&commands, &[]).map(|_| ())
    });
    own_backend().destroy_buffer(buffer);
    if let Err(problem) = &done {
        crate::log!("Metal: a 3D scene cannot be drawn: {problem}");
    }
    done.is_ok()
}

pub(super) fn bound((handle, total_length): (u64, usize), offset: usize) -> BoundBuffer {
    BoundBuffer::DeviceBuffer {
        handle,
        offset,
        total_length,
    }
}

fn pass_of(
    frame: &SolidFrame,
    target: &ChipPicture,
    smoothed: Option<&ChipPicture>,
    depth: &ChipPicture,
) -> Box<RenderPassSpec> {
    let [red, green, blue, alpha] = frame.background;
    let drawn = smoothed.unwrap_or(target);
    let color = RenderAttachmentSpec {
        texture_handle: drawn.handle(),
        texture_spec: drawn.spec(),
        resolve_handle: smoothed.map(|_| target.handle()),
        load_action: LOAD_ACTION_CLEAR,
        store_action: if smoothed.is_some() {
            STORE_ACTION_MULTISAMPLE_RESOLVE
        } else {
            STORE_ACTION_STORE
        },
        clear_color: MetalClearColor {
            red,
            green,
            blue,
            alpha,
        },
        ..RenderAttachmentSpec::default()
    };
    let depth = RenderAttachmentSpec {
        texture_handle: depth.handle(),
        texture_spec: depth.spec(),
        load_action: LOAD_ACTION_CLEAR,
        store_action: STORE_ACTION_DONT_CARE,
        clear_depth: 1.0,
        ..RenderAttachmentSpec::default()
    };
    Box::new(RenderPassSpec {
        color_attachments: vec![Some(color)],
        depth_attachment: Some(depth),
        width: target.width(),
        height: target.height(),
        ..RenderPassSpec::default()
    })
}

fn record_layers(layers: &Layers, numbers: BoundBuffer, actions: &mut Vec<RenderAction>) -> Result<(), String> {
    actions.push(RenderAction::SetFragmentBuffer {
        index: LAYERS_AT,
        binding: Some(numbers),
    });
    for (covering, index) in layers.coverings.iter().zip(FIRST_LAYER..) {
        let (picture, sampler) = match covering {
            Some(covering) => (covering.picture.handle(), sampler_of(covering)),
            None => (white()?, plain_sampler()),
        };
        actions.extend([
            RenderAction::SetFragmentTexture {
                index,
                handle: picture,
                texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
            },
            RenderAction::SetFragmentSampler { index, handle: sampler },
        ]);
    }
    Ok(())
}

fn record(
    draw: &SolidDraw,
    lamps: usize,
    look_for_corners: BoundBuffer,
    look_for_colors: BoundBuffer,
    actions: &mut Vec<RenderAction>,
) -> Result<(), String> {
    if let Some(custom) = &draw.custom {
        if let Some(program_pipeline) = custom.program_pipeline {
            return record_program_draw(draw, custom, program_pipeline, actions);
        }
    }
    let (picture, sampler) = match &draw.covering {
        Some(covering) => (covering.picture.handle(), sampler_of(covering)),
        None => (white()?, plain_sampler()),
    };
    let front = if draw.mirrored {
        WINDING_CLOCKWISE
    } else {
        WINDING_COUNTERCLOCKWISE
    };
    let compare = if draw.reads_depth {
        COMPARE_LESS_EQUAL
    } else {
        COMPARE_ALWAYS
    };
    let draw_pass = |mixing: SolidMixing,
                     channel_mask: bool,
                     writes_depth: bool,
                     actions: &mut Vec<RenderAction>|
     -> Result<(), String> {
        let looks = Looks {
            has_holes: draw.has_holes,
            has_layers: draw.layers.is_some(),
            lamps,
            channel_mask,
        };
        let pipeline = match draw
            .custom
            .as_ref()
            .and_then(|custom| custom.modifiers.as_ref())
            .filter(|modifiers| !modifiers.is_empty())
        {
            Some(modifiers) => match modified_pipeline(mixing, looks, modifiers) {
                Ok(handle) => handle,
                Err(error) => {
                    crate::log!("SceneKit: shader modifier compile failed, using standard shader: {error}");
                    pipeline_of(mixing, looks)?
                }
            },
            None => pipeline_of(mixing, looks)?,
        };
        actions.extend([
            RenderAction::SetPipeline(pipeline),
            RenderAction::SetDepthStencil(DepthStencilSpec {
                depth_compare: compare,
                depth_write_enabled: writes_depth,
                ..DepthStencilSpec::default()
            }),
            RenderAction::SetFrontFacing(front),
            RenderAction::SetCullMode(match draw.unseen {
                Unseen::Nothing => CULL_NONE,
                Unseen::Backs => CULL_BACK,
                Unseen::Fronts => CULL_FRONT,
            }),
            RenderAction::SetVertexBuffer {
                index: CORNERS_AT,
                binding: Some(bound((draw.mesh.corners, draw.mesh.corner_bytes), 0)),
            },
            RenderAction::SetVertexBuffer {
                index: LOOK_AT,
                binding: Some(look_for_corners.clone()),
            },
            RenderAction::SetFragmentBuffer {
                index: LOOK_AT,
                binding: Some(look_for_colors.clone()),
            },
            RenderAction::SetFragmentTexture {
                index: 0,
                handle: picture,
                texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
            },
            RenderAction::SetFragmentSampler {
                index: 0,
                handle: sampler,
            },
        ]);
        if let Some(custom) = &draw.custom {
            bind_custom_resources(custom, actions)?;
        }
        actions.push(RenderAction::DrawIndexedPrimitives {
            primitive_type: match draw.shape {
                Shape::Triangles => PRIMITIVE_TRIANGLE,
                Shape::Lines => PRIMITIVE_LINE,
                Shape::Points => PRIMITIVE_POINT,
            },
            index_count: draw.part.len(),
            index_type: INDEX_TYPE_UINT32,
            index_buffer_handle: draw.mesh.order,
            index_buffer_offset: draw.part.start * NUMBER_BYTES,
            instance_count: 1,
            base_vertex: 0,
            base_instance: 0,
        });
        Ok(())
    };
    if draw.mixing == SolidMixing::ChannelAlpha {
        // Two passes compute `src * (channel * alpha) + dst * (1 - channel * alpha)` per fragment
        // without darkening the background when the fragment fades out.
        draw_pass(SolidMixing::ChannelAlpha, true, false, actions)?;
        draw_pass(SolidMixing::Add, false, draw.writes_depth, actions)?;
    } else {
        draw_pass(draw.mixing, false, draw.writes_depth, actions)?;
    }
    Ok(())
}

// ----- Pipelines and samplers, kept for good -----

pub(super) fn white() -> Result<u64, String> {
    static WHITE: OnceLock<Option<ChipPicture>> = OnceLock::new();
    WHITE
        .get_or_init(white_picture)
        .as_ref()
        .map(ChipPicture::handle)
        .ok_or_else(|| "no picture could be made".into())
}

pub(super) fn plain_sampler() -> u64 {
    sampler([SAMPLER_ADDRESS_CLAMP_TO_EDGE; 2], false, false, true)
}

pub(super) fn sampler_of(covering: &Covering) -> u64 {
    let picture = &covering.picture;
    sampler(
        covering.beyond,
        covering.smooth,
        picture.has_smaller(),
        picture.is_solid(),
    )
}

/// `is_solid` pictures have solid black beyond a border, other ones nothing.
pub(super) fn sampler(beyond: [usize; 2], smooth: bool, has_smaller: bool, is_solid: bool) -> u64 {
    type Known = HashMap<([usize; 2], bool, bool, bool), u64>;
    static SAMPLERS: Mutex<Option<Known>> = Mutex::new(None);
    let mut samplers = SAMPLERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = samplers.get_or_insert_with(HashMap::new);
    *known.entry((beyond, smooth, has_smaller, is_solid)).or_insert_with(|| {
        let filter = if smooth {
            SAMPLER_FILTER_LINEAR
        } else {
            SAMPLER_FILTER_NEAREST
        };
        own_backend().create_sampler(&SamplerSpec {
            min_filter: filter,
            mag_filter: filter,
            mip_filter: if has_smaller {
                SAMPLER_MIP_LINEAR
            } else {
                SAMPLER_MIP_NOT_MIPMAPPED
            },
            address_s: beyond[0],
            address_t: beyond[1],
            border_color: SAMPLER_BORDER_TRANSPARENT_BLACK,
            ..SamplerSpec::default()
        })
    })
}

fn pipeline_of(mixing: SolidMixing, looks: Looks) -> Result<u64, String> {
    type Entry = Arc<OnceLock<Result<u64, String>>>;
    type Known = HashMap<(SolidMixing, Looks), Entry>;
    static PIPELINES: Mutex<Option<Known>> = Mutex::new(None);
    let cell = {
        let mut pipelines = PIPELINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let known = pipelines.get_or_insert_with(HashMap::new);
        Arc::clone(
            known
                .entry((mixing, looks))
                .or_insert_with(|| Arc::new(OnceLock::new())),
        )
    };
    cell.get_or_init(|| make_pipeline(mixing, looks)).clone()
}

pub(super) fn blend_of(mixing: SolidMixing) -> ColorAttachmentBlend {
    let over = ColorAttachmentBlend {
        blending_enabled: true,
        source_rgb_factor: BLEND_FACTOR_ONE,
        destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
        source_alpha_factor: BLEND_FACTOR_ONE,
        destination_alpha_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
        ..ColorAttachmentBlend::default()
    };
    let keeps_alpha = ColorAttachmentBlend {
        source_alpha_factor: BLEND_FACTOR_ZERO,
        destination_alpha_factor: BLEND_FACTOR_ONE,
        ..over
    };
    match mixing {
        SolidMixing::Over => over,
        SolidMixing::ClearColor => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_SOURCE_ALPHA,
            source_alpha_factor: BLEND_FACTOR_SOURCE_ALPHA,
            ..over
        },
        SolidMixing::ChannelAlpha => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_ZERO,
            destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR,
            source_alpha_factor: BLEND_FACTOR_ZERO,
            destination_alpha_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
            ..over
        },
        SolidMixing::Add => ColorAttachmentBlend {
            destination_rgb_factor: BLEND_FACTOR_ONE,
            destination_alpha_factor: BLEND_FACTOR_ONE,
            ..over
        },
        SolidMixing::Subtract => ColorAttachmentBlend {
            destination_rgb_factor: BLEND_FACTOR_ONE,
            rgb_operation: BLEND_OPERATION_REVERSE_SUBTRACT,
            ..keeps_alpha
        },
        SolidMixing::Multiply => ColorAttachmentBlend {
            source_rgb_factor: BLEND_FACTOR_DESTINATION_COLOR,
            destination_rgb_factor: BLEND_FACTOR_ZERO,
            source_alpha_factor: BLEND_FACTOR_DESTINATION_COLOR,
            destination_alpha_factor: BLEND_FACTOR_ZERO,
            ..over
        },
        SolidMixing::Screen => ColorAttachmentBlend {
            destination_rgb_factor: BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR,
            ..over
        },
        SolidMixing::Replace => ColorAttachmentBlend::default(),
    }
}

pub(super) fn function_in(library: &ShaderLibrary, name: &str) -> Result<TranslatedFunction, String> {
    let known = library.functions.iter().find(|function| function.name == name);
    known.cloned().ok_or(format!("no shader {name}"))
}

fn make_pipeline(mixing: SolidMixing, looks: Looks) -> Result<u64, String> {
    let library = compile_msl(&shaders_for(looks), &[])?;
    let function = |name: &str| function_in(&library, name);
    let mut offset = 0;
    let vertex_attributes = ATTRIBUTES
        .iter()
        .zip(0..)
        .map(|(&numbers, location)| {
            let attribute = VertexAttributeSpec {
                location,
                format: ONE_NUMBER + numbers - 1,
                offset,
                buffer_index: CORNERS_AT,
            };
            offset += numbers * NUMBER_BYTES;
            attribute
        })
        .collect();
    own_backend().create_render_pipeline(&RenderPipelineSpec {
        vertex_function: function("solid_corner")?,
        fragment_function: Some(function("solid_color")?),
        vertex_attributes,
        vertex_layouts: vec![VertexLayoutSpec {
            buffer_index: CORNERS_AT,
            stride: CORNER_NUMBERS * NUMBER_BYTES,
            step_function: STEP_FUNCTION_PER_VERTEX,
            step_rate: 1,
        }],
        color_attachments: vec![blend_of(mixing)],
        alpha_to_coverage: false,
        rasterization_enabled: true,
        extras: Default::default(),
    })
}
