//! OpenGL ES 1.1 fallback translation for `GL_APPLE_framebuffer_multisample`.
//!
//! Used by `super::{extensions, framebuffers, mod}` and `crate::apple::graphics::eagl::context`
//! when an OpenGL ES 1.1 game calls `GL_APPLE_framebuffer_multisample` entry points or tears down
//! an ES 1 context.
//!
//! The extension is not advertised in ES 1, because nothing here gives it real samples. A game that
//! calls it anyway gets single-sample storage, and its resolve is a fixed-function quad copy that
//! keeps only the game's scissor box.
//!
//! Uses `super::{constants, errors, es1, extensions, framebuffers, library}` and
//! `crate::apple::graphics::eagl`.
//!
//! Main parts, in order: per-context binding and scratch-texture state, target and teardown helpers,
//! `storage_multisample`, `resolve_multisample`, and the fixed-function ES 1.1 quad blit.

use std::collections::HashMap;
use std::sync::Mutex;

use super::constants::{
    ATTACHMENT_OBJECT_NAME, ATTACHMENT_OBJECT_TYPE, BLEND, COLOR_ATTACHMENT0, COLOR_WRITEMASK, DITHER,
    DRAW_FRAMEBUFFER, FRAMEBUFFER, NEAREST, POLYGON_OFFSET_FILL, READ_FRAMEBUFFER, RENDERBUFFER, RENDERBUFFER_BINDING,
    RENDERBUFFER_HEIGHT, RENDERBUFFER_WIDTH, RGBA, SAMPLE_ALPHA_TO_COVERAGE, SAMPLE_COVERAGE, UNSIGNED_BYTE,
    VERTEX_ARRAY_BINDING, VIEWPORT,
};
use super::errors::report_error;
use super::es1;
use super::extensions::system_has_extension;
use super::framebuffers::{
    glBindFramebuffer, glBindRenderbuffer, glBindVertexArray, glGetFramebufferAttachmentParameteriv,
    glGetRenderbufferParameteriv, glRenderbufferStorage,
};
use super::library::{
    eglGetCurrentContext, glBindBuffer, glBindTexture, glColorMask, glDisable, glEnable, glGetBooleanv, glGetFloatv,
    glGetIntegerv, glTexImage2D, glTexParameteri, glViewport, Enum,
};
use crate::apple::graphics::eagl;

const INVALID_ENUM: Enum = 0x0500;
const INVALID_VALUE: Enum = 0x0501;
const RENDERBUFFER_ALPHA_SIZE: Enum = 0x8D53;
const FALLBACK_MAX_ACCEPTED_SAMPLES: i32 = 4;
pub(super) const RENDERBUFFER_SAMPLES_APPLE: Enum = 0x8CAB;

const QUAD_CORNERS: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];

/// Every fixed-function ES 1 capability disabled during resolve (scissor is intentionally kept).
const ES1_DISABLED_CAPABILITIES: [Enum; 13] = [
    es1::LIGHTING,
    es1::ALPHA_TEST,
    BLEND,
    es1::DEPTH_TEST,
    es1::STENCIL_TEST,
    es1::CULL_FACE,
    es1::FOG,
    es1::COLOR_LOGIC_OP,
    SAMPLE_ALPHA_TO_COVERAGE,
    es1::SAMPLE_ALPHA_TO_ONE,
    SAMPLE_COVERAGE,
    DITHER,
    POLYGON_OFFSET_FILL,
];

#[derive(Clone, Copy)]
struct ResolveFeatures {
    texture_units: u32,
    clip_planes: u32,
    cube_maps: bool,
    matrix_palette: bool,
    point_size_array: bool,
    vertex_arrays: bool,
}

#[derive(Default)]
struct ContextMultisampleState {
    read_framebuffer: u32,
    draw_framebuffer: u32,
    copy_texture: u32,
    copy_size: (i32, i32),
    copy_format: Enum,
    features: Option<ResolveFeatures>,
}

static STATES: Mutex<Option<HashMap<usize, ContextMultisampleState>>> = Mutex::new(None);

fn with_context_state<Output>(action: impl FnOnce(&mut ContextMultisampleState) -> Output) -> Output {
    let context = unsafe { eglGetCurrentContext() };
    let mut guard = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    action(table.entry(context).or_default())
}

/// Reports whether `context` allocated an internal ES 1 resolve scratch texture.
pub(crate) fn has_copy_texture(context: usize) -> bool {
    if context == 0 {
        return false;
    }
    STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&context))
        .is_some_and(|state| state.copy_texture != 0)
}

/// Removes tracked ES 1 multisample state for a destroyed EGL context and deletes its scratch texture.
pub(crate) fn destroy_context(context: usize, is_current: bool) {
    if context == 0 {
        return;
    }
    let removed = {
        let mut guard = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().and_then(|table| table.remove(&context))
    };
    if is_current {
        if let Some(state) = removed {
            if state.copy_texture != 0 {
                unsafe { es1::glDeleteTextures(1, &state.copy_texture) };
            }
        }
    }
}

/// Records and dispatches `glBindFramebuffer` for ES 1, translating `READ`/`DRAW` targets.
pub(super) fn bind_framebuffer(target: Enum, framebuffer: u32) {
    match target {
        FRAMEBUFFER => {
            with_context_state(|state| {
                state.read_framebuffer = framebuffer;
                state.draw_framebuffer = framebuffer;
            });
            unsafe { glBindFramebuffer(FRAMEBUFFER, framebuffer) };
        }
        DRAW_FRAMEBUFFER => {
            with_context_state(|state| state.draw_framebuffer = framebuffer);
            unsafe { glBindFramebuffer(FRAMEBUFFER, framebuffer) };
        }
        READ_FRAMEBUFFER => {
            with_context_state(|state| state.read_framebuffer = framebuffer);
        }
        _ => unsafe { glBindFramebuffer(target, framebuffer) },
    }
}

/// Runs `action` with `FRAMEBUFFER` temporarily bound to the tracked ES 1 read/draw target.
pub(super) fn with_target<Output>(target: Enum, action: impl FnOnce(Enum) -> Output) -> Output {
    match target {
        READ_FRAMEBUFFER => {
            let (read_framebuffer, draw_framebuffer) =
                with_context_state(|state| (state.read_framebuffer, state.draw_framebuffer));
            if read_framebuffer != draw_framebuffer {
                unsafe { glBindFramebuffer(FRAMEBUFFER, read_framebuffer) };
            }
            let output = action(FRAMEBUFFER);
            if read_framebuffer != draw_framebuffer {
                unsafe { glBindFramebuffer(FRAMEBUFFER, draw_framebuffer) };
            }
            output
        }
        DRAW_FRAMEBUFFER => action(FRAMEBUFFER),
        _ => action(target),
    }
}

/// Clears deleted framebuffer names from the tracked ES 1 read/draw bindings.
pub(super) fn forget_framebuffers(names: &[u32]) {
    with_context_state(|state| {
        for &name in names {
            if state.read_framebuffer == name {
                state.read_framebuffer = 0;
            }
            if state.draw_framebuffer == name {
                state.draw_framebuffer = 0;
            }
        }
    });
}

/// Returns the tracked `GL_READ_FRAMEBUFFER_BINDING_APPLE` for the current ES 1 context.
pub(super) fn read_binding() -> i32 {
    with_context_state(|state| state.read_framebuffer as i32)
}

/// Returns the tracked `GL_DRAW_FRAMEBUFFER_BINDING_APPLE` for the current ES 1 context.
pub(super) fn draw_binding() -> i32 {
    with_context_state(|state| state.draw_framebuffer as i32)
}

/// Returns the honest sample limit (`0`: single-sample backing) for ES 1 fallback storage.
pub(super) fn max_samples() -> i32 {
    0
}

/// Returns the honest sample count (`0`: single-sample backing) for ES 1 renderbuffers.
pub(super) fn current_renderbuffer_samples() -> i32 {
    0
}

/// Allocates single-sample storage if an ES 1 game calls `glRenderbufferStorageMultisampleAPPLE` unasked.
pub(super) fn storage_multisample(target: Enum, samples: i32, format: Enum, width: i32, height: i32) {
    if target != RENDERBUFFER {
        report_error(INVALID_ENUM);
        return;
    }
    if !(0..=FALLBACK_MAX_ACCEPTED_SAMPLES).contains(&samples) || width < 0 || height < 0 {
        report_error(INVALID_VALUE);
        return;
    }
    eagl::replace_storage(target, || unsafe {
        glRenderbufferStorage(target, format, width, height);
    });
}

/// Copies the bound ES 1 `READ_FRAMEBUFFER` into `DRAW_FRAMEBUFFER` while honoring only the scissor box.
pub(super) fn resolve_multisample() {
    let (read_framebuffer, draw_framebuffer, cached_features) =
        with_context_state(|state| (state.read_framebuffer, state.draw_framebuffer, state.features));
    if read_framebuffer == draw_framebuffer {
        return;
    }
    let features = cached_features.unwrap_or_else(|| {
        let probed = unsafe { probe_features() };
        with_context_state(|state| state.features = Some(probed));
        probed
    });
    unsafe {
        glBindFramebuffer(FRAMEBUFFER, read_framebuffer);
        let read_info = renderbuffer_color_info();
        glBindFramebuffer(FRAMEBUFFER, draw_framebuffer);
        let draw_info = renderbuffer_color_info();
        let Some((width, height, has_alpha)) = read_info.or(draw_info) else {
            crate::log!("glResolveMultisampleFramebufferAPPLE (ES 1): no color renderbuffer; nothing copied");
            return;
        };
        let format = if has_alpha { RGBA } else { es1::RGB };
        let (texture, texture_size) = prepare_copy_texture(width, height, format);
        let saved = SavedState::save(&features);
        glBindFramebuffer(FRAMEBUFFER, read_framebuffer);
        glBindTexture(es1::TEXTURE_TWO_DIMENSIONAL, texture);
        es1::glCopyTexSubImage2D(es1::TEXTURE_TWO_DIMENSIONAL, 0, 0, 0, 0, 0, width, height);
        glBindFramebuffer(FRAMEBUFFER, draw_framebuffer);
        draw_resolve_quad((width, height), texture_size, texture, &features);
        saved.restore(&features);
    }
}

unsafe fn probe_features() -> ResolveFeatures {
    let get = |name| {
        let mut value = 0i32;
        unsafe { glGetIntegerv(name, &mut value) };
        value.max(0) as u32
    };
    ResolveFeatures {
        texture_units: get(es1::MAX_TEXTURE_UNITS).clamp(1, 32),
        clip_planes: get(es1::MAX_CLIP_PLANES).min(6),
        cube_maps: system_has_extension("GL_OES_texture_cube_map"),
        matrix_palette: system_has_extension("GL_OES_matrix_palette"),
        point_size_array: system_has_extension("GL_OES_point_size_array"),
        vertex_arrays: system_has_extension("GL_OES_vertex_array_object"),
    }
}

fn capabilities(features: &ResolveFeatures) -> impl Iterator<Item = Enum> {
    ES1_DISABLED_CAPABILITIES
        .into_iter()
        .chain((0..features.clip_planes).map(|plane| es1::CLIP_PLANE0 + plane))
        .chain(features.matrix_palette.then_some(es1::MATRIX_PALETTE))
}

fn extra_arrays(features: &ResolveFeatures) -> impl Iterator<Item = Enum> {
    [es1::COLOR_ARRAY, es1::NORMAL_ARRAY]
        .into_iter()
        .chain(features.point_size_array.then_some(es1::POINT_SIZE_ARRAY))
        .chain(
            features
                .matrix_palette
                .then_some([es1::MATRIX_INDEX_ARRAY, es1::WEIGHT_ARRAY])
                .into_iter()
                .flatten(),
        )
}

unsafe fn renderbuffer_color_info() -> Option<(i32, i32, bool)> {
    let (mut kind, mut name) = (0, 0);
    unsafe {
        glGetFramebufferAttachmentParameteriv(FRAMEBUFFER, COLOR_ATTACHMENT0, ATTACHMENT_OBJECT_TYPE, &mut kind);
        glGetFramebufferAttachmentParameteriv(FRAMEBUFFER, COLOR_ATTACHMENT0, ATTACHMENT_OBJECT_NAME, &mut name);
    }
    if kind as Enum != RENDERBUFFER || name <= 0 {
        return None;
    }
    let (mut previous, mut width, mut height, mut alpha_bits) = (0, 0, 0, 0);
    unsafe {
        glGetIntegerv(RENDERBUFFER_BINDING, &mut previous);
        glBindRenderbuffer(RENDERBUFFER, name as u32);
        glGetRenderbufferParameteriv(RENDERBUFFER, RENDERBUFFER_WIDTH, &mut width);
        glGetRenderbufferParameteriv(RENDERBUFFER, RENDERBUFFER_HEIGHT, &mut height);
        glGetRenderbufferParameteriv(RENDERBUFFER, RENDERBUFFER_ALPHA_SIZE, &mut alpha_bits);
        glBindRenderbuffer(RENDERBUFFER, previous as u32);
    }
    (width > 0 && height > 0).then_some((width, height, alpha_bits > 0))
}

unsafe fn prepare_copy_texture(width: i32, height: i32, format: Enum) -> (u32, (i32, i32)) {
    let size = (
        (width.max(1) as u32).next_power_of_two() as i32,
        (height.max(1) as u32).next_power_of_two() as i32,
    );
    with_context_state(|state| {
        if state.copy_texture == 0 {
            unsafe { es1::glGenTextures(1, &mut state.copy_texture) };
        }
        let texture = state.copy_texture;
        if state.copy_size != size || state.copy_format != format {
            let mut previous_active = 0;
            let mut previous_texture = 0;
            unsafe {
                glGetIntegerv(es1::ACTIVE_TEXTURE, &mut previous_active);
                es1::glActiveTexture(es1::TEXTURE0);
                glGetIntegerv(es1::TEXTURE_BINDING_TWO_DIMENSIONAL, &mut previous_texture);
                glBindTexture(es1::TEXTURE_TWO_DIMENSIONAL, texture);
                glTexImage2D(
                    es1::TEXTURE_TWO_DIMENSIONAL,
                    0,
                    format as i32,
                    size.0,
                    size.1,
                    0,
                    format,
                    UNSIGNED_BYTE,
                    std::ptr::null(),
                );
                glTexParameteri(es1::TEXTURE_TWO_DIMENSIONAL, es1::TEXTURE_MIN_FILTER, NEAREST as i32);
                glTexParameteri(es1::TEXTURE_TWO_DIMENSIONAL, es1::TEXTURE_MAG_FILTER, NEAREST as i32);
                glTexParameteri(
                    es1::TEXTURE_TWO_DIMENSIONAL,
                    es1::TEXTURE_WRAP_HORIZONTAL,
                    es1::CLAMP_TO_EDGE as i32,
                );
                glTexParameteri(
                    es1::TEXTURE_TWO_DIMENSIONAL,
                    es1::TEXTURE_WRAP_VERTICAL,
                    es1::CLAMP_TO_EDGE as i32,
                );
                glBindTexture(es1::TEXTURE_TWO_DIMENSIONAL, previous_texture as u32);
                es1::glActiveTexture(previous_active as Enum);
            }
            state.copy_size = size;
            state.copy_format = format;
        }
        (texture, size)
    })
}

struct SavedArray {
    size: i32,
    kind: i32,
    stride: i32,
    pointer: usize,
    buffer: i32,
}

struct SavedState {
    viewport: [i32; 4],
    color_mask: [u8; 4],
    current_color: [f32; 4],
    vertex_array_object: u32,
    enabled_bits: u64,
    unit_two_dimensional: u32,
    unit_cube: u32,
    unit_coords: u32,
    active_texture: i32,
    client_texture: i32,
    texture_binding: i32,
    texture_env_mode: i32,
    texture_generation: bool,
    matrix_mode: i32,
    matrices: [[f32; 16]; 3],
    array_buffer: i32,
    vertex_enabled: bool,
    vertex_array: SavedArray,
    coord_array: SavedArray,
    other_arrays: u8,
}

impl SavedState {
    unsafe fn save(features: &ResolveFeatures) -> Self {
        let get_int = |name| {
            let mut value = 0i32;
            unsafe { glGetIntegerv(name, &mut value) };
            value
        };
        let is_on = |capability| {
            let mut value = 0u8;
            unsafe { glGetBooleanv(capability, &mut value) };
            value != 0
        };
        let save_array = |size, kind, stride, pointer, buffer| {
            let mut address = 0usize;
            unsafe { es1::glGetPointerv(pointer, &mut address) };
            SavedArray {
                size: get_int(size),
                kind: get_int(kind),
                stride: get_int(stride),
                pointer: address,
                buffer: get_int(buffer),
            }
        };
        let mut viewport = [0i32; 4];
        let mut color_mask = [0u8; 4];
        let mut current_color = [1.0f32; 4];
        let mut matrices = [[0.0f32; 16]; 3];
        let mut texture_env_mode = 0i32;
        unsafe {
            glGetIntegerv(VIEWPORT, viewport.as_mut_ptr());
            glGetBooleanv(COLOR_WRITEMASK, color_mask.as_mut_ptr());
            glGetFloatv(es1::CURRENT_COLOR, current_color.as_mut_ptr());
        }
        let enabled_bits = capabilities(features)
            .enumerate()
            .fold(0u64, |bits, (index, capability)| {
                bits | (u64::from(is_on(capability)) << index)
            });
        let vertex_array_object = if features.vertex_arrays {
            let name = get_int(VERTEX_ARRAY_BINDING) as u32;
            if name != 0 {
                unsafe { glBindVertexArray(0) };
            }
            name
        } else {
            0
        };
        let active_texture = get_int(es1::ACTIVE_TEXTURE);
        let client_texture = get_int(es1::CLIENT_ACTIVE_TEXTURE);
        let (mut unit_two_dimensional, mut unit_cube, mut unit_coords) = (0u32, 0u32, 0u32);
        for unit in 0..features.texture_units {
            unsafe {
                es1::glActiveTexture(es1::TEXTURE0 + unit);
                es1::glClientActiveTexture(es1::TEXTURE0 + unit);
            }
            unit_two_dimensional |= u32::from(is_on(es1::TEXTURE_TWO_DIMENSIONAL)) << unit;
            unit_cube |= u32::from(features.cube_maps && is_on(es1::TEXTURE_CUBE_MAP)) << unit;
            unit_coords |= u32::from(is_on(es1::TEXTURE_COORD_ARRAY)) << unit;
        }
        unsafe {
            es1::glActiveTexture(es1::TEXTURE0);
            es1::glClientActiveTexture(es1::TEXTURE0);
            es1::glGetTexEnviv(es1::TEXTURE_ENV, es1::TEXTURE_ENV_MODE, &mut texture_env_mode);
            for (matrix, name) in
                matrices
                    .iter_mut()
                    .zip([es1::MODELVIEW_MATRIX, es1::PROJECTION_MATRIX, es1::TEXTURE_MATRIX])
            {
                glGetFloatv(name, matrix.as_mut_ptr());
            }
        }
        let other_arrays = extra_arrays(features)
            .enumerate()
            .fold(0u8, |bits, (index, array)| bits | (u8::from(is_on(array)) << index));
        Self {
            viewport,
            color_mask,
            current_color,
            vertex_array_object,
            enabled_bits,
            unit_two_dimensional,
            unit_cube,
            unit_coords,
            active_texture,
            client_texture,
            texture_binding: get_int(es1::TEXTURE_BINDING_TWO_DIMENSIONAL),
            texture_env_mode,
            texture_generation: features.cube_maps && is_on(es1::TEXTURE_GEN_COORDINATES),
            matrix_mode: get_int(es1::MATRIX_MODE),
            matrices,
            array_buffer: get_int(es1::ARRAY_BUFFER_BINDING),
            vertex_enabled: is_on(es1::VERTEX_ARRAY),
            vertex_array: save_array(
                es1::VERTEX_ARRAY_SIZE,
                es1::VERTEX_ARRAY_TYPE,
                es1::VERTEX_ARRAY_STRIDE,
                es1::VERTEX_ARRAY_POINTER,
                es1::VERTEX_ARRAY_BUFFER_BINDING,
            ),
            coord_array: save_array(
                es1::TEXTURE_COORD_ARRAY_SIZE,
                es1::TEXTURE_COORD_ARRAY_TYPE,
                es1::TEXTURE_COORD_ARRAY_STRIDE,
                es1::TEXTURE_COORD_ARRAY_POINTER,
                es1::TEXTURE_COORD_ARRAY_BUFFER_BINDING,
            ),
            other_arrays,
        }
    }

    unsafe fn restore(&self, features: &ResolveFeatures) {
        unsafe {
            es1::glActiveTexture(es1::TEXTURE0);
            es1::glClientActiveTexture(es1::TEXTURE0);
            for (index, capability) in capabilities(features).enumerate() {
                if self.enabled_bits & (1u64 << index) != 0 {
                    glEnable(capability);
                }
            }
            if self.texture_generation {
                glEnable(es1::TEXTURE_GEN_COORDINATES);
            }
            for (index, array) in extra_arrays(features).enumerate() {
                if self.other_arrays & (1u8 << index) != 0 {
                    es1::glEnableClientState(array);
                }
            }
            glBindTexture(es1::TEXTURE_TWO_DIMENSIONAL, self.texture_binding as u32);
            es1::glTexEnvi(es1::TEXTURE_ENV, es1::TEXTURE_ENV_MODE, self.texture_env_mode);
            for (matrix, mode) in self
                .matrices
                .iter()
                .zip([es1::MODELVIEW, es1::PROJECTION, es1::TEXTURE])
            {
                es1::glMatrixMode(mode);
                es1::glLoadMatrixf(matrix.as_ptr());
            }
            es1::glMatrixMode(self.matrix_mode as Enum);
            glBindBuffer(es1::ARRAY_BUFFER, self.vertex_array.buffer as u32);
            es1::glVertexPointer(
                self.vertex_array.size,
                self.vertex_array.kind as Enum,
                self.vertex_array.stride,
                self.vertex_array.pointer,
            );
            if !self.vertex_enabled {
                es1::glDisableClientState(es1::VERTEX_ARRAY);
            }
            glBindBuffer(es1::ARRAY_BUFFER, self.coord_array.buffer as u32);
            es1::glTexCoordPointer(
                self.coord_array.size,
                self.coord_array.kind as Enum,
                self.coord_array.stride,
                self.coord_array.pointer,
            );
            glBindBuffer(es1::ARRAY_BUFFER, self.array_buffer as u32);
            for unit in 0..features.texture_units {
                es1::glActiveTexture(es1::TEXTURE0 + unit);
                es1::glClientActiveTexture(es1::TEXTURE0 + unit);
                if self.unit_two_dimensional & (1u32 << unit) != 0 {
                    glEnable(es1::TEXTURE_TWO_DIMENSIONAL);
                } else {
                    glDisable(es1::TEXTURE_TWO_DIMENSIONAL);
                }
                if features.cube_maps && self.unit_cube & (1u32 << unit) != 0 {
                    glEnable(es1::TEXTURE_CUBE_MAP);
                }
                if self.unit_coords & (1u32 << unit) != 0 {
                    es1::glEnableClientState(es1::TEXTURE_COORD_ARRAY);
                } else {
                    es1::glDisableClientState(es1::TEXTURE_COORD_ARRAY);
                }
            }
            if self.vertex_array_object != 0 {
                glBindVertexArray(self.vertex_array_object);
            }
            es1::glActiveTexture(self.active_texture as Enum);
            es1::glClientActiveTexture(self.client_texture as Enum);
            es1::glColor4f(
                self.current_color[0],
                self.current_color[1],
                self.current_color[2],
                self.current_color[3],
            );
            glViewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
            glColorMask(
                self.color_mask[0],
                self.color_mask[1],
                self.color_mask[2],
                self.color_mask[3],
            );
        }
    }
}

unsafe fn draw_resolve_quad(
    (width, height): (i32, i32),
    texture_size: (i32, i32),
    texture: u32,
    features: &ResolveFeatures,
) {
    let used_width = width as f32 / texture_size.0.max(1) as f32;
    let used_height = height as f32 / texture_size.1.max(1) as f32;
    let coords = [0.0f32, 0.0, used_width, 0.0, 0.0, used_height, used_width, used_height];
    unsafe {
        for capability in capabilities(features) {
            glDisable(capability);
        }
        for array in extra_arrays(features) {
            es1::glDisableClientState(array);
        }
        for unit in (0..features.texture_units).rev() {
            es1::glActiveTexture(es1::TEXTURE0 + unit);
            es1::glClientActiveTexture(es1::TEXTURE0 + unit);
            glDisable(es1::TEXTURE_TWO_DIMENSIONAL);
            if features.cube_maps {
                glDisable(es1::TEXTURE_CUBE_MAP);
            }
            es1::glDisableClientState(es1::TEXTURE_COORD_ARRAY);
        }
        if features.cube_maps {
            glDisable(es1::TEXTURE_GEN_COORDINATES);
        }
        glEnable(es1::TEXTURE_TWO_DIMENSIONAL);
        glBindTexture(es1::TEXTURE_TWO_DIMENSIONAL, texture);
        es1::glTexEnvi(es1::TEXTURE_ENV, es1::TEXTURE_ENV_MODE, es1::REPLACE as i32);
        es1::glColor4f(1.0, 1.0, 1.0, 1.0);
        for mode in [es1::TEXTURE, es1::PROJECTION, es1::MODELVIEW] {
            es1::glMatrixMode(mode);
            es1::glLoadIdentity();
        }
        glColorMask(1, 1, 1, 1);
        glViewport(0, 0, width, height);
        glBindBuffer(es1::ARRAY_BUFFER, 0);
        es1::glEnableClientState(es1::VERTEX_ARRAY);
        es1::glVertexPointer(2, es1::FLOAT, 0, QUAD_CORNERS.as_ptr() as usize);
        es1::glEnableClientState(es1::TEXTURE_COORD_ARRAY);
        es1::glTexCoordPointer(2, es1::FLOAT, 0, coords.as_ptr() as usize);
        es1::glDrawArrays(es1::TRIANGLE_STRIP, 0, 4);
    }
}
