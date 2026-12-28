//! Pictures of how far away everything is from a lamp, which tell where its light doesn't reach.
//!
//! Used by `super::solid_meshes`, and by `crate::apple::graphics::scene_kit`, which says where the lamps look.
//! Uses `super::{backend, chip_pictures, constants, solid_meshes, solid_shaders}`.
//!
//! Main parts, in order: `LampView` and `Caster`, `numbers_of`, `pictures_for`, `lamp_pass`, `readable`, and the
//! pipeline and the sampler.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use super::backend::MetalBackend;
use super::backend::{
    own_backend, DepthStencilSpec, RecordedCommand, RenderAction, RenderAttachmentSpec, RenderPassSpec,
    RenderPipelineSpec, SamplerSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::chip_pictures::{ChipPicture, Targets};
use super::constants::{
    COMPARE_LESS_EQUAL, CULL_NONE, LOAD_ACTION_CLEAR, SAMPLER_FILTER_LINEAR, STEP_FUNCTION_PER_VERTEX,
    STORE_ACTION_STORE, TEXTURE_TYPE_TWO_DIMENSIONAL,
};
use super::solid_meshes::{
    bound, function_in, MeshBuffers, CORNERS_AT, CORNER_NUMBERS, INDEX_TYPE_UINT32, NUMBER_BYTES, ONE_NUMBER,
    PRIMITIVE_TRIANGLE,
};
use super::solid_shaders::{FIRST_LAMP, LAMP_SHADERS};
use crate::apple::graphics::metal_shaders::compile_msl;

/// How many lamps of a scene cast shadows; the shaders have room for no more.
pub(crate) const MOST_LAMPS: usize = 3;
/// Three numbers, as `MTLVertexFormat` has it.
const PLACE_FORMAT: usize = ONE_NUMBER + 2;
const TO_LAMP_AT: usize = 1;

/// Something in the light of a lamp.
pub(crate) struct Caster {
    pub(crate) mesh: Arc<MeshBuffers>,
    pub(crate) part: Range<usize>,
    /// Turns the mesh into the lamp's picture.
    pub(crate) to_lamp: [f32; 16],
}

/// What a lamp sees.
pub(crate) struct LampView {
    /// How many dots its picture is wide and high.
    pub(crate) dots: usize,
    pub(crate) from_world: [f32; 16],
    /// The numbers of the shaders' `Lamps.look`.
    pub(crate) look: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) casters: Vec<Caster>,
}

/// The numbers of the shaders' `Lamps`.
pub(super) fn numbers_of(lamps: &[LampView]) -> Vec<f32> {
    let filled = |numbers: Vec<f32>, each: usize| {
        let mut numbers = numbers;
        numbers.resize(MOST_LAMPS * each, 0.0);
        numbers
    };
    [
        filled(lamps.iter().flat_map(|lamp| lamp.from_world).collect(), 16),
        filled(lamps.iter().flat_map(|lamp| lamp.look).collect(), 4),
        filled(lamps.iter().flat_map(|lamp| lamp.color).collect(), 4),
    ]
    .concat()
}

/// Room for the picture of each lamp.
pub(super) fn pictures_for(lamps: &[LampView], targets: &mut Targets) -> Option<Vec<ChipPicture>> {
    lamps.iter().map(|lamp| targets.take_lamp(lamp.dots)).collect()
}

/// Draws what `lamp` sees into `picture`. `places` are where the casters' numbers are in the shared buffer.
pub(super) fn lamp_pass(
    lamp: &LampView,
    picture: &ChipPicture,
    places: &[usize],
    shared: (u64, usize),
) -> Result<RecordedCommand, String> {
    let mut actions = Vec::with_capacity(lamp.casters.len() * 3 + 3);
    if !lamp.casters.is_empty() {
        actions.extend([
            RenderAction::SetPipeline(pipeline()?),
            RenderAction::SetDepthStencil(DepthStencilSpec {
                depth_compare: COMPARE_LESS_EQUAL,
                depth_write_enabled: true,
                ..DepthStencilSpec::default()
            }),
            RenderAction::SetCullMode(CULL_NONE),
        ]);
    }
    for (caster, &place) in lamp.casters.iter().zip(places) {
        actions.extend([
            RenderAction::SetVertexBuffer {
                index: CORNERS_AT,
                binding: Some(bound((caster.mesh.corners, caster.mesh.corner_bytes), 0)),
            },
            RenderAction::SetVertexBuffer {
                index: TO_LAMP_AT,
                binding: Some(bound(shared, place)),
            },
            RenderAction::DrawIndexedPrimitives {
                primitive_type: PRIMITIVE_TRIANGLE,
                index_count: caster.part.len(),
                index_type: INDEX_TYPE_UINT32,
                index_buffer_handle: caster.mesh.order,
                index_buffer_offset: caster.part.start * NUMBER_BYTES,
                instance_count: 1,
                base_vertex: 0,
                base_instance: 0,
            },
        ]);
    }
    let depth = RenderAttachmentSpec {
        texture_handle: picture.handle(),
        texture_spec: picture.spec(),
        load_action: LOAD_ACTION_CLEAR,
        store_action: STORE_ACTION_STORE,
        clear_depth: 1.0,
        ..RenderAttachmentSpec::default()
    };
    let pass = Box::new(RenderPassSpec {
        depth_attachment: Some(depth),
        width: lamp.dots,
        height: lamp.dots,
        ..RenderPassSpec::default()
    });
    Ok(RecordedCommand::RenderPass { pass, actions })
}

/// Lets the shaders of the scene read the lamps' pictures.
pub(super) fn readable(pictures: &[ChipPicture]) -> impl Iterator<Item = RenderAction> + '_ {
    pictures.iter().zip(FIRST_LAMP..).flat_map(|(picture, index)| {
        [
            RenderAction::SetFragmentTexture {
                index,
                handle: picture.handle(),
                texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
            },
            RenderAction::SetFragmentSampler {
                index,
                handle: sampler(),
            },
        ]
    })
}

/// Tells how much of the four dots nearby is farther from the lamp than something.
fn sampler() -> u64 {
    static SAMPLER: OnceLock<u64> = OnceLock::new();
    *SAMPLER.get_or_init(|| {
        own_backend().create_sampler(&SamplerSpec {
            min_filter: SAMPLER_FILTER_LINEAR,
            mag_filter: SAMPLER_FILTER_LINEAR,
            compare_function: COMPARE_LESS_EQUAL,
            ..SamplerSpec::default()
        })
    })
}

fn pipeline() -> Result<u64, String> {
    static PIPELINE: OnceLock<Result<u64, String>> = OnceLock::new();
    let make = || {
        let library = compile_msl(LAMP_SHADERS, &[])?;
        own_backend().create_render_pipeline(&RenderPipelineSpec {
            vertex_function: function_in(&library, "lamp_corner")?,
            fragment_function: None,
            vertex_attributes: vec![VertexAttributeSpec {
                location: 0,
                format: PLACE_FORMAT,
                offset: 0,
                buffer_index: CORNERS_AT,
            }],
            vertex_layouts: vec![VertexLayoutSpec {
                buffer_index: CORNERS_AT,
                stride: CORNER_NUMBERS * NUMBER_BYTES,
                step_function: STEP_FUNCTION_PER_VERTEX,
                step_rate: 1,
            }],
            color_attachments: Vec::new(),
            alpha_to_coverage: false,
            rasterization_enabled: true,
            extras: Default::default(),
        })
    };
    PIPELINE.get_or_init(make).clone()
}
