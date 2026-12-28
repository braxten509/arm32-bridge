//! Metal's patch draws over Vulkan's tessellation stages.
//!
//! Used by `super::vulkan_render`. Uses `super::{backend_extras, vulkan_draws, vulkan_frame,
//! vulkan_helpers, vulkan_pipelines}`.
//!
//! A patch is that many vertices to Vulkan, so most of a patch draw is a draw of control points. The
//! shader finds its patch's factors at the patch's number from the address in the root table.
//!
//! What Vulkan has no way to step by is laid out anew by the chip before the draw: values given once
//! a patch are repeated for each of its control points, indexed control points are put in order, and
//! factors that several patches share are written out for each.
//!
//! Main parts, in order: `PatchShape`, `draw`, the buffers that are laid out anew, and the factors.

use ash::vk;

use super::backend::BoundBuffer;
use super::backend_extras::{FactorBuffer, PatchDraw};
use super::constants::{INDEX_TYPE_UINT16, PRIMITIVE_TRIANGLE, STEP_FUNCTION_PER_VERTEX};
use super::draws_from_buffers::IndexList;
use super::vulkan_backend::State;
use super::vulkan_bindings::Factors;
use super::vulkan_draws::{ArgumentsJob, Draw, Extra};
use super::vulkan_frame::Encoder;
use super::vulkan_helpers::{Gather, Job, PatchWords};
use super::vulkan_render::Bindings;
use crate::apple::graphics::vulkan::transient;

/// `MTLVertexStepFunctionPerPatch` and `PerPatchControlPoint`.
const STEP_PER_PATCH: usize = 3;
const STEP_PER_CONTROL_POINT: usize = 4;
/// `MTLTessellationFactorStepFunction`.
const FACTORS_CONSTANT: usize = 0;
const FACTORS_PER_INSTANCE: usize = 2;
const FACTORS_PER_PATCH_AND_INSTANCE: usize = 3;
/// `MTLTessellationControlPointIndexTypeUInt32`.
const CONTROL_POINTS_32: usize = 2;
/// The most patches a draw whose counts are in a buffer may repeat one patch's factors for.
const MOST_UNCOUNTED_PATCHES: u32 = 1 << 16;
/// The most elements and bytes laid out anew for one buffer of one draw.
const MOST_PLACES: u32 = 1 << 22;
const MOST_BYTES: u64 = 64 << 20;

/// What a patch pipeline needs known to draw.
#[derive(Clone, Copy)]
pub(super) struct PatchShape {
    pub(super) quads: bool,
    /// Control points of a patch.
    pub(super) points: u32,
    /// `MTLTessellationFactorStepFunction`.
    pub(super) factor_step: usize,
    pub(super) factor_scaled: bool,
    /// `MTLTessellationControlPointIndexType`.
    pub(super) control_index: usize,
}

impl PatchShape {
    /// Bytes of one patch's factors: half floats, three edges and one inside, or four and two.
    fn factor_bytes(&self) -> u32 {
        if self.quads {
            12
        } else {
            8
        }
    }
}

/// A buffer's bytes from where it is bound.
#[derive(Clone, Copy)]
struct Source {
    address: u64,
    length: u64,
}

/// Which vertex buffers of the pipeline a layout of Metal's steps by.
struct Layouts {
    /// Metal index and stride of those stepping once a patch.
    per_patch: Vec<(usize, u32)>,
    /// And of those stepping once a control point.
    per_point: Vec<(usize, u32)>,
}

/// The control points a draw takes.
struct Points {
    /// How many the layouts anew have to hold.
    places: u32,
    /// The index list they are put in order by.
    in_order: Option<(Source, u32)>,
}

pub(super) fn draw(
    state: &mut State,
    encoder: &mut Encoder,
    bound: &Bindings,
    patch: &PatchDraw,
) -> Result<(), String> {
    let Some(pipeline) = state.render_pipelines.get(&bound.pipeline) else {
        return Ok(());
    };
    let Some(shape) = pipeline.patch else {
        return Err("Vulkan: a patch draw with a pipeline that tessellates nothing".to_string());
    };
    if patch.patch_list.is_some() {
        return Err("Vulkan: a patch draw with its own list of patch numbers is not supported".to_string());
    }
    if patch.points != shape.points {
        return Err(format!(
            "Vulkan: a draw of patches of {} control points with a shader of {}",
            patch.points, shape.points
        ));
    }
    let direct = patch.counts.is_none();
    if direct && (patch.patches == 0 || patch.instances == 0) {
        return Ok(());
    }
    let layouts = layouts_of(state, bound);
    let Some(factors) = bound
        .factors
        .and_then(|factors| Some((factors, source_of_factors(state, factors)?)))
    else {
        return Ok(());
    };
    let indices = match patch.indices {
        Some(indices) => {
            let Some(buffer) = state.buffers.get(&indices.handle) else {
                return Ok(());
            };
            let narrow = shape.control_index != CONTROL_POINTS_32;
            let size: u32 = if narrow { 2 } else { 4 };
            let offset = indices.offset as u64;
            if offset >= buffer.length || !offset.is_multiple_of(u64::from(size)) {
                return Ok(());
            }
            let source = Source {
                address: buffer.address + offset,
                length: buffer.length - offset,
            };
            Some((indices, source, size))
        }
        None => None,
    };
    let drawn = patch.first_patch.saturating_add(patch.patches);
    let points = Points {
        places: match (direct, indices) {
            (true, _) => drawn.saturating_mul(patch.points),
            (false, Some((_, source, size))) => u32::try_from(source.length / u64::from(size)).unwrap_or(MOST_PLACES),
            (false, None) => u32::MAX,
        }
        .min(MOST_PLACES),
        in_order: indices
            .filter(|_| !layouts.per_patch.is_empty())
            .map(|(_, source, size)| (source, size)),
    };
    encoder.pause(state);
    let mut extra = Extra {
        replaced: lay_out(state, bound, &layouts, &points, patch.points)?,
        ..Extra::default()
    };
    let scale = if shape.factor_scaled {
        bound.factor_scale.unwrap_or(1.0)
    } else {
        1.0
    };
    let (set, moved_bytes) = lay_factors(state, &shape, patch, factors, scale)?;
    extra.factors = set;
    encoder.begin(state, None)?;
    let index_type = |size: u32| {
        if size == 2 {
            INDEX_TYPE_UINT16
        } else {
            INDEX_TYPE_UINT16 + 1
        }
    };
    let in_order = points.in_order.is_some();
    let list = indices.filter(|_| !in_order).map(|(indices, _, size)| IndexList {
        index_type: index_type(size),
        handle: indices.handle,
        offset: indices.offset,
    });
    let first_point = patch.first_patch.saturating_mul(patch.points);
    let count = patch.patches.saturating_mul(patch.points);
    let what = match patch.counts {
        None => match list {
            Some(list) => Draw::Indexed {
                count: count as usize,
                index_type: list.index_type,
                buffer: list.handle,
                offset: list.offset + first_point as usize * if list.index_type == INDEX_TYPE_UINT16 { 2 } else { 4 },
                instances: patch.instances,
                base_vertex: 0,
                base_instance: patch.base_instance,
            },
            None => Draw::Counted {
                first: first_point,
                count,
                instances: patch.instances,
                base_instance: patch.base_instance,
            },
        },
        Some(counts) => {
            let Some(found) = state.buffers.get(&counts.handle) else {
                return Ok(());
            };
            let offset = counts.offset as u64;
            if !offset.is_multiple_of(4) || offset.saturating_add(16) > found.length {
                return Ok(());
            }
            let source = found.address + offset;
            let args = state.slice(20)?;
            extra.arguments = Some(ArgumentsJob {
                source,
                destination: args.address,
                words: PatchWords {
                    points: patch.points,
                    factor_bytes: moved_bytes,
                    indexed: list.is_some(),
                },
            });
            Draw::Prepared { args, indices: list }
        }
    };
    super::vulkan_draws::draw(state, encoder, bound, PRIMITIVE_TRIANGLE, what, &extra)
}

fn layouts_of(state: &State, bound: &Bindings) -> Layouts {
    let mut layouts = Layouts {
        per_patch: Vec::new(),
        per_point: Vec::new(),
    };
    let Some(pipeline) = state.render_pipelines.get(&bound.pipeline) else {
        return layouts;
    };
    for index in pipeline.bindings.iter().flatten() {
        let layout = pipeline
            .given
            .vertex_layouts
            .iter()
            .find(|layout| layout.buffer_index == *index);
        let Some(layout) = layout else {
            continue;
        };
        let stride = bound.strides.get(index).copied().unwrap_or(layout.stride) as u32;
        match layout.step_function {
            STEP_PER_PATCH => layouts.per_patch.push((*index, stride)),
            STEP_PER_CONTROL_POINT | STEP_FUNCTION_PER_VERTEX => layouts.per_point.push((*index, stride)),
            _ => {}
        }
    }
    layouts
}

/// The bytes bound at a vertex buffer index, inline ones copied where the chip reads them.
fn source_of(state: &mut State, bound: &Bindings, index: usize) -> Result<Option<Source>, String> {
    Ok(match bound.vertex.buffers.get(&index) {
        Some(&BoundBuffer::DeviceBuffer { handle, offset, .. }) => state
            .buffers
            .get(&handle)
            .filter(|buffer| (offset as u64) < buffer.length)
            .map(|buffer| Source {
                address: buffer.address + offset as u64,
                length: buffer.length - offset as u64,
            }),
        Some(BoundBuffer::InlineBytes(bytes)) => {
            let slice = state.slice(bytes.len().max(16) as u64)?;
            transient::write(&slice, 0, bytes);
            Some(Source {
                address: slice.address,
                length: bytes.len() as u64,
            })
        }
        None => None,
    })
}

/// The vertex buffers laid out one element a control point, in the order the draw takes them.
fn lay_out(
    state: &mut State,
    bound: &Bindings,
    layouts: &Layouts,
    points: &Points,
    patch_points: u32,
) -> Result<Vec<(usize, vk::Buffer, u64)>, String> {
    let mut replaced = Vec::new();
    let per_point = points.in_order.map_or(&[][..], |_| &layouts.per_point);
    let wanted = layouts
        .per_patch
        .iter()
        .map(|&buffer| (buffer, true))
        .chain(per_point.iter().map(|&buffer| (buffer, false)));
    for ((index, stride), once_a_patch) in wanted {
        if stride == 0 || !stride.is_multiple_of(4) {
            continue;
        }
        let Some(source) = source_of(state, bound, index)? else {
            continue;
        };
        let held = u32::try_from(source.length / u64::from(stride)).unwrap_or(u32::MAX);
        // A buffer's own end bounds what an uncounted draw can reach.
        let places = match (once_a_patch, points.places) {
            (true, u32::MAX | MOST_PLACES) => held.saturating_mul(patch_points),
            (_, places) => places,
        }
        .min(MOST_PLACES);
        let bytes = u64::from(places) * u64::from(stride);
        if bytes > MOST_BYTES {
            return Err("Vulkan: more patch data than one draw can lay out".to_string());
        }
        if places == 0 || held == 0 {
            continue;
        }
        let slice = state.slice(bytes)?;
        let how = Gather {
            words: stride / 4,
            most: held,
            ..Gather::default()
        };
        let (indices, how) = match (once_a_patch, points.in_order) {
            (true, _) => (
                0,
                Gather {
                    run: patch_points,
                    step: 1,
                    ..how
                },
            ),
            (false, Some((indices, size))) => (
                indices.address,
                Gather {
                    index_bytes: size,
                    ..how
                },
            ),
            (false, None) => continue,
        };
        state.run_helper(Job::gather(source.address, slice.address, indices, places, how))?;
        replaced.push((index, slice.buffer, slice.offset));
    }
    Ok(replaced)
}

fn source_of_factors(state: &State, factors: FactorBuffer) -> Option<(u64, u64)> {
    let buffer = state.buffers.get(&factors.handle)?;
    let offset = factors.offset as u64;
    (offset < buffer.length).then(|| (buffer.address + offset, buffer.length - offset))
}

/// The factors the root table names, and how far the address moves for each patch skipped.
fn lay_factors(
    state: &mut State,
    shape: &PatchShape,
    patch: &PatchDraw,
    (factors, (address, length)): (FactorBuffer, (u64, u64)),
    scale: f32,
) -> Result<(Factors, u32), String> {
    let bytes = shape.factor_bytes();
    let held = u32::try_from(length / u64::from(bytes)).unwrap_or(u32::MAX).max(1);
    let stride = u32::try_from(factors.instance_stride).unwrap_or(0);
    let skipped = u64::from(patch.first_patch) * u64::from(bytes);
    let in_place = |instance_stride: u32| {
        // Direct draws move the address here; the others have the chip move it.
        let moved = if patch.counts.is_none() { skipped.min(length) } else { 0 };
        Factors {
            address: address + moved,
            scale,
            instance_stride,
        }
    };
    let (count, how, instance_stride) = match shape.factor_step {
        FACTORS_CONSTANT => {
            let count = if patch.counts.is_none() {
                patch.patches.min(MOST_PLACES)
            } else {
                MOST_UNCOUNTED_PATCHES
            };
            let how = Gather {
                words: bytes / 4,
                most: held,
                ..Gather::default()
            };
            (count, how, 0)
        }
        FACTORS_PER_INSTANCE => {
            if patch.counts.is_some() {
                return Err("Vulkan: factors once an instance with counts in a buffer are not supported".to_string());
            }
            if !stride.is_multiple_of(bytes) {
                return Err("Vulkan: factors apart by no whole number of patches".to_string());
            }
            let instances = patch.base_instance.saturating_add(patch.instances);
            let how = Gather {
                words: bytes / 4,
                run: patch.patches,
                step: stride / bytes,
                most: held,
                ..Gather::default()
            };
            (patch.patches.saturating_mul(instances), how, patch.patches)
        }
        FACTORS_PER_PATCH_AND_INSTANCE => return Ok((in_place(stride / bytes), bytes)),
        _ => return Ok((in_place(0), bytes)),
    };
    if u64::from(count) * u64::from(bytes) > MOST_BYTES || count > MOST_PLACES {
        return Err("Vulkan: more patches than one draw can lay factors out for".to_string());
    }
    let slice = state.slice(u64::from(count) * u64::from(bytes))?;
    state.run_helper(Job::gather(address, slice.address, 0, count, how))?;
    let set = Factors {
        address: slice.address,
        scale,
        instance_stride,
    };
    // Laid out from the first patch drawn, so nothing moves.
    Ok((set, 0))
}
