//! Tells a game which of its draws can be seen (`setVisibilityResultMode:offset:`) on OpenGL ES.
//!
//! Boolean queries use `GL_ANY_SAMPLES_PASSED`. Counting queries use exact hardware
//! `GL_SAMPLES_PASSED` when the driver supports it, else a lazily compiled GLES 3.1/3.2 early-depth
//! fragment atomic counter (`GL_ATOMIC_COUNTER_BUFFER` or `GL_SHADER_STORAGE_BUFFER`), and fall
//! back honestly to `GL_ANY_SAMPLES_PASSED` (0 or 1, never a fabricated 4096) when neither applies.
//!
//! Used by `super::{gles_backend, gles_draw, gles_indexed_draw}`. Uses `super::{gles_compute,
//! gles_shaders, gles_symbols}`, `crate::apple::graphics::{metal_shaders, opengl}`.
//!
//! Main parts, in order: `VisibilityTarget`, `Visibility` capability probe and stretch tracking,
//! `counting_draw_pipeline` / `end_draw`, and `write_answers` with per-offset accumulation.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::gles_backend::{CompiledRenderPipeline, GlesState};
use super::gles_compute::{GL_BUFFER_UPDATE_BARRIER_BIT, GL_SHADER_STORAGE_BARRIER_BIT};
use super::gles_shaders::build_counting_render_pipeline;
use super::gles_symbols::{
    glBeginQuery, glBindBufferRange, glBufferData, glBufferSubData, glDeleteProgram, glDeleteQueries, glEndQuery,
    glGenBuffers, glGenQueries, glGetQueryObjectuiv, GL_ARRAY_BUFFER, GL_DYNAMIC_DRAW, GL_MAP_READ_BIT,
    GL_SHADER_STORAGE_BUFFER,
};
use crate::apple::graphics::metal_shaders::has_name;
use crate::apple::graphics::opengl::{self, Enum};

const GL_SAMPLES_PASSED: Enum = 0x8914;
const GL_QUERY_COUNTER_BITS: Enum = 0x8864;
const GL_ANY_SAMPLES_PASSED: Enum = 0x8C2F;
const GL_QUERY_RESULT: Enum = 0x8866;
const GL_ATOMIC_COUNTER_BUFFER: Enum = 0x92C0;
const GL_ATOMIC_COUNTER_BARRIER_BIT: u32 = 0x0000_1000;
const GL_MAX_FRAGMENT_ATOMIC_COUNTERS: Enum = 0x92D6;
const GL_MAX_FRAGMENT_SHADER_STORAGE_BLOCKS: Enum = 0x90DA;
const GL_MAX_COMBINED_SHADER_STORAGE_BLOCKS: Enum = 0x90DC;
const ANSWER_BYTES: usize = 8;
const INITIAL_COUNTER_SLOTS: usize = 256;

/// Where the answer about the draws that follow goes.
#[derive(Clone, Copy, Debug)]
pub(super) struct VisibilityTarget {
    pub buffer: u64,
    pub offset: usize,
    /// Whether the game wants a number of pixels instead of yes or no.
    pub counting: bool,
}

#[derive(Clone, Copy, Debug)]
struct CountingCaps {
    samples_passed: bool,
    fragment_atomic_counters: u32,
    fragment_ssbo_limit: u32,
    combined_ssbo_limit: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CounterKind {
    AtomicCounter,
    StorageBuffer(u32),
}

struct CountingVariant {
    pipeline: Arc<CompiledRenderPipeline>,
    kind: CounterKind,
}

enum AskedStretch {
    Query {
        query: u32,
        target: VisibilityTarget,
        exact_query: bool,
    },
    ShaderCounter {
        slot: usize,
        target: VisibilityTarget,
        fallback_queries: Vec<u32>,
    },
}

/// The visibility queries and cached counting shader variants owned by `GlesState`.
#[derive(Default)]
pub(super) struct Visibility {
    caps: Option<CountingCaps>,
    asked: Vec<AskedStretch>,
    active_query: Option<Enum>,
    active_counter_index: Option<usize>,
    active_fallback_query: bool,
    counter_buffer: u32,
    counter_slot_stride: usize,
    counter_capacity: usize,
    counter_slots_used: usize,
    counting_variants: HashMap<(u64, usize), Option<CountingVariant>>,
}

impl Visibility {
    /// Probes counting capabilities once on the current GLES context.
    fn capabilities(&mut self, version: (i32, i32)) -> CountingCaps {
        if let Some(caps) = self.caps {
            return caps;
        }
        let samples_passed = probe_samples_passed();
        let query_u32 = |name: Enum| {
            let mut value = 0i32;
            unsafe { opengl::glGetIntegerv(name, &mut value) };
            u32::try_from(value).unwrap_or(0)
        };
        let (fragment_atomic_counters, fragment_ssbo_limit, combined_ssbo_limit) = if version >= (3, 1) {
            (
                query_u32(GL_MAX_FRAGMENT_ATOMIC_COUNTERS),
                query_u32(GL_MAX_FRAGMENT_SHADER_STORAGE_BLOCKS),
                query_u32(GL_MAX_COMBINED_SHADER_STORAGE_BLOCKS),
            )
        } else {
            (0, 0, 0)
        };
        let caps = CountingCaps {
            samples_passed,
            fragment_atomic_counters,
            fragment_ssbo_limit,
            combined_ssbo_limit,
        };
        self.caps = Some(caps);
        caps
    }

    /// Asks about the draws from here on, or about none.
    pub(super) fn begin(&mut self, target: Option<VisibilityTarget>, version: (i32, i32), storage_alignment: usize) {
        self.end();
        let Some(target) = target else { return };
        if !target.counting {
            let query = start_gl_query(GL_ANY_SAMPLES_PASSED);
            self.asked.push(AskedStretch::Query {
                query,
                target,
                exact_query: false,
            });
            self.active_query = Some(GL_ANY_SAMPLES_PASSED);
            return;
        }
        let caps = self.capabilities(version);
        if caps.samples_passed {
            let query = start_gl_query(GL_SAMPLES_PASSED);
            self.asked.push(AskedStretch::Query {
                query,
                target,
                exact_query: true,
            });
            self.active_query = Some(GL_SAMPLES_PASSED);
            return;
        }
        let can_shader_count =
            version >= (3, 1) && (caps.fragment_atomic_counters >= 1 || caps.fragment_ssbo_limit >= 1);
        if can_shader_count {
            let stride = if caps.fragment_atomic_counters >= 1 {
                4
            } else {
                storage_alignment.max(4)
            };
            self.ensure_counter_buffer(stride);
            if self.counter_slots_used < self.counter_capacity {
                let slot = self.counter_slots_used;
                self.counter_slots_used += 1;
                let stretch_index = self.asked.len();
                self.asked.push(AskedStretch::ShaderCounter {
                    slot,
                    target,
                    fallback_queries: Vec::new(),
                });
                self.active_counter_index = Some(stretch_index);
                return;
            }
        }
        let query = start_gl_query(GL_ANY_SAMPLES_PASSED);
        self.asked.push(AskedStretch::Query {
            query,
            target,
            exact_query: false,
        });
        self.active_query = Some(GL_ANY_SAMPLES_PASSED);
    }

    /// Must run before the pass's targets are left.
    pub(super) fn end(&mut self) {
        self.end_draw();
        if let Some(gl_target) = self.active_query.take() {
            unsafe { glEndQuery(gl_target) };
        }
        self.active_counter_index = None;
    }

    /// Reports whether the active stretch counts passing samples via a fragment atomic shader variant.
    pub(super) fn is_shader_counting(&self) -> bool {
        self.active_counter_index.is_some()
    }

    /// Ends any per-draw boolean fallback query opened for a draw inside a shader-counting stretch.
    pub(super) fn end_draw(&mut self) {
        if std::mem::take(&mut self.active_fallback_query) {
            unsafe { glEndQuery(GL_ANY_SAMPLES_PASSED) };
        }
    }

    /// Deletes cached counting shader variants when a render pipeline is destroyed.
    pub(super) fn forget_pipeline(&mut self, handle: u64) {
        let doomed: Vec<_> = self
            .counting_variants
            .keys()
            .filter(|(pipeline_handle, _)| *pipeline_handle == handle)
            .copied()
            .collect();
        for key in doomed {
            if let Some(Some(variant)) = self.counting_variants.remove(&key) {
                if variant.pipeline.program != 0 {
                    unsafe { glDeleteProgram(variant.pipeline.program) };
                }
            }
        }
    }

    fn ensure_counter_buffer(&mut self, stride: usize) {
        if self.counter_buffer != 0 {
            return;
        }
        let mut buffer = 0u32;
        let total = INITIAL_COUNTER_SLOTS * stride;
        let zeros = vec![0u8; total];
        unsafe {
            glGenBuffers(1, &mut buffer);
            opengl::glBindBuffer(GL_ARRAY_BUFFER, buffer);
            glBufferData(GL_ARRAY_BUFFER, total as isize, zeros.as_ptr(), GL_DYNAMIC_DRAW);
            opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
        }
        self.counter_buffer = buffer;
        self.counter_slot_stride = stride;
        self.counter_capacity = INITIAL_COUNTER_SLOTS;
    }
}

/// Switches a draw onto its cached early-Z atomic-counting shader variant when shader counting is active.
///
/// If the pipeline cannot safely force `early_fragment_tests` (for example it uses `discard`,
/// writes `gl_FragDepth` or `gl_SampleMask`, uses `alpha_to_coverage`, or lacks MSAA ES 3.2
/// support), opens a per-draw `GL_ANY_SAMPLES_PASSED` fallback query and returns `None` so the
/// original pipeline runs.
pub(super) fn begin_counting_draw(
    state: &mut GlesState,
    pipeline_handle: u64,
    pipeline: &Arc<CompiledRenderPipeline>,
    pass_samples: usize,
) -> Option<Arc<CompiledRenderPipeline>> {
    let stretch_index = state.visibility.active_counter_index?;
    let slot = match state.visibility.asked.get(stretch_index)? {
        AskedStretch::ShaderCounter { slot, .. } => *slot,
        AskedStretch::Query { .. } => return None,
    };
    let sample_key = pass_samples.max(1);
    let version = (state.gles_major, state.gles_minor);
    let caps = state.visibility.capabilities(version);
    let key = (pipeline_handle, sample_key);
    if !state.visibility.counting_variants.contains_key(&key) {
        let built = build_variant(pipeline, version, state.unit_limits, sample_key, caps);
        state.visibility.counting_variants.insert(key, built);
    }
    let counter_buffer = state.visibility.counter_buffer;
    let slot_stride = state.visibility.counter_slot_stride;
    if let Some(Some(variant)) = state.visibility.counting_variants.get(&key) {
        let offset = (slot * slot_stride) as isize;
        match variant.kind {
            CounterKind::AtomicCounter => unsafe {
                glBindBufferRange(GL_ATOMIC_COUNTER_BUFFER, 0, counter_buffer, offset, 4);
            },
            CounterKind::StorageBuffer(binding) => unsafe {
                glBindBufferRange(GL_SHADER_STORAGE_BUFFER, binding, counter_buffer, offset, 4);
            },
        }
        return Some(variant.pipeline.clone());
    }
    // Honest fallback for shaders that cannot force early_fragment_tests.
    let query = start_gl_query(GL_ANY_SAMPLES_PASSED);
    if let Some(AskedStretch::ShaderCounter { fallback_queries, .. }) = state.visibility.asked.get_mut(stretch_index) {
        fallback_queries.push(query);
    }
    state.visibility.active_fallback_query = true;
    None
}

/// Puts the accumulated answers of the pass that just ended into the game's buffers.
pub(super) fn write_answers(state: &mut GlesState) {
    let stretches = std::mem::take(&mut state.visibility.asked);
    let slots_used = std::mem::take(&mut state.visibility.counter_slots_used);
    if stretches.is_empty() {
        return;
    }
    let counter_values = if slots_used > 0 && state.visibility.counter_buffer != 0 {
        read_and_zero_counters(state, slots_used)
    } else {
        Vec::new()
    };
    let mut totals: BTreeMap<(u64, usize), (bool, u64)> = BTreeMap::new();
    for stretch in stretches {
        match stretch {
            AskedStretch::Query {
                query,
                target,
                exact_query,
            } => {
                let value = read_and_delete_query(query);
                let contribution = if exact_query {
                    u64::from(value)
                } else {
                    u64::from(value != 0)
                };
                accumulate(&mut totals, target, contribution);
            }
            AskedStretch::ShaderCounter {
                slot,
                target,
                fallback_queries,
            } => {
                let mut total = u64::from(counter_values.get(slot).copied().unwrap_or(0));
                for query in fallback_queries {
                    let seen = read_and_delete_query(query);
                    total = total.saturating_add(u64::from(seen != 0));
                }
                accumulate(&mut totals, target, total);
            }
        }
    }
    for ((buffer_handle, offset), (counting, value)) in totals {
        let answer = if counting { value } else { u64::from(value != 0) };
        let Some(buffer) = state.buffers.get(&buffer_handle) else {
            continue;
        };
        if offset + ANSWER_BYTES > buffer.length {
            continue;
        }
        let bytes = answer.to_le_bytes();
        unsafe {
            opengl::glBindBuffer(GL_ARRAY_BUFFER, buffer.gl_name);
            glBufferSubData(GL_ARRAY_BUFFER, offset as isize, bytes.len() as isize, bytes.as_ptr());
            opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
        }
        state.held_copies.update(buffer_handle, offset, &bytes);
    }
}

fn accumulate(totals: &mut BTreeMap<(u64, usize), (bool, u64)>, target: VisibilityTarget, value: u64) {
    let entry = totals
        .entry((target.buffer, target.offset))
        .or_insert((target.counting, 0));
    entry.0 = entry.0 || target.counting;
    entry.1 = entry.1.saturating_add(value);
}

fn start_gl_query(target: Enum) -> u32 {
    let mut query = 0u32;
    unsafe {
        glGenQueries(1, &mut query);
        glBeginQuery(target, query);
    }
    query
}

fn read_and_delete_query(query: u32) -> u32 {
    let mut value = 0u32;
    unsafe {
        glGetQueryObjectuiv(query, GL_QUERY_RESULT, &mut value);
        glDeleteQueries(1, &query);
    }
    value
}

fn read_and_zero_counters(state: &mut GlesState, slots_used: usize) -> Vec<u32> {
    let stride = state.visibility.counter_slot_stride.max(4);
    let total_bytes = slots_used * stride;
    let buffer = state.visibility.counter_buffer;
    state
        .compute_limits
        .memory_barrier(GL_ATOMIC_COUNTER_BARRIER_BIT | GL_SHADER_STORAGE_BARRIER_BIT | GL_BUFFER_UPDATE_BARRIER_BIT);
    let mut results = vec![0u32; slots_used];
    unsafe {
        opengl::glBindBuffer(GL_ARRAY_BUFFER, buffer);
        let mapped = opengl::glMapBufferRange(GL_ARRAY_BUFFER, 0, total_bytes as isize, GL_MAP_READ_BIT);
        if mapped != 0 {
            let bytes = std::slice::from_raw_parts(mapped as *const u8, total_bytes);
            for (slot, output) in results.iter_mut().enumerate() {
                let start = slot * stride;
                *output = u32::from_le_bytes([bytes[start], bytes[start + 1], bytes[start + 2], bytes[start + 3]]);
            }
            opengl::glUnmapBuffer(GL_ARRAY_BUFFER);
        }
        let zeros = vec![0u8; total_bytes];
        glBufferSubData(GL_ARRAY_BUFFER, 0, total_bytes as isize, zeros.as_ptr());
        opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
    }
    results
}

fn probe_samples_passed() -> bool {
    let Some(address) = opengl::core_function("glGetQueryiv") else {
        return false;
    };
    let get_query_iv: unsafe extern "C" fn(Enum, Enum, *mut i32) = unsafe { std::mem::transmute(address) };
    // Clear any stale GL error before probing `GL_SAMPLES_PASSED`.
    while unsafe { opengl::glGetError() } != 0 {}
    let mut bits = 0i32;
    unsafe { get_query_iv(GL_SAMPLES_PASSED, GL_QUERY_COUNTER_BITS, &mut bits) };
    let error = unsafe { opengl::glGetError() };
    error == 0 && bits > 0
}

fn build_variant(
    pipeline: &CompiledRenderPipeline,
    version: (i32, i32),
    limits: super::gles_shaders::UnitLimits,
    pass_samples: usize,
    caps: CountingCaps,
) -> Option<CountingVariant> {
    if !pipeline.rasterization_enabled || pipeline.alpha_to_coverage || version < (3, 1) {
        return None;
    }
    let msaa = pass_samples > 1;
    if msaa && version < (3, 2) {
        return None;
    }
    let spec = pipeline.counting_spec.as_deref()?;
    let (compiled, kind) =
        build_counting_render_pipeline(spec, version, limits, msaa, |fragment, vertex_ssbos, fragment_ssbos| {
            if has_name(fragment, "discard")
                || has_name(fragment, "gl_FragDepth")
                || has_name(fragment, "gl_SampleMask")
            {
                return None;
            }
            let kind = if caps.fragment_atomic_counters >= 1 {
                CounterKind::AtomicCounter
            } else if fragment_ssbos < caps.fragment_ssbo_limit
                && vertex_ssbos + fragment_ssbos < caps.combined_ssbo_limit
            {
                CounterKind::StorageBuffer(vertex_ssbos + fragment_ssbos)
            } else {
                return None;
            };
            inject_counter_glsl(fragment, kind, msaa).then_some(kind)
        })?;
    Some(CountingVariant {
        pipeline: Arc::new(compiled),
        kind,
    })
}

fn inject_counter_glsl(fragment: &mut String, kind: CounterKind, msaa: bool) -> bool {
    let Some(main_position) = fragment.find("void main") else {
        return false;
    };
    let Some(open_brace_offset) = fragment[main_position..].find('{') else {
        return false;
    };
    let body_insert = main_position + open_brace_offset + 1;
    let increment = match (kind, msaa) {
        (CounterKind::AtomicCounter, false) => {
            "\n    if (!gl_HelperInvocation) { atomicCounterIncrement(metal_visibility_counter); }\n"
        }
        (CounterKind::AtomicCounter, true) => {
            "\n    if (!gl_HelperInvocation) { int metal_vis_n = bitCount(gl_SampleMaskIn[0]); for (int metal_vis_i = 0; metal_vis_i < metal_vis_n; ++metal_vis_i) { atomicCounterIncrement(metal_visibility_counter); } }\n"
        }
        (CounterKind::StorageBuffer(_), false) => {
            "\n    if (!gl_HelperInvocation) { atomicAdd(metal_visibility_counter.count, 1u); }\n"
        }
        (CounterKind::StorageBuffer(_), true) => {
            "\n    if (!gl_HelperInvocation) { atomicAdd(metal_visibility_counter.count, uint(bitCount(gl_SampleMaskIn[0]))); }\n"
        }
    };
    fragment.insert_str(body_insert, increment);

    let mut header_end = 0usize;
    for line in fragment.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#version") || trimmed.starts_with("#extension") {
            header_end += line.len();
        } else {
            break;
        }
    }
    let early_tests = if fragment.contains("early_fragment_tests") {
        ""
    } else {
        "layout(early_fragment_tests) in;\n"
    };
    let declaration = match kind {
        CounterKind::AtomicCounter => {
            format!("{early_tests}layout(binding = 0, offset = 0) uniform atomic_uint metal_visibility_counter;\n")
        }
        CounterKind::StorageBuffer(binding) => {
            format!(
                "{early_tests}layout(std430, binding = {binding}) buffer MetalVisibilityCounter {{ uint count; }} metal_visibility_counter;\n"
            )
        }
    };
    fragment.insert_str(header_end, &declaration);
    true
}
