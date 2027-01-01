//! Custom `SCNProgram`, shader-modifier, and `SCNTechnique` quad pipelines on Metal's backend.
//!
//! Used by `super::solid_meshes` and `crate::apple::graphics::scene_kit::program_draw` so SceneKit
//! materials with custom Metal `SCNProgram` functions, `SCNShaderModifierEntryPoint*` snippets, or
//! `SCNTechnique` `DRAW_QUAD` passes render directly on the GPU alongside standard lit meshes.
//!
//! Uses `super::{backend, chip_pictures, constants, solid_meshes, solid_shaders}` and
//! `crate::apple::graphics::metal_shaders`.
//!
//! Main parts, in order: `TextureSource`/`CustomDraw`, cached program and modified pipelines,
//! `record_custom`, and `run_quad_pass` for `SCNTechnique`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::backend::{
    own_backend, BoundBuffer, ColorAttachmentBlend, DepthStencilSpec, MetalBackend, RecordedCommand, RenderAction,
    RenderAttachmentSpec, RenderPassSpec, RenderPipelineSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::chip_pictures::ChipPicture;
use super::constants::{
    COMPARE_ALWAYS, COMPARE_LESS_EQUAL, CULL_BACK, CULL_FRONT, CULL_NONE, LOAD_ACTION_CLEAR, LOAD_ACTION_DONT_CARE,
    PRIMITIVE_LINE, PRIMITIVE_POINT, SAMPLER_ADDRESS_CLAMP_TO_EDGE, STEP_FUNCTION_PER_VERTEX, STORE_ACTION_STORE,
    TEXTURE_TYPE_TWO_DIMENSIONAL, WINDING_CLOCKWISE,
};
use super::solid_meshes::{
    blend_of, bound, function_in, plain_sampler, sampler_of, white, Covering, Shape, SolidDraw, SolidMixing, Unseen,
    CORNERS_AT, CORNER_NUMBERS, INDEX_TYPE_UINT32, NUMBER_BYTES, ONE_NUMBER, PRIMITIVE_TRIANGLE,
};
use super::solid_modifiers::{shaders_for_modified, ShaderModifiers};
use super::solid_shaders::Looks;
use super::MetalClearColor;
use crate::apple::graphics::metal_shaders::{compile_msl, TranslatedFunction};

/// Buffer slot used for `[[stage_in]]` vertex data in custom `SCNProgram` shaders so user
/// uniform buffers at `[[buffer(0)]]` (`scn_frame`) and `[[buffer(1)]]` (`scn_node`) never collide.
pub(crate) const PROGRAM_STAGE_IN_SLOT: usize = 29;
/// Buffer slot used by SceneKit shader modifiers for `#pragma arguments` and `scn_frame.time`.
pub(crate) const MODIFIER_ARGS_SLOT: usize = 5;
const WINDING_COUNTERCLOCKWISE: usize = 1;

/// One texture bound to a custom `SCNProgram`, shader modifier, or `SCNTechnique` pass.
#[derive(Clone)]
pub(crate) enum TextureSource {
    Covering(Covering),
    Picture(ChipPicture),
    Raw { handle: u64, texture_type: usize },
}

/// Custom pipeline and resource bindings replacing or augmenting a standard `SolidDraw`.
pub(crate) struct CustomDraw {
    /// Compiled `SCNProgram` pipeline handle, or `None` when using `modifiers`.
    pub(crate) program_pipeline: Option<u64>,
    /// Shader modifiers compiled atop the standard lit pipeline when `program_pipeline` is `None`.
    pub(crate) modifiers: Option<ShaderModifiers>,
    /// Extra inline vertex buffer payloads (`(metal_buffer_index, bytes)`).
    pub(crate) vertex_buffers: Vec<(usize, Vec<u8>)>,
    /// Extra inline fragment buffer payloads (`(metal_buffer_index, bytes)`).
    pub(crate) fragment_buffers: Vec<(usize, Vec<u8>)>,
    /// Extra vertex texture bindings (`(metal_texture_index, source)`).
    pub(crate) vertex_textures: Vec<(usize, TextureSource)>,
    /// Extra fragment texture bindings (`(metal_texture_index, source)`).
    pub(crate) fragment_textures: Vec<(usize, TextureSource)>,
}

/// Allocates an offscreen RGBA8 `ChipPicture` for `SCNTechnique` intermediate targets.
pub(crate) fn make_target_picture(width: usize, height: usize) -> Option<ChipPicture> {
    ChipPicture::blank(width, height)
}

/// Builds or fetches a cached Metal render pipeline for an `SCNProgram`'s vertex & fragment functions.
pub(crate) fn program_pipeline(
    cache_key: (usize, String, String, usize, SolidMixing),
    vertex: &TranslatedFunction,
    fragment: &TranslatedFunction,
    mixing: SolidMixing,
) -> Result<u64, String> {
    type Entry = Arc<OnceLock<Result<u64, String>>>;
    type Cache = HashMap<(usize, String, String, usize, SolidMixing), Entry>;
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let cell = {
        let mut guard = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        Arc::clone(map.entry(cache_key).or_insert_with(|| Arc::new(OnceLock::new())))
    };
    cell.get_or_init(|| {
        let attributes = map_program_attributes(vertex);
        let layouts = if attributes.is_empty() {
            Vec::new()
        } else {
            vec![VertexLayoutSpec {
                buffer_index: PROGRAM_STAGE_IN_SLOT,
                stride: CORNER_NUMBERS * NUMBER_BYTES,
                step_function: STEP_FUNCTION_PER_VERTEX,
                step_rate: 1,
            }]
        };
        own_backend().create_render_pipeline(&RenderPipelineSpec {
            vertex_function: vertex.clone(),
            fragment_function: Some(fragment.clone()),
            vertex_attributes: attributes,
            vertex_layouts: layouts,
            color_attachments: vec![blend_of(mixing)],
            alpha_to_coverage: false,
            rasterization_enabled: true,
            extras: Default::default(),
        })
    })
    .clone()
}

/// Builds or fetches a cached standard lit pipeline augmented with SceneKit shader modifiers.
pub(super) fn modified_pipeline(mixing: SolidMixing, looks: Looks, modifiers: &ShaderModifiers) -> Result<u64, String> {
    type Key = (SolidMixing, Looks, ShaderModifiers);
    type Entry = Arc<OnceLock<Result<u64, String>>>;
    static CACHE: Mutex<Option<HashMap<Key, Entry>>> = Mutex::new(None);
    let key = (mixing, looks, modifiers.clone());
    let cell = {
        let mut guard = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        Arc::clone(map.entry(key).or_insert_with(|| Arc::new(OnceLock::new())))
    };
    cell.get_or_init(|| {
        let source = shaders_for_modified(looks, modifiers);
        let library = compile_msl(&source, &[])?;
        let mut offset = 0usize;
        let attributes = [3usize, 3, 4, 4]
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
            vertex_function: function_in(&library, "solid_corner")?,
            fragment_function: Some(function_in(&library, "solid_color")?),
            vertex_attributes: attributes,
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
    })
    .clone()
}

/// Records an `SCNProgram` draw call using its custom pipeline and bound buffers/textures.
pub(super) fn record_program_draw(
    draw: &SolidDraw,
    custom: &CustomDraw,
    pipeline: u64,
    actions: &mut Vec<RenderAction>,
) -> Result<(), String> {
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
    actions.extend([
        RenderAction::SetPipeline(pipeline),
        RenderAction::SetDepthStencil(DepthStencilSpec {
            depth_compare: compare,
            depth_write_enabled: draw.writes_depth,
            ..DepthStencilSpec::default()
        }),
        RenderAction::SetFrontFacing(front),
        RenderAction::SetCullMode(match draw.unseen {
            Unseen::Nothing => CULL_NONE,
            Unseen::Backs => CULL_BACK,
            Unseen::Fronts => CULL_FRONT,
        }),
        RenderAction::SetVertexBuffer {
            index: PROGRAM_STAGE_IN_SLOT,
            binding: Some(bound((draw.mesh.corners, draw.mesh.corner_bytes), 0)),
        },
    ]);
    bind_custom_resources(custom, actions)?;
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
}

/// Binds custom inline buffers and textures onto `actions` for an `SCNProgram` or shader modifier.
pub(super) fn bind_custom_resources(custom: &CustomDraw, actions: &mut Vec<RenderAction>) -> Result<(), String> {
    for (index, bytes) in &custom.vertex_buffers {
        actions.push(RenderAction::SetVertexBuffer {
            index: *index,
            binding: Some(BoundBuffer::InlineBytes(bytes.clone())),
        });
    }
    for (index, bytes) in &custom.fragment_buffers {
        actions.push(RenderAction::SetFragmentBuffer {
            index: *index,
            binding: Some(BoundBuffer::InlineBytes(bytes.clone())),
        });
    }
    let linear_sampler = linear_clamp_sampler();
    for (index, source) in &custom.vertex_textures {
        let (handle, texture_type, sampler) = resolve_texture_source(source, linear_sampler)?;
        actions.extend([
            RenderAction::SetVertexTexture {
                index: *index,
                handle,
                texture_type,
            },
            RenderAction::SetVertexSampler {
                index: *index,
                handle: sampler,
            },
        ]);
    }
    for (index, source) in &custom.fragment_textures {
        let (handle, texture_type, sampler) = resolve_texture_source(source, linear_sampler)?;
        actions.extend([
            RenderAction::SetFragmentTexture {
                index: *index,
                handle,
                texture_type,
            },
            RenderAction::SetFragmentSampler {
                index: *index,
                handle: sampler,
            },
        ]);
    }
    Ok(())
}

/// Runs one fullscreen `SCNTechnique` `DRAW_QUAD` pass using Metal vertex & fragment functions.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_quad_pass(
    cache_key: (String, String),
    vertex: &TranslatedFunction,
    fragment: &TranslatedFunction,
    vertex_buffers: &[(usize, Vec<u8>)],
    fragment_buffers: &[(usize, Vec<u8>)],
    fragment_textures: &[(usize, TextureSource)],
    clear_color: Option<[f64; 4]>,
    target: &ChipPicture,
) -> Result<(), String> {
    let pipeline = quad_pipeline(cache_key, vertex, fragment)?;
    let quad_mesh = quad_mesh_buffers().ok_or_else(|| "quad mesh allocation failed".to_string())?;
    let mut actions = vec![
        RenderAction::SetPipeline(pipeline),
        RenderAction::SetDepthStencil(DepthStencilSpec::default()),
        RenderAction::SetCullMode(CULL_NONE),
        RenderAction::SetVertexBuffer {
            index: PROGRAM_STAGE_IN_SLOT,
            binding: Some(bound((quad_mesh.corners, quad_mesh.corner_bytes), 0)),
        },
    ];
    for (index, bytes) in vertex_buffers {
        actions.push(RenderAction::SetVertexBuffer {
            index: *index,
            binding: Some(BoundBuffer::InlineBytes(bytes.clone())),
        });
    }
    for (index, bytes) in fragment_buffers {
        actions.push(RenderAction::SetFragmentBuffer {
            index: *index,
            binding: Some(BoundBuffer::InlineBytes(bytes.clone())),
        });
    }
    let linear_sampler = linear_clamp_sampler();
    for (index, source) in fragment_textures {
        let (handle, texture_type, sampler) = resolve_texture_source(source, linear_sampler)?;
        actions.extend([
            RenderAction::SetFragmentTexture {
                index: *index,
                handle,
                texture_type,
            },
            RenderAction::SetFragmentSampler {
                index: *index,
                handle: sampler,
            },
        ]);
    }
    actions.push(RenderAction::DrawIndexedPrimitives {
        primitive_type: PRIMITIVE_TRIANGLE,
        index_count: 6,
        index_type: INDEX_TYPE_UINT32,
        index_buffer_handle: quad_mesh.order,
        index_buffer_offset: 0,
        instance_count: 1,
        base_vertex: 0,
        base_instance: 0,
    });
    let color_attachment = RenderAttachmentSpec {
        texture_handle: target.handle(),
        texture_spec: target.spec(),
        load_action: if clear_color.is_some() {
            LOAD_ACTION_CLEAR
        } else {
            LOAD_ACTION_DONT_CARE
        },
        store_action: STORE_ACTION_STORE,
        clear_color: clear_color.map_or_else(MetalClearColor::default, |[red, green, blue, alpha]| MetalClearColor {
            red,
            green,
            blue,
            alpha,
        }),
        ..RenderAttachmentSpec::default()
    };
    let pass = Box::new(RenderPassSpec {
        color_attachments: vec![Some(color_attachment)],
        width: target.width(),
        height: target.height(),
        ..RenderPassSpec::default()
    });
    own_backend()
        .execute_commands(&[RecordedCommand::RenderPass { pass, actions }], &[])
        .map(|_| ())
}

fn quad_pipeline(
    cache_key: (String, String),
    vertex: &TranslatedFunction,
    fragment: &TranslatedFunction,
) -> Result<u64, String> {
    type Entry = Arc<OnceLock<Result<u64, String>>>;
    static CACHE: Mutex<Option<HashMap<(String, String), Entry>>> = Mutex::new(None);
    let cell = {
        let mut guard = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        Arc::clone(map.entry(cache_key).or_insert_with(|| Arc::new(OnceLock::new())))
    };
    cell.get_or_init(|| {
        let attributes = map_program_attributes(vertex);
        let layouts = if attributes.is_empty() {
            Vec::new()
        } else {
            vec![VertexLayoutSpec {
                buffer_index: PROGRAM_STAGE_IN_SLOT,
                stride: CORNER_NUMBERS * NUMBER_BYTES,
                step_function: STEP_FUNCTION_PER_VERTEX,
                step_rate: 1,
            }]
        };
        own_backend().create_render_pipeline(&RenderPipelineSpec {
            vertex_function: vertex.clone(),
            fragment_function: Some(fragment.clone()),
            vertex_attributes: attributes,
            vertex_layouts: layouts,
            color_attachments: vec![ColorAttachmentBlend::default()],
            alpha_to_coverage: false,
            rasterization_enabled: true,
            extras: Default::default(),
        })
    })
    .clone()
}

fn quad_mesh_buffers() -> Option<Arc<super::solid_meshes::MeshBuffers>> {
    static QUAD: OnceLock<Option<Arc<super::solid_meshes::MeshBuffers>>> = OnceLock::new();
    QUAD.get_or_init(|| {
        let corners: Vec<f32> = [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
            .into_iter()
            .flat_map(|(x, y)| {
                [
                    x,
                    y,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    (x + 1.0) * 0.5,
                    (1.0 - y) * 0.5,
                    (x + 1.0) * 0.5,
                    (1.0 - y) * 0.5,
                    1.0,
                    1.0,
                    1.0,
                    1.0,
                ]
            })
            .collect();
        super::solid_meshes::MeshBuffers::new(&corners, &[0, 1, 2, 2, 1, 3]).map(Arc::new)
    })
    .clone()
}

/// Maps SceneKit vertex attributes (`position`, `normal`, `texcoord`, `color`) onto `MeshBuffers`.
fn map_program_attributes(vertex: &TranslatedFunction) -> Vec<VertexAttributeSpec> {
    vertex
        .vertex_attributes
        .iter()
        .map(|attribute| {
            let lower = attribute.name.to_ascii_lowercase();
            let offset = if lower.contains("norm") {
                3 * NUMBER_BYTES
            } else if lower.contains("tex") || lower.contains("uv") || lower.contains("coord") {
                if lower.contains('1') {
                    8 * NUMBER_BYTES
                } else {
                    6 * NUMBER_BYTES
                }
            } else if lower.contains("color") || lower.contains("col") {
                10 * NUMBER_BYTES
            } else if lower.contains("pos") {
                0
            } else {
                match attribute.location {
                    0 => 0,
                    1 => 3 * NUMBER_BYTES,
                    2 => 6 * NUMBER_BYTES,
                    3 => 8 * NUMBER_BYTES,
                    _ => 10 * NUMBER_BYTES,
                }
            };
            let components = usize::from(attribute.components.clamp(1, 4));
            VertexAttributeSpec {
                location: attribute.location,
                format: ONE_NUMBER + components - 1,
                offset,
                buffer_index: PROGRAM_STAGE_IN_SLOT,
            }
        })
        .collect()
}

fn resolve_texture_source(source: &TextureSource, default_sampler: u64) -> Result<(u64, usize, u64), String> {
    match source {
        TextureSource::Covering(covering) => Ok((
            covering.picture.handle(),
            TEXTURE_TYPE_TWO_DIMENSIONAL,
            sampler_of(covering),
        )),
        TextureSource::Picture(picture) => Ok((picture.handle(), TEXTURE_TYPE_TWO_DIMENSIONAL, default_sampler)),
        TextureSource::Raw { handle, texture_type } => {
            if *handle == 0 {
                Ok((white()?, TEXTURE_TYPE_TWO_DIMENSIONAL, plain_sampler()))
            } else {
                Ok((*handle, *texture_type, default_sampler))
            }
        }
    }
}

fn linear_clamp_sampler() -> u64 {
    super::solid_meshes::sampler([SAMPLER_ADDRESS_CLAMP_TO_EDGE; 2], true, false, true)
}
