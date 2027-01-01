//! Running Metal's compute shaders on OpenGL ES 3.1.
//!
//! Metal names the size of a thread group, the memory it shares and the pictures it writes only
//! when a kernel runs; OpenGL wants them in the shader's text. So a pipeline keeps the text and
//! builds a program for each combination the game uses.
//!
//! Used by `gles_backend.rs`. Uses `gles_shaders` (compiling), `gles_samplers` (textures),
//! `gles_draw` (buffer slots) and `metal_shaders` (the marks left in the text).
//!
//! Main parts, in order: `ComputeLimits`, `CompiledComputePipeline` and how it fits a shader to a
//! run, `execute_compute_actions`, and binding of buffers and written pictures.

use std::collections::HashMap;
use std::sync::Arc;

use super::backend::{BoundBuffer, ComputeAction, ComputePipelineSpec};
use super::draws_from_buffers::{threads_and_group_from, threads_from};
use super::gles_backend::{BoundBlockInfo, BoundTextureInfo, GlesState};
use super::gles_draw::{update_buffer_offset, update_buffer_slot};
use super::gles_held::{bind_held, StageBindings};
use super::gles_images::{
    bind_written_image, collapsed_formats, format_in, min_image_units, with_formats_at, written_bindings, ImageFormat,
    GL_RGBA8,
};
use super::gles_samplers::bind_texture;
use super::gles_shaders::{
    compile_and_link_compute_program, count_declared_units, find_textures, uniform_location, UnitLimits,
};
use super::gles_symbols::{
    glBindBufferRange, glBufferData, glDeleteProgram, glUniform3ui, GL_DYNAMIC_DRAW, GL_SHADER_STORAGE_BUFFER,
};
use super::gles_views::{refresh, written};
use super::stage_input;
use super::vulkan_compute::regions;
use super::MetalSize;
use crate::apple::graphics::metal_shaders::{
    has_name, replace_names, ResourceKind, ShaderStage, StageInUse, TranslatedFunction, GROUP_SIZE_LINE, SHARED_WORDS,
    STORAGE_START,
};
use crate::apple::graphics::opengl::{self, Enum};

pub(super) const GL_VERTEX_ATTRIB_ARRAY_BARRIER_BIT: u32 = 0x0000_0001;
pub(super) const GL_ELEMENT_ARRAY_BARRIER_BIT: u32 = 0x0000_0002;
pub(super) const GL_UNIFORM_BARRIER_BIT: u32 = 0x0000_0004;
pub(super) const GL_TEXTURE_FETCH_BARRIER_BIT: u32 = 0x0000_0008;
pub(super) const GL_SHADER_IMAGE_ACCESS_BARRIER_BIT: u32 = 0x0000_0020;
pub(super) const GL_COMMAND_BARRIER_BIT: u32 = 0x0000_0040;
pub(super) const GL_PIXEL_BUFFER_BARRIER_BIT: u32 = 0x0000_0080;
pub(super) const GL_TEXTURE_UPDATE_BARRIER_BIT: u32 = 0x0000_0100;
pub(super) const GL_BUFFER_UPDATE_BARRIER_BIT: u32 = 0x0000_0200;
pub(super) const GL_FRAMEBUFFER_BARRIER_BIT: u32 = 0x0000_0400;
pub(super) const GL_SHADER_STORAGE_BARRIER_BIT: u32 = 0x0000_2000;
pub(super) const BUFFER_WRITE_BARRIER_BITS: u32 = GL_VERTEX_ATTRIB_ARRAY_BARRIER_BIT
    | GL_ELEMENT_ARRAY_BARRIER_BIT
    | GL_UNIFORM_BARRIER_BIT
    | GL_COMMAND_BARRIER_BIT
    | GL_PIXEL_BUFFER_BARRIER_BIT
    | GL_BUFFER_UPDATE_BARRIER_BIT
    | GL_SHADER_STORAGE_BARRIER_BIT;
pub(super) const IMAGE_WRITE_BARRIER_BITS: u32 = GL_TEXTURE_FETCH_BARRIER_BIT
    | GL_SHADER_IMAGE_ACCESS_BARRIER_BIT
    | GL_TEXTURE_UPDATE_BARRIER_BIT
    | GL_FRAMEBUFFER_BARRIER_BIT
    | GL_PIXEL_BUFFER_BARRIER_BIT;
const GL_MAX_COMPUTE_GROUP_SIZE: Enum = 0x91BF;
const GL_SUBGROUP_SIZE: Enum = 0x9532;
const GL_MAX_COMPUTE_GROUP_THREADS: Enum = 0x90EB;
const GL_STORAGE_OFFSET_ALIGNMENT: Enum = 0x90DF;
/// What every OpenGL ES 3.1 chip offers.
const LEAST_GROUP_SIZE: [usize; 3] = [128, 128, 64];
const LEAST_GROUP_THREADS: usize = 128;
const WORD_BYTES: usize = 4;
const SMALLEST_INLINE_BUFFER: usize = 16;
const GRID_SIZE: &str = "grid_size";
/// The whole grid as translated shaders ask for it; OpenGL only counts whole groups.
const WHOLE_GROUPS_TEXT: &str = "(gl_NumWorkGroups * gl_WorkGroupSize)";
/// The threadgroup the dispatch named, and how many such cover the grid.
const ASKED_GROUP: &str = "metal_asked_group";
const GROUP_COUNTS: &str = "metal_group_counts";
/// Where the groups being run start among all of them, in groups and in threads.
const GROUP_BASE: &str = "metal_group_base";
const THREAD_BASE: &str = "metal_thread_base";

/// How large a thread group the graphics chip can run.
#[derive(Clone, Copy)]
pub(super) struct ComputeLimits {
    group_size: [usize; 3],
    pub(super) group_threads: usize,
    /// How many threads run in step, where the chip says.
    pub(super) threads_in_step: Option<usize>,
    storage_alignment: usize,
    /// The addresses of the calls that run kernels, where the chip has them.
    dispatch: Option<unsafe extern "C" fn(u32, u32, u32)>,
    barrier: Option<unsafe extern "C" fn(u32)>,
    bind_image: Option<BindImage>,
    get_multisample: Option<SamplePositionReader>,
}

pub(super) type BindImage = unsafe extern "C" fn(u32, u32, i32, u8, i32, Enum, Enum);
pub(super) type SamplePositionReader = unsafe extern "C" fn(Enum, u32, *mut f32);

impl Default for ComputeLimits {
    fn default() -> Self {
        Self {
            group_size: LEAST_GROUP_SIZE,
            group_threads: LEAST_GROUP_THREADS,
            threads_in_step: None,
            storage_alignment: 256,
            dispatch: None,
            barrier: None,
            bind_image: None,
            get_multisample: None,
        }
    }
}

impl ComputeLimits {
    /// The call that binds a texture for shaders to write, where the chip has it.
    pub(super) fn image_binder(&self) -> Option<BindImage> {
        self.bind_image
    }

    /// The call that queries active MSAA sample positions on the bound framebuffer.
    pub(super) fn sample_position_reader(&self) -> Option<SamplePositionReader> {
        self.get_multisample
    }

    /// Required byte offset alignment for `GL_SHADER_STORAGE_BUFFER` ranges.
    pub(super) fn storage_alignment(&self) -> usize {
        self.storage_alignment
    }

    /// Issues a GLES memory barrier for the requested reader domains.
    pub(super) fn memory_barrier(&self, bits: u32) {
        if bits != 0 {
            if let Some(barrier) = self.barrier {
                unsafe { barrier(bits) };
            }
        }
    }

    /// Asks the chip; Metal's context must be current.
    pub(super) fn read() -> Self {
        let mut limits = Self::default();
        let function = opengl::core_function;
        unsafe {
            limits.dispatch = function("glDispatchCompute")
                .map(|address| std::mem::transmute::<usize, unsafe extern "C" fn(u32, u32, u32)>(address));
            limits.barrier = function("glMemoryBarrier")
                .map(|address| std::mem::transmute::<usize, unsafe extern "C" fn(u32)>(address));
            limits.bind_image =
                function("glBindImageTexture").map(|address| std::mem::transmute::<usize, BindImage>(address));
            limits.get_multisample = function("glGetMultisamplefv")
                .map(|address| std::mem::transmute::<usize, SamplePositionReader>(address));
        }
        if opengl::system_has_extension("GL_KHR_shader_subgroup") {
            let mut size = 0;
            unsafe { opengl::glGetIntegerv(GL_SUBGROUP_SIZE, &mut size) };
            limits.threads_in_step = usize::try_from(size).ok().filter(|&size| size > 0);
        }
        let Some(address) = opengl::core_function("glGetIntegeri_v") else {
            return limits;
        };
        let indexed: unsafe extern "C" fn(Enum, u32, *mut i32) = unsafe { std::mem::transmute(address) };
        for (axis, least) in LEAST_GROUP_SIZE.into_iter().enumerate() {
            let mut most = 0;
            unsafe { indexed(GL_MAX_COMPUTE_GROUP_SIZE, axis as u32, &mut most) };
            limits.group_size[axis] = (most.max(0) as usize).max(least);
        }
        let (mut threads, mut alignment) = (0, 0);
        unsafe {
            opengl::glGetIntegerv(GL_MAX_COMPUTE_GROUP_THREADS, &mut threads);
            opengl::glGetIntegerv(GL_STORAGE_OFFSET_ALIGNMENT, &mut alignment);
        }
        limits.group_threads = (threads.max(0) as usize).max(LEAST_GROUP_THREADS);
        if alignment > 0 {
            limits.storage_alignment = alignment as usize;
        }
        limits
    }

    fn allow(&self, size: [usize; 3]) -> bool {
        size.iter().zip(self.group_size).all(|(side, most)| *side <= most)
            && size.iter().product::<usize>() <= self.group_threads
    }
}

/// What OpenGL needs to know before it can build the program.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Shape {
    group: [usize; 3],
    /// The words of each shared memory, in the order the shader lists them.
    shared_words: Vec<usize>,
    /// The formats of the pictures it writes, in binding order.
    images: Vec<ImageFormat>,
}

struct ComputeProgram {
    name: u32,
    textures: Vec<BoundTextureInfo>,
    grid_location: i32,
    /// Where the uniforms of `ASKED_GROUP`, `GROUP_COUNTS`, `GROUP_BASE` and `THREAD_BASE` are.
    group_locations: [i32; 4],
    /// For each buffer, the uniform that says at which word it starts, or -1.
    start_locations: Vec<i32>,
}

/// A kernel, and the programs built from it so far; `None` marks one that failed.
pub(super) struct CompiledComputePipeline {
    function: TranslatedFunction,
    limits: UnitLimits,
    blocks: Arc<Vec<BoundBlockInfo>>,
    /// The Metal indices of the pictures the kernel writes, in binding order.
    written_images: Vec<usize>,
    /// Whether the kernel can tell how its threads are grouped.
    sees_groups: bool,
    programs: HashMap<Shape, Option<Arc<ComputeProgram>>>,
    /// What the kernel takes of a stage input, if anything.
    stage_in: Option<StageInUse>,
}

impl CompiledComputePipeline {
    /// Builds the kernel once with the smallest group, so a faulty one is known at once.
    pub(super) fn new(spec: &ComputePipelineSpec, limits: UnitLimits) -> Result<Self, String> {
        let function = spec.compute_function.clone();
        let buffers = function
            .bindings
            .iter()
            .filter(|binding| binding.kind == ResourceKind::Buffer);
        let blocks = buffers
            .map(|binding| BoundBlockInfo {
                stage: ShaderStage::Compute,
                metal_index: binding.metal_index as usize,
                binding_point: binding.gl_binding,
                byte_size: binding.byte_size.unwrap_or(0) as usize,
                is_storage: true,
                start_location: -1,
            })
            .collect();
        let source = &function.glsl_source;
        let written = written_bindings(&function);
        let written_images: Vec<usize> = written.map(|binding| binding.metal_index as usize).collect();
        let without_grid = source.replace(WHOLE_GROUPS_TEXT, GRID_SIZE);
        let marks = [
            "gl_LocalInvocationID",
            "gl_LocalInvocationIndex",
            "gl_WorkGroupID",
            "gl_WorkGroupSize",
            "gl_NumWorkGroups",
            ASKED_GROUP,
        ];
        let sees_groups =
            without_grid.contains("shared uint") || marks.iter().any(|mark| has_name(&without_grid, mark));
        let mut pipeline = Self {
            limits,
            blocks: Arc::new(blocks),
            written_images,
            sees_groups,
            programs: HashMap::new(),
            stage_in: function.stage_in.clone(),
            function,
        };
        let shape = Shape {
            group: [1; 3],
            shared_words: vec![1; pipeline.function.shared_buffers.len()],
            images: vec![ImageFormat::native(GL_RGBA8); pipeline.written_images.len()],
        };
        // Read-write kernels with single-channel R32 textures may collapse to half the image units
        // once bound; only warm-compile with default RGBA8 when those defaults fit the driver.
        let (declared_textures, declared_images) =
            count_declared_units(&pipeline.function, &pipeline.function.glsl_source);
        if declared_textures > limits.compute_textures {
            let message = format!(
                "Metal: compute shader '{}' needs {declared_textures} texture units, but the GLES driver offers {}",
                pipeline.function.name, limits.compute_textures
            );
            crate::log!("{message}");
            return Err(message);
        }
        let max_images = limits.compute_images.min(limits.image_units);
        if declared_images <= max_images {
            let program = build(&pipeline.function, &shape, limits)?;
            pipeline.programs.insert(shape, Some(Arc::new(program)));
        } else if min_image_units(&pipeline.function, &pipeline.function.glsl_source) <= max_images {
            let collapsed = Shape {
                images: collapsed_formats(&pipeline.function),
                ..shape
            };
            let program = build(&pipeline.function, &collapsed, limits)?;
            pipeline.programs.insert(collapsed, Some(Arc::new(program)));
        }
        Ok(pipeline)
    }

    /// Frees the programs; Metal's context must be current.
    pub(super) fn delete(&self) {
        for program in self.programs.values().flatten() {
            unsafe { glDeleteProgram(program.name) };
        }
    }

    /// The group size to run with: the game's, or a smaller one when the kernel cannot tell.
    fn group_size(&self, asked: MetalSize, limits: &ComputeLimits) -> [usize; 3] {
        let mut size = [asked.width.max(1), asked.height.max(1), asked.depth.max(1)];
        while !self.sees_groups && !limits.allow(size) {
            if let Some(largest) = size.iter_mut().max() {
                *largest = largest.div_ceil(2);
            }
        }
        size
    }

    fn program(&mut self, shape: Shape) -> Option<Arc<ComputeProgram>> {
        let function = &self.function;
        let limits = self.limits;
        let build_new = |shape: &Shape| match build(function, shape, limits) {
            Ok(program) => Some(Arc::new(program)),
            Err(reason) => {
                crate::log!(
                    "Metal: kernel {} with groups of {:?} failed: {reason}",
                    function.name,
                    shape.group
                );
                None
            }
        };
        if !self.programs.contains_key(&shape) {
            let program = build_new(&shape);
            self.programs.insert(shape.clone(), program);
        }
        self.programs.get(&shape).cloned().flatten()
    }
}

/// Writes the run's sizes into the kernel's text and compiles it.
fn build(function: &TranslatedFunction, shape: &Shape, limits: UnitLimits) -> Result<ComputeProgram, String> {
    let [width, height, depth] = shape.group;
    let size_line = format!(
        "layout(local_size_x = {width}, local_size_y = {height}, local_size_z = {depth}) in;\n\
         uniform highp uvec3 {GRID_SIZE};\nuniform highp uvec3 {ASKED_GROUP};\n\
         uniform highp uvec3 {GROUP_COUNTS};\nuniform highp uvec3 {GROUP_BASE};\n\
         uniform highp uvec3 {THREAD_BASE};"
    );
    // A grid the groups do not divide runs in parts, each of one group size, so OpenGL's numbers
    // count from the part's start and the whole grid's are told apart.
    let group_id = format!("(gl_WorkGroupID + {GROUP_BASE})");
    let thread_id = format!("(gl_GlobalInvocationID + {THREAD_BASE})");
    let swaps = [
        ("gl_NumWorkGroups", GROUP_COUNTS),
        ("gl_WorkGroupID", group_id.as_str()),
        ("gl_GlobalInvocationID", thread_id.as_str()),
    ];
    let whole = function.glsl_source.replace(WHOLE_GROUPS_TEXT, GRID_SIZE);
    let mut source = replace_names(&whole, &swaps).replace(GROUP_SIZE_LINE, &size_line);
    for (index, words) in function.shared_buffers.iter().zip(&shape.shared_words) {
        source = source.replace(&format!("{SHARED_WORDS}{index}]"), &format!("{words}]"));
    }
    let (source, image_count) = with_formats_at(function, &source, &shape.images, 0);
    let max_images = limits.compute_images.min(limits.image_units);
    if image_count > max_images {
        let message = format!(
            "Metal: compute shader '{}' needs {image_count} image units, but the GLES driver offers {max_images}",
            function.name
        );
        crate::log!("{message}");
        return Err(message);
    }
    let (declared_textures, _) = count_declared_units(function, &source);
    if declared_textures > limits.compute_textures {
        let message = format!(
            "Metal: compute shader '{}' needs {declared_textures} texture units, but the GLES driver offers {}",
            function.name, limits.compute_textures
        );
        crate::log!("{message}");
        return Err(message);
    }
    let name = compile_and_link_compute_program(&source)?;
    let buffers = function
        .bindings
        .iter()
        .filter(|binding| binding.kind == ResourceKind::Buffer);
    let start_locations = buffers
        .map(|binding| uniform_location(name, &format!("cs_buffer{}{STORAGE_START}", binding.metal_index)))
        .collect();
    let mut next_unit = 0;
    let textures = find_textures(name, ShaderStage::Compute, function, &source, &mut next_unit);
    Ok(ComputeProgram {
        name,
        start_locations,
        textures,
        grid_location: uniform_location(name, GRID_SIZE),
        group_locations: [ASKED_GROUP, GROUP_COUNTS, GROUP_BASE, THREAD_BASE]
            .map(|uniform| uniform_location(name, uniform)),
    })
}

/// What a compute encoder has set so far.
#[derive(Default)]
struct Bindings {
    pipeline: u64,
    buffers: HashMap<usize, BoundBuffer>,
    textures: HashMap<usize, (u64, usize)>,
    samplers: HashMap<usize, u64>,
    shared_bytes: HashMap<usize, usize>,
    region: Option<BoundBuffer>,
}

/// Runs recorded compute actions; Metal's context must be current.
pub(super) fn execute_compute_actions(state: &mut GlesState, actions: &[ComputeAction]) {
    let mut bindings = Bindings::default();
    for action in actions {
        match action {
            ComputeAction::SetPipeline(handle) => bindings.pipeline = *handle,
            ComputeAction::SetBuffer { index, binding } => {
                update_buffer_slot(&mut bindings.buffers, *index, binding.clone());
            }
            ComputeAction::SetBufferOffset { index, offset } => {
                update_buffer_offset(&mut bindings.buffers, *index, *offset);
            }
            ComputeAction::SetSharedMemory { index, length } => {
                bindings.shared_bytes.insert(*index, *length);
            }
            ComputeAction::SetTexture {
                index,
                handle,
                texture_type,
            } => {
                bindings.textures.insert(*index, (*handle, *texture_type));
            }
            ComputeAction::SetSampler { index, handle } => {
                bindings.samplers.insert(*index, *handle);
            }
            ComputeAction::SetStageInRegion(region) => bindings.region = Some(region.clone()),
            ComputeAction::Dispatch { threads, per_group } => run(state, &mut bindings, *threads, *per_group),
            ComputeAction::DispatchFromBuffer { counts, per_group } => {
                state.sync_writes(GL_COMMAND_BARRIER_BIT | GL_BUFFER_UPDATE_BARRIER_BIT);
                if let Some(threads) = threads_from(state, *counts, *per_group) {
                    run(state, &mut bindings, threads, *per_group);
                }
            }
            ComputeAction::DispatchThreadsFromBuffer { counts } => {
                if let Some((threads, per_group)) = threads_and_group_from(state, *counts) {
                    run(state, &mut bindings, threads, per_group);
                }
            }
            ComputeAction::MemoryBarrier => state.sync_writes(u32::MAX),
        }
    }
}

fn run(state: &mut GlesState, bindings: &mut Bindings, threads: MetalSize, per_group: MetalSize) {
    let grid = [threads.width, threads.height, threads.depth];
    let limits = state.compute_limits;
    let Some(dispatch) = limits.dispatch else {
        return;
    };
    if grid.contains(&0) {
        return;
    }
    let held = state.compute_pipelines.get(&bindings.pipeline);
    let held = held.map(|pipeline| pipeline.function.held.clone()).unwrap_or_default();
    if !held.is_empty() {
        state.sync_writes(GL_BUFFER_UPDATE_BARRIER_BIT);
    }
    let stage = StageBindings {
        buffers: &mut bindings.buffers,
        textures: &mut bindings.textures,
        samplers: &mut bindings.samplers,
    };
    bind_held(state, &held, stage);
    let Some(pipeline) = state.compute_pipelines.get_mut(&bindings.pipeline) else {
        return;
    };
    let texture_format = |index: &usize| format_in(&state.textures, bindings.textures.get(index));
    let group = pipeline.group_size(per_group, &limits);
    let shared_words: Vec<usize> = pipeline
        .function
        .shared_buffers
        .iter()
        .map(|index| bindings.shared_bytes.get(&(*index as usize)).copied().unwrap_or(0))
        .map(|bytes| bytes.div_ceil(WORD_BYTES).max(1))
        .collect();
    let images: Vec<ImageFormat> = pipeline.written_images.iter().map(texture_format).collect();
    let blocks = pipeline.blocks.clone();
    let given = pipeline.stage_in.as_ref();
    let given = given.map(|used| stage_input::bound_for(used, bindings.region.as_ref(), &bindings.buffers));
    let given = given.unwrap_or_default();
    let narrow = |side: usize| u32::try_from(side).unwrap_or(u32::MAX);
    let (grid, group) = (grid.map(narrow), group.map(narrow));
    let counts: [u32; 3] = std::array::from_fn(|axis| grid[axis].div_ceil(group[axis]));
    let mut wrote_images = None;
    for region in regions(grid, group) {
        let shape = Shape {
            group: region.size.map(|side| side as usize),
            shared_words: shared_words.clone(),
            images: images.clone(),
        };
        let held = state.compute_pipelines.get_mut(&bindings.pipeline);
        let Some(program) = held.and_then(|pipeline| pipeline.program(shape)) else {
            continue;
        };
        let mut needed_barriers = 0u32;
        if !blocks.is_empty() {
            needed_barriers |= GL_SHADER_STORAGE_BARRIER_BIT;
        }
        for item in &program.textures {
            needed_barriers |= if item.image_unit.is_some() {
                GL_SHADER_IMAGE_ACCESS_BARRIER_BIT
            } else {
                GL_TEXTURE_FETCH_BARRIER_BIT
            };
        }
        state.sync_writes(needed_barriers);
        let thread_base = std::array::from_fn(|axis| region.base[axis] * group[axis]);
        unsafe {
            opengl::glUseProgram(program.name);
            let named = [group, counts, region.base, thread_base];
            let told = program.group_locations.into_iter().zip(named);
            for (location, [x, y, z]) in told.chain([(program.grid_location, grid)]) {
                if location >= 0 {
                    glUniform3ui(location, x, y, z);
                }
            }
        }
        for (slot, (block, &start)) in blocks.iter().zip(&program.start_locations).enumerate() {
            // Without a buffer it reads zeros, not what the kernel before had there.
            let nothing = BoundBuffer::InlineBytes(Vec::new());
            let own = given.iter().find(|(slot, _)| *slot == block.metal_index);
            let bound = own
                .map(|(_, bound)| bound)
                .or_else(|| bindings.buffers.get(&block.metal_index))
                .unwrap_or(&nothing);
            let first_word = bind_storage(state, slot, block.binding_point, bound, &limits);
            if start >= 0 {
                unsafe { opengl::glUniform1i(start, first_word as i32) };
            }
        }
        for item in &program.textures {
            match item.image_unit {
                Some(unit) => {
                    if let Some((handle, _)) = bindings.textures.get(&item.metal_index) {
                        refresh(state, *handle);
                    }
                    bind_written_image(state, bindings.textures.get(&item.metal_index), item, unit);
                }
                None => bind_texture(state, item, &bindings.textures, &bindings.samplers),
            }
        }
        unsafe {
            dispatch(region.count[0], region.count[1], region.count[2]);
            opengl::glUseProgram(0);
        }
        if !blocks.is_empty() {
            state.note_buffer_shader_write();
        }
        if program.textures.iter().any(|item| item.image_unit.is_some()) {
            state.note_image_shader_write();
            wrote_images = Some(program);
        }
    }
    let written_items = wrote_images.iter().flat_map(|program| &program.textures);
    for item in written_items.filter(|item| item.image_unit.is_some()) {
        if let Some((handle, _)) = bindings.textures.get(&item.metal_index) {
            written(state, *handle);
        }
    }
}

/// Binds a buffer for reading and writing, and says at which word of what is bound it starts.
///
/// Metal may start one at any word. OpenGL starts at the allowed place before that.
pub(super) fn bind_storage(
    state: &mut GlesState,
    slot: usize,
    binding_point: u32,
    bound: &BoundBuffer,
    limits: &ComputeLimits,
) -> usize {
    let bind = |name: u32, offset: usize, size: usize| unsafe {
        glBindBufferRange(
            GL_SHADER_STORAGE_BUFFER,
            binding_point,
            name,
            offset as isize,
            size as isize,
        );
    };
    match bound {
        BoundBuffer::DeviceBuffer {
            handle,
            offset,
            total_length,
            ..
        } => {
            let beyond = offset % limits.storage_alignment;
            let allowed = offset - beyond;
            match state.buffers.get(handle) {
                Some(buffer) if total_length > offset => bind(buffer.gl_name, allowed, total_length - allowed),
                _ => {}
            }
            beyond / WORD_BYTES
        }
        BoundBuffer::InlineBytes(bytes) => {
            let scratch = state.scratch_ubo(slot);
            let mut padded = bytes.clone();
            padded.resize(bytes.len().max(SMALLEST_INLINE_BUFFER), 0);
            unsafe {
                opengl::glBindBuffer(GL_SHADER_STORAGE_BUFFER, scratch);
                glBufferData(
                    GL_SHADER_STORAGE_BUFFER,
                    padded.len() as isize,
                    padded.as_ptr(),
                    GL_DYNAMIC_DRAW,
                );
            }
            bind(scratch, 0, padded.len());
            0
        }
    }
}
