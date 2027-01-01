//! OpenGL ES 1.1 fixed-function frame presentation and pipeline state save/restore.
//!
//! Used by `super::{context, present}` when presenting an OpenGL ES 1 `EAGLContext`. OpenGL ES 1
//! lacks `glBlitFramebuffer`, so the renderbuffer is copied into a power-of-two texture and drawn
//! as a textured quad while restoring every touched fixed-function state slot.
//!
//! Uses `super::{capture, context, display, present}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `Es1Features`, `Es1Saved`, and `ClientArray` types, sibling `present_es1`
//! entry point, and private capability probing and quad-drawing helpers.

use super::capture::{picture_area, present_corners, save_frame_if_asked};
use super::context::State;
use super::display::{eglQuerySurface, Egl, EGL_HEIGHT, EGL_WIDTH};
use super::present::{show_frame, PresentFrame};
use crate::apple::graphics::opengl::{self, es1, Enum};

const QUAD_CORNERS: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];

const ES1_BASE_CAPABILITIES: [Enum; 9] = [
    es1::LIGHTING,
    es1::ALPHA_TEST,
    opengl::BLEND,
    es1::DEPTH_TEST,
    es1::STENCIL_TEST,
    es1::CULL_FACE,
    es1::FOG,
    opengl::SCISSOR_TEST,
    es1::COLOR_LOGIC_OP,
];

/// Optional OpenGL ES 1 driver features probed once per context before presenting.
#[derive(Clone, Copy)]
pub(super) struct Es1Features {
    texture_units: u32,
    clip_planes: u32,
    cube_maps: bool,
    matrix_palette: bool,
    point_size_array: bool,
    vertex_arrays: bool,
}

/// Saved fixed-function OpenGL ES 1 state modified while drawing the present quad.
struct Es1Saved {
    viewport: [i32; 4],
    vertex_array: u32,
    clear: [f32; 4],
    mask: [u8; 4],
    /// Switched-off capabilities that were active and must be re-enabled afterward.
    enabled: u64,
    active_texture: i32,
    client_texture: i32,
    /// Per-unit enable bits for 2D textures, cube maps, and texture-coordinate arrays.
    unit_two_dimensional: u32,
    unit_cube: u32,
    unit_coords: u32,
    texture: i32,
    environment: i32,
    texture_generation: bool,
    matrix_mode: i32,
    matrices: [[f32; 16]; 3],
    array_buffer: i32,
    vertices: ClientArray,
    vertices_enabled: bool,
    coords: ClientArray,
    /// Extra client arrays disabled during quad draw (colors, normals, point sizes, palette).
    other_arrays: u8,
}

/// Saved client-side or VBO-backed vertex array descriptor.
struct ClientArray {
    size: i32,
    kind: i32,
    stride: i32,
    pointer: usize,
    buffer: i32,
}

impl ClientArray {
    unsafe fn save(size: Enum, kind: Enum, stride: Enum, pointer: Enum, buffer: Enum) -> Self {
        let get = |name| {
            let mut value = 0;
            unsafe { opengl::glGetIntegerv(name, &mut value) };
            value
        };
        let mut address = 0usize;
        unsafe { es1::glGetPointerv(pointer, &mut address) };
        ClientArray {
            size: get(size),
            kind: get(kind),
            stride: get(stride),
            pointer: address,
            buffer: get(buffer),
        }
    }
}

impl Es1Saved {
    unsafe fn save(features: &Es1Features) -> Self {
        use es1::*;
        unsafe {
            let get = |name| {
                let mut value = 0;
                opengl::glGetIntegerv(name, &mut value);
                value
            };
            // glGetBooleanv, not glIsEnabled (both legal for these in ES 1.1): the Android
            // emulator's ES 1 encoder answers glIsEnabled from its client-array table for every
            // capability, reading junk (or crashing) for the others.
            let on = |capability| {
                let mut value = 0u8;
                opengl::glGetBooleanv(capability, &mut value);
                value != 0
            };
            let mut viewport = [0; 4];
            opengl::glGetIntegerv(opengl::VIEWPORT, viewport.as_mut_ptr());
            let mut clear = [0f32; 4];
            opengl::glGetFloatv(opengl::COLOR_CLEAR_VALUE, clear.as_mut_ptr());
            let mut mask = [0u8; 4];
            opengl::glGetBooleanv(opengl::COLOR_WRITEMASK, mask.as_mut_ptr());
            let enabled = capabilities(features).enumerate().fold(0, |bits, (index, capability)| {
                bits | (u64::from(on(capability)) << index)
            });
            let vertex_array = if features.vertex_arrays {
                let name = get(opengl::VERTEX_ARRAY_BINDING) as u32;
                if name != 0 {
                    opengl::bind_vertex_array_for_context(0);
                }
                name
            } else {
                0
            };
            let active_texture = get(ACTIVE_TEXTURE);
            let client_texture = get(CLIENT_ACTIVE_TEXTURE);
            let (mut unit_two_dimensional, mut unit_cube, mut unit_coords) = (0, 0, 0);
            for unit in 0..features.texture_units {
                glActiveTexture(TEXTURE0 + unit);
                glClientActiveTexture(TEXTURE0 + unit);
                unit_two_dimensional |= u32::from(on(TEXTURE_TWO_DIMENSIONAL)) << unit;
                unit_cube |= u32::from(features.cube_maps && on(TEXTURE_CUBE_MAP)) << unit;
                unit_coords |= u32::from(on(TEXTURE_COORD_ARRAY)) << unit;
            }
            glActiveTexture(TEXTURE0);
            glClientActiveTexture(TEXTURE0);
            // Unit 0 draws the quad: its texture, environment, matrix,
            // coordinate generation (cube maps) and coordinates array.
            let texture = get(TEXTURE_BINDING_TWO_DIMENSIONAL);
            let mut environment = 0;
            glGetTexEnviv(TEXTURE_ENV, TEXTURE_ENV_MODE, &mut environment);
            let matrix_mode = get(MATRIX_MODE);
            let mut matrices = [[0f32; 16]; 3];
            for (matrix, name) in matrices
                .iter_mut()
                .zip([MODELVIEW_MATRIX, PROJECTION_MATRIX, TEXTURE_MATRIX])
            {
                opengl::glGetFloatv(name, matrix.as_mut_ptr());
            }
            let array_buffer = get(ARRAY_BUFFER_BINDING);
            let vertices_enabled = on(VERTEX_ARRAY);
            let vertices = ClientArray::save(
                VERTEX_ARRAY_SIZE,
                VERTEX_ARRAY_TYPE,
                VERTEX_ARRAY_STRIDE,
                VERTEX_ARRAY_POINTER,
                VERTEX_ARRAY_BUFFER_BINDING,
            );
            let coords = ClientArray::save(
                TEXTURE_COORD_ARRAY_SIZE,
                TEXTURE_COORD_ARRAY_TYPE,
                TEXTURE_COORD_ARRAY_STRIDE,
                TEXTURE_COORD_ARRAY_POINTER,
                TEXTURE_COORD_ARRAY_BUFFER_BINDING,
            );
            let other_arrays = extra_arrays(features)
                .enumerate()
                .fold(0, |bits, (index, array)| bits | (u8::from(on(array)) << index));
            Es1Saved {
                viewport,
                vertex_array,
                clear,
                mask,
                enabled,
                active_texture,
                client_texture,
                unit_two_dimensional,
                unit_cube,
                unit_coords,
                texture,
                environment,
                texture_generation: features.cube_maps && on(TEXTURE_GEN_COORDINATES),
                matrix_mode,
                matrices,
                array_buffer,
                vertices,
                vertices_enabled,
                coords,
                other_arrays,
            }
        }
    }

    unsafe fn restore(&self, features: &Es1Features) {
        use es1::*;
        unsafe {
            // Unit 0 first (the texture matrix and generation are its own).
            glActiveTexture(TEXTURE0);
            glClientActiveTexture(TEXTURE0);
            for (index, capability) in capabilities(features).enumerate() {
                if self.enabled & (1 << index) != 0 {
                    opengl::glEnable(capability);
                }
            }
            if self.texture_generation {
                opengl::glEnable(TEXTURE_GEN_COORDINATES);
            }
            for (index, array) in extra_arrays(features).enumerate() {
                if self.other_arrays & (1 << index) != 0 {
                    glEnableClientState(array);
                }
            }
            glMatrixMode(TEXTURE);
            glLoadMatrixf(self.matrices[2].as_ptr());
            glMatrixMode(PROJECTION);
            glLoadMatrixf(self.matrices[1].as_ptr());
            glMatrixMode(MODELVIEW);
            glLoadMatrixf(self.matrices[0].as_ptr());
            glMatrixMode(self.matrix_mode as Enum);
            glTexEnvi(TEXTURE_ENV, TEXTURE_ENV_MODE, self.environment);
            opengl::glBindTexture(TEXTURE_TWO_DIMENSIONAL, self.texture as u32);
            let set_array = |array: &ClientArray, set: unsafe fn(i32, Enum, i32, usize)| {
                opengl::glBindBuffer(ARRAY_BUFFER, array.buffer as u32);
                set(array.size, array.kind as Enum, array.stride, array.pointer);
            };
            set_array(&self.vertices, glVertexPointer);
            if !self.vertices_enabled {
                glDisableClientState(VERTEX_ARRAY);
            }
            set_array(&self.coords, glTexCoordPointer);
            opengl::glBindBuffer(ARRAY_BUFFER, self.array_buffer as u32);
            for unit in 0..features.texture_units {
                glActiveTexture(TEXTURE0 + unit);
                glClientActiveTexture(TEXTURE0 + unit);
                let set = |on: bool, capability: Enum| {
                    if on {
                        opengl::glEnable(capability);
                    } else {
                        opengl::glDisable(capability);
                    }
                };
                set(self.unit_two_dimensional & (1 << unit) != 0, TEXTURE_TWO_DIMENSIONAL);
                if features.cube_maps && self.unit_cube & (1 << unit) != 0 {
                    opengl::glEnable(TEXTURE_CUBE_MAP);
                }
                if self.unit_coords & (1 << unit) != 0 {
                    glEnableClientState(TEXTURE_COORD_ARRAY);
                } else {
                    glDisableClientState(TEXTURE_COORD_ARRAY);
                }
            }
            if self.vertex_array != 0 {
                opengl::bind_vertex_array_for_context(self.vertex_array);
            }
            glActiveTexture(self.active_texture as Enum);
            glClientActiveTexture(self.client_texture as Enum);
            opengl::glViewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
            opengl::glClearColor(self.clear[0], self.clear[1], self.clear[2], self.clear[3]);
            opengl::glColorMask(self.mask[0], self.mask[1], self.mask[2], self.mask[3]);
        }
    }
}

/// Presents an OpenGL ES 1 renderbuffer to the window (or saves a PNG when headless).
///
/// Returns `true` when the frame was swapped (or deferred/saved), and `false` if `eglSwapBuffers` failed.
pub(super) unsafe fn present_es1(egl: &Egl, state: &mut State, presented: PresentFrame<'_>) -> bool {
    let PresentFrame {
        frame,
        window,
        renderbuffer,
        drawable,
        turn,
        keep_window,
    } = presented;
    use es1::*;
    let (width, height) = drawable.size;
    unsafe {
        let mut framebuffer = 0;
        opengl::glGetIntegerv(FRAMEBUFFER_BINDING, &mut framebuffer);
        if state.present_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.present_framebuffer);
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, state.present_framebuffer);
        if state.present_source != renderbuffer
            || !std::ptr::eq(state.present_storage.as_ptr(), std::sync::Arc::as_ptr(drawable))
        {
            opengl::glFramebufferRenderbuffer(
                opengl::FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                opengl::RENDERBUFFER,
                renderbuffer,
            );
            state.present_source = renderbuffer;
            state.present_storage = std::sync::Arc::downgrade(drawable);
        }
        let mut shown = false;
        if window != 0 {
            let features = *state.es1_features.get_or_insert_with(|| es1_features());
            let saved = Es1Saved::save(&features);
            let (mut window_width, mut window_height) = (0, 0);
            eglQuerySurface(egl.display, window, EGL_WIDTH, &mut window_width);
            eglQuerySurface(egl.display, window, EGL_HEIGHT, &mut window_height);
            draw_es1_frame(state, &features, (width, height), (window_width, window_height), turn);
            saved.restore(&features);
            shown = show_frame(egl, window, keep_window);
        } else if !egl.has_window {
            save_frame_if_asked(frame, width, height, true, turn);
            shown = true;
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, framebuffer as u32);
        shown
    }
}

unsafe fn es1_features() -> Es1Features {
    let get = |name| {
        let mut value = 0;
        unsafe { opengl::glGetIntegerv(name, &mut value) };
        value.max(0) as u32
    };
    Es1Features {
        texture_units: get(es1::MAX_TEXTURE_UNITS).clamp(1, 32),
        clip_planes: get(es1::MAX_CLIP_PLANES).min(6),
        cube_maps: opengl::system_has_extension("GL_OES_texture_cube_map"),
        matrix_palette: opengl::system_has_extension("GL_OES_matrix_palette"),
        point_size_array: opengl::system_has_extension("GL_OES_point_size_array"),
        vertex_arrays: opengl::system_has_extension("GL_OES_vertex_array_object"),
    }
}

fn capabilities(features: &Es1Features) -> impl Iterator<Item = Enum> {
    ES1_BASE_CAPABILITIES
        .into_iter()
        .chain((0..features.clip_planes).map(|plane| es1::CLIP_PLANE0 + plane))
        .chain(features.matrix_palette.then_some(es1::MATRIX_PALETTE))
}

fn extra_arrays(features: &Es1Features) -> impl Iterator<Item = Enum> {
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

/// Copies the bound ES 1 framebuffer into a texture and draws it over framebuffer 0 as one quad.
unsafe fn draw_es1_frame(
    state: &mut State,
    features: &Es1Features,
    (width, height): (i32, i32),
    (window_width, window_height): (i32, i32),
    turn: Option<(f64, f64, f64, f64)>,
) {
    use es1::*;
    unsafe {
        for &capability in &ES1_BASE_CAPABILITIES {
            opengl::glDisable(capability);
        }
        for plane in 0..features.clip_planes {
            opengl::glDisable(CLIP_PLANE0 + plane);
        }
        if features.matrix_palette {
            opengl::glDisable(MATRIX_PALETTE);
            glDisableClientState(MATRIX_INDEX_ARRAY);
            glDisableClientState(WEIGHT_ARRAY);
        }
        if features.point_size_array {
            glDisableClientState(POINT_SIZE_ARRAY);
        }
        glDisableClientState(COLOR_ARRAY);
        glDisableClientState(NORMAL_ARRAY);
        for unit in (0..features.texture_units).rev() {
            glActiveTexture(TEXTURE0 + unit);
            glClientActiveTexture(TEXTURE0 + unit);
            opengl::glDisable(TEXTURE_TWO_DIMENSIONAL);
            if features.cube_maps {
                opengl::glDisable(TEXTURE_CUBE_MAP);
            }
            glDisableClientState(TEXTURE_COORD_ARRAY);
        }
        // Now on unit 0.
        if features.cube_maps {
            opengl::glDisable(TEXTURE_GEN_COORDINATES);
        }
        opengl::glEnable(TEXTURE_TWO_DIMENSIONAL);
        if state.present_texture == 0 {
            glGenTextures(1, &mut state.present_texture);
        }
        opengl::glBindTexture(TEXTURE_TWO_DIMENSIONAL, state.present_texture);
        // Sides of a power of two: OpenGL ES 1 needn't take other sizes.
        let size = (
            (width.max(1) as u32).next_power_of_two() as i32,
            (height.max(1) as u32).next_power_of_two() as i32,
        );
        if state.present_texture_size != size {
            // RGB: a copy into RGBA would need alpha in the picture (16-bit screens have none).
            opengl::glTexImage2D(
                TEXTURE_TWO_DIMENSIONAL,
                0,
                RGB as i32,
                size.0,
                size.1,
                0,
                RGB,
                opengl::UNSIGNED_BYTE,
                std::ptr::null(),
            );
            opengl::glTexParameteri(TEXTURE_TWO_DIMENSIONAL, TEXTURE_MIN_FILTER, opengl::LINEAR as i32);
            opengl::glTexParameteri(TEXTURE_TWO_DIMENSIONAL, TEXTURE_MAG_FILTER, opengl::LINEAR as i32);
            opengl::glTexParameteri(TEXTURE_TWO_DIMENSIONAL, TEXTURE_WRAP_HORIZONTAL, CLAMP_TO_EDGE as i32);
            opengl::glTexParameteri(TEXTURE_TWO_DIMENSIONAL, TEXTURE_WRAP_VERTICAL, CLAMP_TO_EDGE as i32);
            state.present_texture_size = size;
        }
        glCopyTexSubImage2D(TEXTURE_TWO_DIMENSIONAL, 0, 0, 0, 0, 0, width, height);
        glTexEnvi(TEXTURE_ENV, TEXTURE_ENV_MODE, REPLACE as i32);
        for mode in [TEXTURE, PROJECTION, MODELVIEW] {
            glMatrixMode(mode);
            glLoadIdentity();
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
        opengl::glColorMask(1, 1, 1, 1);
        opengl::glClearColor(0.0, 0.0, 0.0, 1.0);
        opengl::glClear(opengl::COLOR_BUFFER_BIT);
        let (x0, y0, x1, y1) = picture_area(window_width, window_height);
        opengl::glViewport(x0, y0, x1 - x0, y1 - y0);
        // The quad's corners stay; a turned layer's texture coordinates turn
        // (scaled by the used part of the power-of-two texture).
        let (used_width, used_height) = (width as f32 / size.0 as f32, height as f32 / size.1 as f32);
        let base = present_corners(turn);
        let mut coords = [0f32; 8];
        for i in 0..4 {
            coords[i * 2] = base[i * 2] * used_width;
            coords[i * 2 + 1] = base[i * 2 + 1] * used_height;
        }
        opengl::glBindBuffer(ARRAY_BUFFER, 0);
        glEnableClientState(VERTEX_ARRAY);
        glVertexPointer(2, FLOAT, 0, QUAD_CORNERS.as_ptr() as usize);
        glEnableClientState(TEXTURE_COORD_ARRAY);
        glTexCoordPointer(2, FLOAT, 0, coords.as_ptr() as usize);
        glDrawArrays(TRIANGLE_STRIP, 0, 4);
        // The iPhone screen ignores alpha (see present_es3).
        opengl::glColorMask(0, 0, 0, 1);
        opengl::glClear(opengl::COLOR_BUFFER_BIT);
    }
}
