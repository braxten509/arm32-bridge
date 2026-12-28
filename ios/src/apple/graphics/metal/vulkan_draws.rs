//! One draw over Vulkan: its pipeline, the state set with it, its tables and buffers, and the call.
//!
//! Used by `super::vulkan_render` and `super::vulkan_patches`. Uses `super::{vulkan_bindings,
//! vulkan_frame, vulkan_helpers, vulkan_states}` and `crate::apple::graphics::vulkan`.
//!
//! All state is set anew for each draw. A shader that cannot pick its layer or viewport itself is
//! drawn once for each, keeping only what belongs there. A shader that reads the first vertex or
//! instance of a draw whose counts lie in a buffer gets them copied into its root table by the chip.
//!
//! Main parts, in order: `Draw` and `Extra`, `draw`, and the steps of one emission: tables, what the
//! chip writes into them, state, buffers, call.

use ash::vk;

use super::backend::BoundBuffer;
use super::constants::{INDEX_TYPE_UINT16, PRIMITIVE_LINE_STRIP, PRIMITIVE_TRIANGLE_STRIP};
use super::draws_from_buffers::{CountsPlace, IndexList};
use super::vulkan_backend::{State, ROOT_STRIDE};
use super::vulkan_bindings::{write_root, Factors, Values};
use super::vulkan_frame::Encoder;
use super::vulkan_helpers::{Job as HelperJob, PatchWords};
use super::vulkan_render::Bindings;
use super::vulkan_states::{class_of, cull_mode, front_face, sample_info, sample_spots, topology, DepthState, Variant};
use super::vulkan_transfer;
use crate::apple::graphics::metal_shaders::root_table as at;
use crate::apple::graphics::vulkan::recorder::Sets;
use crate::apple::graphics::vulkan::transient::{self, Slice};

const MOST_VIEWPORTS: usize = 16;

/// What to draw.
#[derive(Clone, Copy)]
pub(super) enum Draw {
    Counted {
        first: u32,
        count: u32,
        instances: u32,
        base_instance: u32,
    },
    Indexed {
        count: usize,
        index_type: usize,
        buffer: u64,
        offset: usize,
        instances: u32,
        base_vertex: i32,
        base_instance: u32,
    },
    /// The counts are in a buffer, laid out as Vulkan reads them too.
    Indirect {
        indices: Option<IndexList>,
        counts: CountsPlace,
    },
    /// The counts are what the chip itself writes into a piece of mapped memory.
    Prepared { args: Slice, indices: Option<IndexList> },
}

/// What a draw brings besides its counts.
#[derive(Default)]
pub(super) struct Extra {
    pub(super) factors: Factors,
    /// Vertex buffers bound in place of those at a Metal index.
    pub(super) replaced: Vec<(usize, vk::Buffer, u64)>,
    /// The job that writes a `Draw::Prepared`'s counts and moves the factors' address.
    pub(super) arguments: Option<ArgumentsJob>,
}

/// Where a patch draw's counts are and where the chip's go.
#[derive(Clone, Copy)]
pub(super) struct ArgumentsJob {
    pub(super) source: u64,
    pub(super) destination: u64,
    pub(super) words: PatchWords,
}

/// What a draw needs to know of its pipeline, taken out so that the state stays free.
struct Facts {
    loops_layers: bool,
    loops_viewports: bool,
    writes_viewport: bool,
    reads_colors: bool,
    writes: bool,
    writes_layer: bool,
    reads_numbers: bool,
    patches: bool,
    bindings: Vec<Option<usize>>,
    strides: Vec<u32>,
    fixed: [Vec<u32>; 2],
}

pub(super) fn draw(
    state: &mut State,
    encoder: &mut Encoder,
    bound: &Bindings,
    primitive: usize,
    what: Draw,
    extra: &Extra,
) -> Result<(), String> {
    let Some(pipeline) = state.render_pipelines.get(&bound.pipeline) else {
        return Ok(());
    };
    let dynamic = state.device.features.dynamic_state;
    let strides: Vec<u32> = pipeline
        .bindings
        .iter()
        .map(|&index| {
            let Some(index) = index else {
                return 0;
            };
            let layout = pipeline
                .given
                .vertex_layouts
                .iter()
                .find(|layout| layout.buffer_index == index);
            let constant = layout.is_some_and(|layout| layout.step_function == 0);
            if constant {
                return 0;
            }
            let given = bound.strides.get(&index).copied();
            given.or(layout.map(|layout| layout.stride)).unwrap_or(0) as u32
        })
        .collect();
    let facts = Facts {
        loops_layers: pipeline.loops_layers,
        loops_viewports: pipeline.loops_viewports,
        writes_viewport: pipeline.writes_viewport,
        reads_colors: pipeline.reads_colors,
        writes: pipeline.writes_images,
        writes_layer: pipeline.writes_layer,
        reads_numbers: pipeline.reads_numbers,
        patches: pipeline.patch.is_some(),
        bindings: pipeline.bindings.clone(),
        strides,
        fixed: [pipeline.fixed[0].places.clone(), pipeline.fixed[1].places.clone()],
    };
    if facts.writes_layer && encoder.views > 1 {
        return Err("Vulkan: a vertex shader that picks layers cannot be drawn to several views".to_string());
    }
    let viewports = bound.viewports.len().clamp(1, MOST_VIEWPORTS);
    let at_once = if facts.writes_viewport { viewports } else { 1 };
    let depth = DepthState::new(
        &bound.depth_stencil,
        encoder.targets.has_depth(),
        encoder.targets.has_stencil(),
    );
    let variant = Variant {
        pass: encoder.shape.clone(),
        primitive: if dynamic { class_of(primitive) } else { primitive },
        fill_lines: bound.fill_lines,
        depth_clamp: bound.depth_clamp,
        viewports: at_once as u32,
        strides: if dynamic { Vec::new() } else { facts.strides.clone() },
        fixed: (!dynamic).then_some((bound.cull, bound.winding, depth)),
        places: !encoder.targets.sample_places().is_empty(),
    };
    let made = state.render_variant(bound.pipeline, &variant)?;
    let job = Job {
        made,
        primitive,
        what,
        depth,
        facts,
    };
    let layers = encoder.targets.layers;
    let each_viewport = if job.facts.loops_viewports { viewports } else { 1 };
    if job.facts.loops_layers && layers > 1 && encoder.views == 1 {
        encoder.pause(state);
        for layer in 0..layers {
            encoder.begin(state, Some(layer))?;
            for viewport in 0..each_viewport {
                emit(state, encoder, bound, &job, extra, (Some(layer), viewport))?;
            }
            encoder.end(state);
        }
        encoder.begin(state, None)?;
    } else {
        for viewport in 0..each_viewport {
            emit(state, encoder, bound, &job, extra, (None, viewport))?;
        }
    }
    if job.facts.writes {
        let written: Vec<u64> = bound
            .fragment
            .textures
            .values()
            .chain(bound.vertex.textures.values())
            .map(|&(handle, _)| handle)
            .filter(|handle| {
                state
                    .textures
                    .get(handle)
                    .is_some_and(|texture| texture.linked.is_some())
            })
            .collect();
        if !written.is_empty() {
            encoder.pause(state);
            state.barrier()?;
            for handle in written {
                vulkan_transfer::written(state, handle)?;
            }
            encoder.begin(state, None)?;
        }
    }
    Ok(())
}

struct Job {
    made: vk::Pipeline,
    primitive: usize,
    what: Draw,
    depth: DepthState,
    facts: Facts,
}

/// Records the draw into the open instance, which shows `layer` alone when there is one.
fn emit(
    state: &mut State,
    encoder: &mut Encoder,
    bound: &Bindings,
    job: &Job,
    extra: &Extra,
    (layer, viewport): (Option<u32>, usize),
) -> Result<(), String> {
    let tables = make_tables(state, encoder, bound, job, extra, (layer.unwrap_or(0), viewport))?;
    let numbers = if job.facts.reads_numbers {
        numbers_of(state, job)
    } else {
        None
    };
    if extra.arguments.is_some() || numbers.is_some() {
        encoder.pause(state);
        write_by_chip(state, extra, &tables, numbers)?;
        encoder.begin(state, layer)?;
    }
    let commands = state.commands()?;
    encoder.ask(state, commands, bound.visibility);
    let point = vk::PipelineBindPoint::GRAPHICS;
    state.recorder.bind_pipeline(&state.device, point, job.made);
    if !set_state(state, encoder, commands, bound, job, viewport) {
        return Ok(());
    }
    bind_tables(state, encoder, job, &tables)?;
    bind_vertices(state, commands, bound, job, extra)?;
    if job.facts.reads_colors {
        let drawn = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::INPUT_ATTACHMENT_READ)];
        unsafe {
            state.device.logical.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::BY_REGION,
                &drawn,
                &[],
                &[],
            );
        }
    }
    call(state, commands, job);
    Ok(())
}

/// Viewports, scissors and everything else set per draw; `false` when nothing can be seen. What the
/// draw before set the same is left as it is.
fn set_state(
    state: &mut State,
    encoder: &Encoder,
    commands: vk::CommandBuffer,
    bound: &Bindings,
    job: &Job,
    first_viewport: usize,
) -> bool {
    let count = if job.facts.writes_viewport {
        bound.viewports.len().clamp(1, MOST_VIEWPORTS)
    } else {
        1
    };
    let (width, height) = (encoder.targets.width, encoder.targets.height);
    let mut viewports = Vec::with_capacity(count);
    let mut scissors = Vec::with_capacity(count);
    for index in first_viewport..first_viewport + count {
        let Some(given) = bound.viewports.get(index).or(bound.viewports.first()) else {
            return false;
        };
        if !(given.width >= 1.0 && given.height.abs() >= 1.0) {
            return false;
        }
        // Turned upside down: Metal's clip space has y going up, Vulkan's down.
        viewports.push(vk::Viewport {
            x: given.origin_x as f32,
            y: (given.origin_y + given.height) as f32,
            width: given.width as f32,
            height: -(given.height as f32),
            min_depth: (given.znear as f32).clamp(0.0, 1.0),
            max_depth: (given.zfar as f32).clamp(0.0, 1.0),
        });
        let scissor = bound.scissors.get(index).or(bound.scissors.first());
        let (x, y, across, down) = scissor.map_or((0, 0, width, height), |scissor| {
            let x = u32::try_from(scissor.x).unwrap_or(width).min(width);
            let y = u32::try_from(scissor.y).unwrap_or(height).min(height);
            let across = u32::try_from(scissor.width).unwrap_or(width).min(width - x);
            let down = u32::try_from(scissor.height).unwrap_or(height).min(height - y);
            (x, y, across, down)
        });
        scissors.push(vk::Rect2D {
            offset: vk::Offset2D {
                x: x as i32,
                y: y as i32,
            },
            extent: vk::Extent2D {
                width: across,
                height: down,
            },
        });
    }
    let [constant, slope, clamp] = bound.depth_bias;
    let clamp = if state.device.features.depth_bias_clamp {
        clamp
    } else {
        0.0
    };
    let stencil = bound.depth_stencil;
    let faces = [
        (vk::StencilFaceFlags::FRONT, stencil.front_stencil, bound.references[0]),
        (vk::StencilFaceFlags::BACK, stencil.back_stencil, bound.references[1]),
    ];
    let places = encoder.targets.sample_places();
    let mut words = Vec::with_capacity(48);
    for viewport in &viewports {
        let sides = [viewport.x, viewport.y, viewport.width, viewport.height];
        words.extend(sides.map(f32::to_bits));
        words.extend([viewport.min_depth, viewport.max_depth].map(f32::to_bits));
    }
    for scissor in &scissors {
        words.extend([scissor.offset.x as u32, scissor.offset.y as u32]);
        words.extend([scissor.extent.width, scissor.extent.height]);
    }
    words.extend([constant, clamp, slope].map(f32::to_bits));
    words.extend(bound.blend_color.map(f32::to_bits));
    for (_, spec, reference) in faces {
        let spec = spec.unwrap_or_default();
        words.extend([reference, spec.read_mask, spec.write_mask]);
    }
    words.extend(places.iter().flatten().map(|along| along.to_bits()));
    let shaped = if job.facts.patches {
        vk::PrimitiveTopology::PATCH_LIST
    } else {
        topology(job.primitive)
    };
    let strips = !job.facts.patches && matches!(job.primitive, PRIMITIVE_LINE_STRIP | PRIMITIVE_TRIANGLE_STRIP);
    let depth = job.depth;
    if state.device.features.dynamic_state {
        words.extend([
            cull_mode(bound.cull).as_raw(),
            front_face(bound.winding).as_raw() as u32,
        ]);
        words.extend([shaped.as_raw() as u32, u32::from(strips), depth.compare.as_raw() as u32]);
        words.extend([depth.depth_test, depth.depth_write, depth.stencil_test].map(u32::from));
        for face in [depth.front, depth.back] {
            let ops = [face.failure, face.pass, face.depth_failure].map(|op| op.as_raw() as u32);
            words.extend(ops);
            words.push(face.compare.as_raw() as u32);
        }
    }
    if !state.recorder.state_differs(words) {
        return true;
    }
    let logical = &state.device.logical;
    unsafe {
        logical.cmd_set_viewport(commands, 0, &viewports);
        logical.cmd_set_scissor(commands, 0, &scissors);
        logical.cmd_set_depth_bias(commands, constant, clamp, slope);
        logical.cmd_set_blend_constants(commands, &bound.blend_color);
        for (face, spec, reference) in faces {
            let spec = spec.unwrap_or_default();
            logical.cmd_set_stencil_reference(commands, face, reference);
            logical.cmd_set_stencil_compare_mask(commands, face, spec.read_mask);
            logical.cmd_set_stencil_write_mask(commands, face, spec.write_mask);
        }
        if let Some(sampling) = state.device.sample_locations.as_ref().filter(|_| !places.is_empty()) {
            let spots = sample_spots(places);
            sampling.cmd_set_sample_locations(commands, &sample_info(&spots));
        }
        if state.device.features.dynamic_state {
            logical.cmd_set_cull_mode(commands, cull_mode(bound.cull));
            logical.cmd_set_front_face(commands, front_face(bound.winding));
            logical.cmd_set_primitive_topology(commands, shaped);
            logical.cmd_set_primitive_restart_enable(commands, strips);
            logical.cmd_set_depth_test_enable(commands, depth.depth_test);
            logical.cmd_set_depth_write_enable(commands, depth.depth_write);
            logical.cmd_set_depth_compare_op(commands, depth.compare);
            logical.cmd_set_stencil_test_enable(commands, depth.stencil_test);
            for (face, ops) in [
                (vk::StencilFaceFlags::FRONT, depth.front),
                (vk::StencilFaceFlags::BACK, depth.back),
            ] {
                logical.cmd_set_stencil_op(commands, face, ops.failure, ops.pass, ops.depth_failure, ops.compare);
            }
        }
    }
    true
}

/// Writes both stages' root tables: the vertex side's, then the fragment's.
fn make_tables(
    state: &mut State,
    encoder: &Encoder,
    bound: &Bindings,
    job: &Job,
    extra: &Extra,
    (layer, viewport): (u32, usize),
) -> Result<Slice, String> {
    let places = encoder.targets.sample_places();
    let mut values = Values {
        layer,
        viewport: viewport as u32,
        samples: encoder.targets.samples,
        factors: extra.factors,
        places: (!places.is_empty()).then(|| {
            let mut all = [[0.5; 2]; 16];
            all.iter_mut().zip(places).for_each(|(into, &place)| *into = place);
            all
        }),
        ..Values::default()
    };
    match job.what {
        Draw::Counted {
            first, base_instance, ..
        } => (values.first_vertex, values.first_instance) = (first as i32, base_instance),
        Draw::Indexed {
            base_vertex,
            base_instance,
            ..
        } => (values.first_vertex, values.first_instance) = (base_vertex, base_instance),
        Draw::Indirect { .. } | Draw::Prepared { .. } => {}
    }
    let tables = state.slice(ROOT_STRIDE * 2)?;
    write_root(state, &bound.vertex, &job.facts.fixed[0], &values, &tables, 0)?;
    write_root(
        state,
        &bound.fragment,
        &job.facts.fixed[1],
        &values,
        &tables,
        ROOT_STRIDE as usize,
    )?;
    Ok(tables)
}

/// Where the first vertex and instance of a draw lie, for one whose counts are in a buffer.
fn numbers_of(state: &State, job: &Job) -> Option<(vk::Buffer, u64)> {
    // After the count of vertices or indices, the instances and, with indices, the first index.
    let past = |indices: &Option<IndexList>| if indices.is_some() { 12 } else { 8 };
    match job.what {
        Draw::Indirect { indices, counts } => {
            let found = state.buffers.get(&counts.handle)?;
            let at = counts.offset as u64 + past(&indices);
            (counts.offset.is_multiple_of(4) && at + 8 <= found.length).then_some((found.buffer, at))
        }
        Draw::Prepared { args, indices } => Some((args.buffer, args.offset + past(&indices))),
        _ => None,
    }
}

/// What only the chip knows of a draw, put into its tables and counts. Outside a render pass.
fn write_by_chip(
    state: &mut State,
    extra: &Extra,
    tables: &Slice,
    numbers: Option<(vk::Buffer, u64)>,
) -> Result<(), String> {
    if let Some(job) = extra.arguments {
        let factors = tables.address + u64::from(at::TESSELLATION_FACTORS_AT);
        state.run_helper(HelperJob::patches(job.source, job.destination, factors, job.words))?;
    }
    let Some((source, from)) = numbers else {
        return Ok(());
    };
    let commands = state.barrier()?;
    let copies = [0, ROOT_STRIDE].map(|table| vk::BufferCopy {
        src_offset: from,
        dst_offset: tables.offset + table + u64::from(at::FIRST_VERTEX_AT),
        size: 8,
    });
    unsafe {
        state
            .device
            .logical
            .cmd_copy_buffer(commands, source, tables.buffer, &copies);
    }
    state.barrier()?;
    Ok(())
}

fn bind_tables(state: &mut State, encoder: &mut Encoder, job: &Job, tables: &Slice) -> Result<(), String> {
    let own = match job.facts.reads_colors {
        true => Some(encoder.input_set(state)?),
        false => None,
    };
    let sets = Sets {
        layout: state.big_set.pipeline_layout,
        root: tables.root_set,
        offsets: [tables.offset as u32, (tables.offset + ROOT_STRIDE) as u32],
        big: state.big_set.set,
        own,
    };
    let point = vk::PipelineBindPoint::GRAPHICS;
    state.recorder.bind_sets(&state.device, point, &sets);
    Ok(())
}

fn bind_vertices(
    state: &mut State,
    commands: vk::CommandBuffer,
    bound: &Bindings,
    job: &Job,
    extra: &Extra,
) -> Result<(), String> {
    if job.facts.bindings.is_empty() {
        return Ok(());
    }
    let mut buffers = Vec::new();
    let mut offsets = Vec::new();
    for &index in &job.facts.bindings {
        let replaced = extra.replaced.iter().find(|&&(place, ..)| index == Some(place));
        if let Some(&(_, buffer, offset)) = replaced {
            buffers.push(buffer);
            offsets.push(offset);
            continue;
        }
        let given = index.and_then(|index| bound.vertex.buffers.get(&index));
        let (buffer, offset) = match given {
            Some(&BoundBuffer::DeviceBuffer { handle, offset, .. }) => state
                .buffers
                .get(&handle)
                .filter(|buffer| (offset as u64) < buffer.length)
                .map_or((state.nothing.buffer, 0), |buffer| (buffer.buffer, offset as u64)),
            Some(BoundBuffer::InlineBytes(bytes)) => {
                let slice = state.slice(bytes.len().max(16) as u64)?;
                transient::write(&slice, 0, bytes);
                (slice.buffer, slice.offset)
            }
            None => (state.nothing.buffer, 0),
        };
        buffers.push(buffer);
        offsets.push(offset);
    }
    let logical = &state.device.logical;
    unsafe {
        if state.device.features.dynamic_state {
            let strides: Vec<u64> = job.facts.strides.iter().map(|&stride| u64::from(stride)).collect();
            logical.cmd_bind_vertex_buffers2(commands, 0, &buffers, &offsets, None, Some(&strides));
        } else {
            logical.cmd_bind_vertex_buffers(commands, 0, &buffers, &offsets);
        }
    }
    Ok(())
}

/// Binds the indices from `offset` on and says how many there are room for.
fn bind_indices(
    state: &State,
    commands: vk::CommandBuffer,
    buffer: u64,
    offset: usize,
    index_type: usize,
) -> Option<usize> {
    let (kind, size) = if index_type == INDEX_TYPE_UINT16 {
        (vk::IndexType::UINT16, 2)
    } else {
        (vk::IndexType::UINT32, 4)
    };
    let found = state.buffers.get(&buffer)?;
    if !offset.is_multiple_of(size) || offset as u64 >= found.length {
        return None;
    }
    unsafe {
        state
            .device
            .logical
            .cmd_bind_index_buffer(commands, found.buffer, offset as u64, kind);
    }
    Some((found.length as usize - offset) / size)
}

fn call(state: &State, commands: vk::CommandBuffer, job: &Job) {
    let logical = &state.device.logical;
    match job.what {
        Draw::Counted {
            first,
            count,
            instances,
            base_instance,
        } => unsafe { logical.cmd_draw(commands, count, instances, first, base_instance) },
        Draw::Indexed {
            count,
            index_type,
            buffer,
            offset,
            instances,
            base_vertex,
            base_instance,
        } => {
            if let Some(room) = bind_indices(state, commands, buffer, offset, index_type) {
                let count = count.min(room) as u32;
                unsafe { logical.cmd_draw_indexed(commands, count, instances, 0, base_vertex, base_instance) };
            }
        }
        Draw::Prepared { args, indices } => match indices {
            None => unsafe { logical.cmd_draw_indirect(commands, args.buffer, args.offset, 1, 16) },
            Some(list) => {
                if bind_indices(state, commands, list.handle, list.offset, list.index_type).is_some() {
                    unsafe { logical.cmd_draw_indexed_indirect(commands, args.buffer, args.offset, 1, 20) };
                }
            }
        },
        Draw::Indirect { indices, counts } => {
            let Some(found) = state.buffers.get(&counts.handle) else {
                return;
            };
            let words: u32 = if indices.is_some() { 5 } else { 4 };
            let end = (counts.offset as u64).saturating_add(u64::from(words) * 4);
            if !counts.offset.is_multiple_of(4) || end > found.length {
                return;
            }
            let (buffer, offset) = (found.buffer, counts.offset as u64);
            match indices {
                None => unsafe { logical.cmd_draw_indirect(commands, buffer, offset, 1, words * 4) },
                Some(list) => {
                    if bind_indices(state, commands, list.handle, list.offset, list.index_type).is_some() {
                        unsafe { logical.cmd_draw_indexed_indirect(commands, buffer, offset, 1, words * 4) };
                    }
                }
            }
        }
    }
}
