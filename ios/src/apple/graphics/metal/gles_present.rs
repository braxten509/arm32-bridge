//! OpenGL ES 3 presentation of Metal `CAMetalDrawable` textures to Android windows and PC PNGs.
//!
//! Used by `super::gles_backend` when `presentDrawable:` or `[drawable present]` executes. Flips
//! Metal's top-left texture orientation upright for EGL framebuffer 0 (with 90-degree rotation
//! support for portrait-rotated layers) and feeds `eagl::save_top_down_frame_if_asked` on PC.
//!
//! Uses `super::{backend, gles_backend, gles_symbols}` and `crate::apple::graphics::{eagl, opengl}`.
//!
//! Main parts, in order: the watch on the texture a replay would show, rotated presentation shaders,
//! `present_drawable_texture`, `replay_drawable_texture`, and `present_quad`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::backend::PresentRequest;
use super::gles_backend::GlesState;
use super::gles_compute::{GL_FRAMEBUFFER_BARRIER_BIT, GL_TEXTURE_FETCH_BARRIER_BIT};
use super::gles_symbols::{EGL_HEIGHT, EGL_WIDTH, GL_TEXTURE_TWO_DIMENSIONAL};
use crate::apple::graphics::eagl::{self, eglMakeCurrent, eglQuerySurface, eglSwapBuffers, ReplayOutcome};
use crate::apple::graphics::opengl::{self, Enum};

/// Whether a Metal replay issued GLES draw commands sampling the texture, plus its swap outcome.
#[derive(Clone, Copy)]
pub(super) enum ReplayAttempt {
    NotDrawn(ReplayOutcome),
    Drawn(ReplayOutcome),
}

impl ReplayAttempt {
    pub(super) fn outcome(self) -> ReplayOutcome {
        match self {
            Self::NotDrawn(outcome) | Self::Drawn(outcome) => outcome,
        }
    }
}

/// The texture that still holds the pixels of the last frame put in the window, 0 once they may have changed.
///
/// A replay holds this lock while it samples the texture, and whoever is about to draw into a texture says so
/// first, so a replay never shows newer pixels. Only the kept frame's record (`eagl`) is locked after it.
static KEPT_TEXTURE: Mutex<u64> = Mutex::new(0);
/// A copy of it, so that saying so about any other texture costs one load.
static KEPT_TEXTURE_SEEN: AtomicU64 = AtomicU64::new(0);

fn kept_texture() -> MutexGuard<'static, u64> {
    KEPT_TEXTURE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep_texture(handle: u64) {
    let mut kept = kept_texture();
    *kept = handle;
    KEPT_TEXTURE_SEEN.store(handle, Ordering::Release);
}

/// To be called before the OpenGL ES texture `handle` is drawn into or handed out to be drawn into again.
pub(super) fn texture_will_change(handle: u64) {
    if handle == 0 || KEPT_TEXTURE_SEEN.load(Ordering::Acquire) != handle {
        return;
    }
    let mut kept = kept_texture();
    if *kept == handle {
        *kept = 0;
        KEPT_TEXTURE_SEEN.store(0, Ordering::Release);
    }
}

const PRESENT_VERTEX_SHADER: &[u8] = b"#version 300 es\n\
uniform vec4 u_turn;\n\
out vec2 v_uv;\n\
void main() {\n\
    vec2 n = vec2(float((gl_VertexID & 1) * 2 - 1), float((gl_VertexID >> 1) * 2 - 1));\n\
    vec2 s = vec2(n.x, -n.y);\n\
    vec2 p = vec2(dot(u_turn.xy, s), dot(u_turn.zw, s));\n\
    gl_Position = vec4(n, 0.0, 1.0);\n\
    v_uv = vec2((p.x + 1.0) * 0.5, (p.y + 1.0) * 0.5);\n\
}\n";

const PRESENT_FRAGMENT_SHADER: &[u8] = b"#version 300 es\n\
precision mediump float;\n\
uniform sampler2D u_texture;\n\
uniform int u_encode;\n\
in vec2 v_uv;\n\
out vec4 v_color;\n\
void main() {\n\
    vec3 c = texture(u_texture, v_uv).rgb;\n\
    vec3 high = 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055;\n\
    if (u_encode != 0) c = mix(c * 12.92, high, step(0.0031308, c));\n\
    v_color = vec4(c, 1.0);\n\
}\n";

/// Presents a `CAMetalDrawable` texture to the Android EGL window or headless PC PNG dump.
///
/// Returns `true` when the frame was actually shown (or saved headlessly) and `false` when dropped.
pub(super) fn present_drawable_texture(state: &mut GlesState, request: &PresentRequest) -> bool {
    state.sync_writes(GL_FRAMEBUFFER_BARRIER_BIT | GL_TEXTURE_FETCH_BARRIER_BIT);
    let Some(frame) = eagl::begin_metal_frame(request.layer) else {
        return false;
    };
    let Some((gl_name, srgb)) = state
        .textures
        .get(&request.texture_handle)
        .map(|texture| (texture.gl_name, texture.srgb))
    else {
        return false;
    };
    let width = request.width.max(1) as i32;
    let height = request.height.max(1) as i32;
    let turn = eagl::turn_for_picture(eagl::layer_turn(request.layer), (width, height));
    let lease = eagl::window_for_present();
    let window = lease.as_ref().map_or(0, |lease| lease.surface);
    let mut shown = false;

    if window != 0 {
        let attempt = draw_texture_to_window(state, gl_name, srgb, width, height, turn, window);
        if attempt.outcome() == ReplayOutcome::Replayed {
            shown = true;
            state.last_presented = Some(*request);
            keep_texture(request.texture_handle);
            if let Some(lease) = lease.as_ref() {
                eagl::record_metal_present(lease, request.layer, (request.width, request.height));
            }
        }
    } else if !state.egl.has_window {
        unsafe {
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.read_fbo);
            opengl::glFramebufferTexture2D(
                opengl::READ_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                GL_TEXTURE_TWO_DIMENSIONAL,
                gl_name,
                0,
            );
            eagl::save_top_down_frame_if_asked(frame, width, height, turn);
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
        }
        shown = true;
    }
    drop(lease);
    if shown {
        eagl::finish_metal_frame(frame, width, height);
    }
    shown
}

/// Re-presents a previously presented `CAMetalDrawable` texture onto a replacement or resized window.
pub(super) fn replay_drawable_texture(
    state: &mut GlesState,
    request: &PresentRequest,
    expected_generation: u64,
) -> ReplayAttempt {
    let Some((gl_name, srgb)) = state
        .textures
        .get(&request.texture_handle)
        .map(|texture| (texture.gl_name, texture.srgb))
    else {
        return ReplayAttempt::NotDrawn(ReplayOutcome::Failed);
    };
    let Some(lease) = eagl::window_for_present() else {
        return ReplayAttempt::NotDrawn(ReplayOutcome::Failed);
    };
    let window = lease.surface;
    if window == 0 {
        return ReplayAttempt::NotDrawn(ReplayOutcome::Failed);
    }
    let width = request.width.max(1) as i32;
    let height = request.height.max(1) as i32;
    let turn = eagl::turn_for_picture(eagl::layer_turn(request.layer), (width, height));
    // Both stay locked over the swap: nothing may draw into the texture, or take the frame's layer away.
    let kept = kept_texture();
    let frame = match eagl::lock_kept_frame(&lease, expected_generation) {
        Ok(frame) => frame,
        Err(outcome) => return ReplayAttempt::NotDrawn(outcome),
    };
    if *kept != request.texture_handle {
        return ReplayAttempt::NotDrawn(ReplayOutcome::Failed);
    }
    let attempt = draw_texture_to_window(state, gl_name, srgb, width, height, turn, window);
    drop(frame);
    drop(kept);
    attempt
}

fn draw_texture_to_window(
    state: &mut GlesState,
    gl_name: u32,
    srgb: bool,
    width: i32,
    height: i32,
    turn: Option<(f64, f64, f64, f64)>,
    window: usize,
) -> ReplayAttempt {
    let ok = unsafe { eglMakeCurrent(state.egl.display, window, window, state.context) };
    if ok == 0 {
        return ReplayAttempt::NotDrawn(ReplayOutcome::Failed);
    }
    let swapped = unsafe {
        let (mut window_width, mut window_height) = (0, 0);
        eglQuerySurface(state.egl.display, window, EGL_WIDTH, &mut window_width);
        eglQuerySurface(state.egl.display, window, EGL_HEIGHT, &mut window_height);
        let (x0, y0, x1, y1) = eagl::picture_area(window_width, window_height);
        opengl::glDisable(opengl::SCISSOR_TEST);
        opengl::glDisable(opengl::DEPTH_TEST);
        opengl::glDisable(opengl::STENCIL_TEST);
        opengl::glDisable(opengl::BLEND);
        opengl::glDisable(opengl::CULL_FACE);
        opengl::glDisable(opengl::RASTERIZER_DISCARD);
        opengl::glColorMask(1, 1, 1, 1);
        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, 0);
        opengl::glClearColor(0.0, 0.0, 0.0, 1.0);
        opengl::glClear(opengl::COLOR_BUFFER_BIT);

        // A blit would leave an sRGB picture linear, too dark: the shader re-encodes it.
        if turn.is_some() || srgb {
            let rotation = turn.unwrap_or((1.0, 0.0, 0.0, 1.0));
            present_quad(state, gl_name, srgb, (x0, y0, x1, y1), rotation);
        } else {
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.read_fbo);
            opengl::glFramebufferTexture2D(
                opengl::READ_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                GL_TEXTURE_TWO_DIMENSIONAL,
                gl_name,
                0,
            );
            // Flip source Y (height -> 0) because Metal row 0 is the top of the image.
            opengl::glBlitFramebuffer(
                0,
                height,
                width,
                0,
                x0,
                y0,
                x1,
                y1,
                opengl::COLOR_BUFFER_BIT,
                opengl::LINEAR,
            );
            opengl::glColorMask(0, 0, 0, 1);
            opengl::glClear(opengl::COLOR_BUFFER_BIT);
            opengl::glColorMask(1, 1, 1, 1);
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
        }
        let swapped = eglSwapBuffers(state.egl.display, window) != 0;
        let offscreen = state.offscreen_surface();
        let _ = eglMakeCurrent(state.egl.display, offscreen, offscreen, state.context);
        swapped
    };
    ReplayAttempt::Drawn(if swapped {
        ReplayOutcome::Replayed
    } else {
        ReplayOutcome::Failed
    })
}

fn present_quad(
    state: &mut GlesState,
    gl_texture: u32,
    srgb: bool,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    turn: (f64, f64, f64, f64),
) {
    unsafe {
        if state.present_program == 0 {
            let program = opengl::glCreateProgram();
            let compile = |kind: Enum, source: &[u8]| {
                let shader = opengl::glCreateShader(kind);
                let pointer = source.as_ptr();
                let length = source.len() as i32;
                opengl::glShaderSource(shader, 1, &pointer, &length);
                opengl::glCompileShader(shader);
                opengl::glAttachShader(program, shader);
                shader
            };
            let vertex = compile(opengl::VERTEX_SHADER, PRESENT_VERTEX_SHADER);
            let fragment = compile(opengl::FRAGMENT_SHADER, PRESENT_FRAGMENT_SHADER);
            opengl::glLinkProgram(program);
            opengl::glDeleteShader(vertex);
            opengl::glDeleteShader(fragment);
            state.present_program = program;
            state.present_turn_uniform = opengl::glGetUniformLocation(program, c"u_turn".as_ptr());
            state.present_sampler_uniform = opengl::glGetUniformLocation(program, c"u_texture".as_ptr());
            state.present_encode_uniform = opengl::glGetUniformLocation(program, c"u_encode".as_ptr());
            opengl::glGenVertexArrays(1, &mut state.present_vao);
        }
        opengl::glViewport(x0, y0, x1 - x0, y1 - y0);
        opengl::glUseProgram(state.present_program);
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, gl_texture);
        opengl::glBindSampler(0, 0);
        opengl::glUniform1i(state.present_sampler_uniform, 0);
        opengl::glUniform1i(state.present_encode_uniform, i32::from(srgb));
        let (scale_x, skew_y, skew_x, scale_y) = turn;
        let matrix = [scale_y as f32, -skew_x as f32, -skew_y as f32, scale_x as f32];
        opengl::glUniform4fv(state.present_turn_uniform, 1, matrix.as_ptr());
        opengl::glBindVertexArray(state.present_vao);
        opengl::glDrawArrays(opengl::TRIANGLE_STRIP, 0, 4);
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
    }
}
