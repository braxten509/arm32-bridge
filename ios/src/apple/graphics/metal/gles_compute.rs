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
use super::constants::pixel_format_info;
use super::draws_from_buffers::threads_from;
use super::gles_backend::{BoundBlockInfo, BoundTextureInfo, GlesState};
use super::gles_draw::{update_buffer_offset, update_buffer_slot};
use super::gles_held::{bind_held, StageBindings};
use super::gles_samplers::bind_texture;
use super::gles_shaders::{compile_and_link_compute_program, find_textures, uniform_location};
use super::gles_symbols::{
    glBindBufferRange, glBufferData, glDeleteProgram, glUniform3ui, GL_DYNAMIC_DRAW, GL_SHADER_STORAGE_BUFFER,
    GL_TEXTURE_TWO_DIMENSIONAL,
};
use super::gles_views::{refresh, written};
use super::MetalSize;
use crate::apple::graphics::metal_shaders::{
    ResourceKind, ShaderStage, TranslatedFunction, GRID_GUARD_LINE, GROUP_SIZE_LINE, SHARED_WORDS, STORAGE_START,
};
use crate::apple::graphics::opengl::{self, Enum};

const GL_ALL_BARRIER_BITS: u32 = 0xFFFF_FFFF;
const GL_WRITE_ONLY: Enum = 0x88B9;
const GL_MAX_COMPUTE_GROUP_SIZE: Enum = 0x91BF;
const GL_MAX_COMPUTE_GROUP_THREADS: Enum = 0x90EB;
const GL_STORAGE_OFFSET_ALIGNMENT: Enum = 0x90DF;
const GL_RGBA8: Enum = 0x8058;
/// What every OpenGL ES 3.1 chip offers.
const LEAST_GROUP_SIZE: [usize; 3] = [128, 128, 64];
const LEAST_GROUP_THREADS: usize = 128;
const WORD_BYTES: usize = 4;
const SMALLEST_INLINE_BUFFER: usize = 16;
const GRID_SIZE: &str = "grid_size";
/// The whole grid as translated shaders ask for it; OpenGL only counts whole groups.
const WHOLE_GROUPS_TEXT: &str = "(gl_NumWorkGroups * gl_WorkGroupSize)";

/// How large a thread group the graphics chip can run.
#[derive(Clone, Copy)]
pub(super) struct ComputeLimits {
    group_size: [usize; 3],
    pub(super) group_threads: usize,
    storage_alignment: usize,
    /// The addresses of the calls that run kernels, where the chip has them.
    dispatch: Option<unsafe extern "C" fn(u32, u32, u32)>,
    barrier: Option<unsafe extern "C" fn(u32)>,
    bind_image: Option<BindImage>,
}

type BindImage = unsafe extern "C" fn(u32, u32, i32, u8, i32, Enum, Enum);

impl Default for ComputeLimits {
    fn default() -> Self {
        Self {
            group_size: LEAST_GROUP_SIZE,
            group_threads: LEAST_GROUP_THREADS,
            storage_alignment: 256,
            dispatch: None,
            barrier: None,
            bind_image: None,
        }
    }
}

impl ComputeLimits {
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
    images: Vec<Enum>,
}

struct ComputeProgram {
    name: u32,
    textures: Vec<BoundTextureInfo>,
    grid_location: i32,
    /// For each buffer, the uniform that says at which word it starts, or -1.
    start_locations: Vec<i32>,
}

/// A kernel, and the programs built from it so far; `None` marks one that failed.
pub(super) struct CompiledComputePipeline {
    function: TranslatedFunction,
    blocks: Arc<Vec<BoundBlockInfo>>,
    /// The Metal indices of the pictures the kernel writes, in binding order.
    written_images: Vec<usize>,
    /// Whether the kernel can tell how its threads are grouped.
    sees_groups: bool,
    programs: HashMap<Shape, Option<Arc<ComputeProgram>>>,
}

impl CompiledComputePipeline {
    /// Builds the kernel once with the smallest group, so a faulty one is known at once.
    pub(super) fn new(spec: &ComputePipelineSpec) -> Result<Self, String> {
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
            })
            .collect();
        let source = &function.glsl_source;
        let written = function
            .bindings
            .iter()
            .filter(|binding| written_declaration(source, &binding.name).is_some());
        let written_images: Vec<usize> = written.map(|binding| binding.metal_index as usize).collect();
        let without_grid = source.replace(WHOLE_GROUPS_TEXT, GRID_SIZE);
        let sees_groups = ["gl_LocalInvocation", "gl_WorkGroup", "gl_NumWorkGroups", "shared uint"]
            .iter()
            .any(|mark| without_grid.contains(mark));
        let mut pipeline = Self {
            blocks: Arc::new(blocks),
            written_images,
            sees_groups,
            programs: HashMap::new(),
            function,
        };
        let shape = Shape {
            group: [1; 3],
            shared_words: vec![1; pipeline.function.shared_buffers.len()],
            images: vec![GL_RGBA8; pipeline.written_images.len()],
        };
        let program = build(&pipeline.function, &shape)?;
        pipeline.programs.insert(shape, Some(Arc::new(program)));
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
        let build_new = |shape: &Shape| match build(function, shape) {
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
fn build(function: &TranslatedFunction, shape: &Shape) -> Result<ComputeProgram, String> {
    let [width, height, depth] = shape.group;
    let size_line = format!(
        "layout(local_size_x = {width}, local_size_y = {height}, local_size_z = {depth}) in;\n\
         uniform highp uvec3 {GRID_SIZE};"
    );
    let mut source = function
        .glsl_source
        .replace(GROUP_SIZE_LINE, &size_line)
        .replace(WHOLE_GROUPS_TEXT, GRID_SIZE);
    // Threads that wait for each other must all reach the wait, so there none may stop early.
    if !source.contains("barrier(") {
        let guard = format!("if (any(greaterThanEqual(gl_GlobalInvocationID, {GRID_SIZE}))) return;");
        source = source.replace(GRID_GUARD_LINE, &guard);
    }
    for (index, words) in function.shared_buffers.iter().zip(&shape.shared_words) {
        source = source.replace(&format!("{SHARED_WORDS}{index}]"), &format!("{words}]"));
    }
    let written = function.bindings.iter().filter_map(|binding| {
        let declaration = written_declaration(&function.glsl_source, &binding.name)?;
        Some(declaration.to_string())
    });
    for (declaration, &format) in written.zip(&shape.images) {
        if let Some((qualifier, numbers)) = image_qualifier(format) {
            source = source.replace(&declaration, &with_image_format(&declaration, qualifier, numbers));
        }
    }
    let name = compile_and_link_compute_program(&source)?;
    let buffers = function
        .bindings
        .iter()
        .filter(|binding| binding.kind == ResourceKind::Buffer);
    let start_locations = buffers
        .map(|binding| uniform_location(name, &format!("cs_buffer{}{STORAGE_START}", binding.metal_index)))
        .collect();
    Ok(ComputeProgram {
        name,
        start_locations,
        textures: find_textures(name, ShaderStage::Compute, function, &mut 0),
        grid_location: uniform_location(name, GRID_SIZE),
    })
}

/// The line that declares `name` as a picture the shader writes.
pub(super) fn written_declaration<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let ending = format!(" {name};");
    source
        .lines()
        .find(|line| line.contains("writeonly uniform ") && line.ends_with(&ending))
}

/// The declaration with another pixel format, if the shader writes that kind of number.
fn with_image_format(declaration: &str, qualifier: &str, numbers: Numbers) -> String {
    let shader_writes = if declaration.contains(" iimage") {
        Numbers::Signed
    } else if declaration.contains(" uimage") {
        Numbers::Unsigned
    } else {
        Numbers::Real
    };
    let start = "layout(";
    match declaration.strip_prefix(start).and_then(|rest| rest.split_once(',')) {
        Some((_, rest)) if numbers == shader_writes => format!("{start}{qualifier},{rest}"),
        _ => declaration.to_string(),
    }
}

/// What a picture's channels hold, which the kernel's declaration has to agree with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbers {
    Real,
    Signed,
    Unsigned,
}

/// The GLSL name of a picture format OpenGL ES 3.1 can write, and what it holds.
fn image_qualifier(format: Enum) -> Option<(&'static str, Numbers)> {
    Some(match format {
        0x8814 => ("rgba32f", Numbers::Real),
        0x881A => ("rgba16f", Numbers::Real),
        0x822E => ("r32f", Numbers::Real),
        GL_RGBA8 => ("rgba8", Numbers::Real),
        0x8F97 => ("rgba8_snorm", Numbers::Real),
        0x8D82 => ("rgba32i", Numbers::Signed),
        0x8D88 => ("rgba16i", Numbers::Signed),
        0x8D8E => ("rgba8i", Numbers::Signed),
        0x8235 => ("r32i", Numbers::Signed),
        0x8D70 => ("rgba32ui", Numbers::Unsigned),
        0x8D76 => ("rgba16ui", Numbers::Unsigned),
        0x8D7C => ("rgba8ui", Numbers::Unsigned),
        0x8236 => ("r32ui", Numbers::Unsigned),
        _ => return None,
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
            ComputeAction::Dispatch { threads, per_group } => run(state, &mut bindings, *threads, *per_group),
            ComputeAction::DispatchFromBuffer { counts, per_group } => {
                if let Some(threads) = threads_from(state, *counts, *per_group) {
                    run(state, &mut bindings, threads, *per_group);
                }
            }
        }
    }
}

fn run(state: &mut GlesState, bindings: &mut Bindings, threads: MetalSize, per_group: MetalSize) {
    let grid = [threads.width, threads.height, threads.depth];
    let limits = state.compute_limits;
    let (Some(dispatch), Some(barrier)) = (limits.dispatch, limits.barrier) else {
        return;
    };
    if grid.contains(&0) {
        return;
    }
    let held = state.compute_pipelines.get(&bindings.pipeline);
    let held = held.map(|pipeline| pipeline.function.held.clone()).unwrap_or_default();
    let stage = StageBindings {
        buffers: &mut bindings.buffers,
        textures: &mut bindings.textures,
        samplers: &mut bindings.samplers,
    };
    bind_held(state, &held, stage);
    let Some(pipeline) = state.compute_pipelines.get_mut(&bindings.pipeline) else {
        return;
    };
    let texture_format = |index: &usize| {
        let texture = bindings.textures.get(index);
        let texture = texture.and_then(|(handle, _)| state.textures.get(handle));
        texture.map_or(GL_RGBA8, |texture| pixel_format_info(texture.pixel_format).gl_internal)
    };
    let shape = Shape {
        group: pipeline.group_size(per_group, &limits),
        shared_words: pipeline
            .function
            .shared_buffers
            .iter()
            .map(|index| bindings.shared_bytes.get(&(*index as usize)).copied().unwrap_or(0))
            .map(|bytes| bytes.div_ceil(WORD_BYTES).max(1))
            .collect(),
        images: pipeline.written_images.iter().map(texture_format).collect(),
    };
    let group = shape.group;
    let blocks = pipeline.blocks.clone();
    let Some(program) = pipeline.program(shape) else {
        return;
    };
    unsafe {
        opengl::glUseProgram(program.name);
        if program.grid_location >= 0 {
            let [width, height, depth] = grid.map(|side| u32::try_from(side).unwrap_or(u32::MAX));
            glUniform3ui(program.grid_location, width, height, depth);
        }
    }
    for (slot, (block, &start)) in blocks.iter().zip(&program.start_locations).enumerate() {
        // Without a buffer it reads zeros, not what the kernel before had there.
        let nothing = BoundBuffer::InlineBytes(Vec::new());
        let bound = bindings.buffers.get(&block.metal_index).unwrap_or(&nothing);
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
    let counts = [0, 1, 2].map(|axis| grid[axis].div_ceil(group[axis]) as u32);
    unsafe {
        dispatch(counts[0], counts[1], counts[2]);
        barrier(GL_ALL_BARRIER_BITS);
        opengl::glUseProgram(0);
    }
    for item in program.textures.iter().filter(|item| item.image_unit.is_some()) {
        if let Some((handle, _)) = bindings.textures.get(&item.metal_index) {
            written(state, *handle);
        }
    }
    state.turned_draws.forget_all();
    state.held_copies.forget_all();
}

/// Binds a buffer for reading and writing, and says at which word of what is bound it starts.
///
/// Metal may start one at any word. OpenGL starts at the allowed place before that.
fn bind_storage(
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

/// Binds level 0 of a texture to image unit `unit` for the kernel to write.
fn bind_written_image(state: &GlesState, slot: Option<&(u64, usize)>, item: &BoundTextureInfo, unit: u32) {
    let Some(texture) = slot.and_then(|(handle, _)| state.textures.get(handle)) else {
        return;
    };
    let Some(bind) = state.compute_limits.bind_image else {
        return;
    };
    // All layers of a cube, array or 3D texture are bound at once.
    let layered = u8::from(texture.target != GL_TEXTURE_TWO_DIMENSIONAL);
    let format = pixel_format_info(texture.pixel_format).gl_internal;
    let format = image_qualifier(format).map_or(GL_RGBA8, |_| format);
    unsafe {
        bind(unit, texture.gl_name, 0, layered, 0, GL_WRITE_ONLY, format);
        if item.levels_location >= 0 {
            opengl::glUniform1i(item.levels_location, texture.levels);
        }
    }
}
