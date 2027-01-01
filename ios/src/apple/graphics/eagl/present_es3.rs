//! OpenGL ES 2/3 frame presentation: straight blitting and rotated full-screen quad drawing.
//!
//! Used by `super::present` when presenting an OpenGL ES 2/3 `EAGLContext`. Uses
//! `super::{capture, context, display, present}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: shader/capability constants, `Es3Saved` state guard, sibling
//! `present_es3` entry point, and private transform-feedback check, shader builder, and rotated
//! quad presenter.

use super::capture::{picture_area, save_frame_if_asked};
use super::context::State;
use super::display::{eglQuerySurface, Egl, Surface, EGL_HEIGHT, EGL_WIDTH};
use super::drawables::Drawable;
use super::present::{show_frame, PresentFrame};
use crate::apple::graphics::opengl::{self, Enum};

const SHADER_LOG_CAPACITY: usize = 1024;

const ES3_DISABLED_CAPABILITIES: [Enum; 10] = [
    opengl::BLEND,
    opengl::DEPTH_TEST,
    opengl::STENCIL_TEST,
    opengl::CULL_FACE,
    opengl::POLYGON_OFFSET_FILL,
    opengl::SAMPLE_ALPHA_TO_COVERAGE,
    opengl::SAMPLE_COVERAGE,
    opengl::SCISSOR_TEST,
    opengl::RASTERIZER_DISCARD,
    opengl::DITHER,
];

const VERTEX_SHADER_SOURCE: &[u8] = b"#version 300 es\n\
uniform vec4 u_turn;\n\
out vec2 v_uv;\n\
void main() {\n\
    vec2 n = vec2(float((gl_VertexID & 1) * 2 - 1), float((gl_VertexID >> 1) * 2 - 1));\n\
    vec2 s = vec2(n.x, -n.y);\n\
    vec2 p = vec2(dot(u_turn.xy, s), dot(u_turn.zw, s));\n\
    gl_Position = vec4(n, 0.0, 1.0);\n\
    v_uv = vec2((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);\n\
}\n";

const FRAGMENT_SHADER_SOURCE: &[u8] = b"#version 300 es\n\
precision mediump float;\n\
uniform sampler2D u_texture;\n\
in vec2 v_uv;\n\
out vec4 v_color;\n\
void main() {\n\
    v_color = texture(u_texture, v_uv);\n\
}\n";

/// Saved OpenGL ES 2/3 pipeline state touched while drawing a rotated present quad.
struct Es3Saved {
    program: i32,
    vertex_array: i32,
    active_texture: i32,
    texture_two_dimensional: i32,
    sampler: i32,
    viewport: [i32; 4],
    clear: [f32; 4],
    mask: [u8; 4],
    /// Capabilities that were enabled before presenting and must be re-enabled afterward.
    enabled: u16,
}

impl Es3Saved {
    unsafe fn save() -> Self {
        unsafe {
            let get = |name| {
                let mut value = 0;
                opengl::glGetIntegerv(name, &mut value);
                value
            };
            let on = |capability| opengl::glIsEnabled(capability) != 0;
            let mut viewport = [0; 4];
            opengl::glGetIntegerv(opengl::VIEWPORT, viewport.as_mut_ptr());
            let mut clear = [0f32; 4];
            opengl::glGetFloatv(opengl::COLOR_CLEAR_VALUE, clear.as_mut_ptr());
            let mut mask = [0u8; 4];
            opengl::glGetBooleanv(opengl::COLOR_WRITEMASK, mask.as_mut_ptr());
            let enabled = ES3_DISABLED_CAPABILITIES
                .iter()
                .enumerate()
                .fold(0, |bits, (index, &capability)| {
                    bits | (u16::from(on(capability)) << index)
                });
            Es3Saved {
                program: get(opengl::CURRENT_PROGRAM),
                vertex_array: get(opengl::VERTEX_ARRAY_BINDING),
                active_texture: get(opengl::ACTIVE_TEXTURE),
                texture_two_dimensional: {
                    opengl::glActiveTexture(opengl::TEXTURE0);
                    get(opengl::TEXTURE_BINDING_TWO_DIMENSIONAL)
                },
                sampler: get(opengl::SAMPLER_BINDING),
                viewport,
                clear,
                mask,
                enabled,
            }
        }
    }

    unsafe fn restore(&self) {
        unsafe {
            opengl::glUseProgram(self.program as u32);
            opengl::glBindVertexArray(self.vertex_array as u32);
            opengl::glActiveTexture(opengl::TEXTURE0);
            opengl::glBindTexture(opengl::TEXTURE_TWO_DIMENSIONAL, self.texture_two_dimensional as u32);
            opengl::glBindSampler(0, self.sampler as u32);
            opengl::glActiveTexture(self.active_texture as Enum);
            for (index, &capability) in ES3_DISABLED_CAPABILITIES.iter().enumerate() {
                if self.enabled & (1 << index) != 0 {
                    opengl::glEnable(capability);
                }
            }
            opengl::glViewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
            opengl::glClearColor(self.clear[0], self.clear[1], self.clear[2], self.clear[3]);
            opengl::glColorMask(self.mask[0], self.mask[1], self.mask[2], self.mask[3]);
        }
    }
}

/// Presents an OpenGL ES 3 renderbuffer to the window (or saves a PNG when headless).
///
/// Straight frames blit directly to framebuffer 0; quarter-turned layers copy into a texture and
/// draw a rotated quad unless transform feedback is active. Returns `true` when the frame was
/// swapped (or deferred/saved), and `false` if `eglSwapBuffers` failed.
pub(super) unsafe fn present_es3(egl: &Egl, state: &mut State, presented: PresentFrame<'_>) -> bool {
    let PresentFrame {
        frame,
        window,
        renderbuffer,
        drawable,
        turn,
        keep_window,
    } = presented;
    let (width, height) = drawable.size;
    unsafe {
        let (mut read, mut draw) = (0, 0);
        opengl::glGetIntegerv(opengl::READ_FRAMEBUFFER_BINDING, &mut read);
        opengl::glGetIntegerv(opengl::DRAW_FRAMEBUFFER_BINDING, &mut draw);
        if state.present_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.present_framebuffer);
        }
        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.present_framebuffer);
        if state.present_source != renderbuffer
            || !std::ptr::eq(state.present_storage.as_ptr(), std::sync::Arc::as_ptr(drawable))
        {
            opengl::glFramebufferRenderbuffer(
                opengl::READ_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                opengl::RENDERBUFFER,
                renderbuffer,
            );
            state.present_source = renderbuffer;
            state.present_storage = std::sync::Arc::downgrade(drawable);
        }
        let mut shown = false;
        if window != 0 {
            let turned = match turn {
                Some(rotation) if !transform_feedback_active() => Some(rotation),
                _ => None,
            };
            if let Some(rotation) = turned {
                present_es3_turned(egl, state, window, drawable, rotation);
            } else {
                let scissor = opengl::glIsEnabled(opengl::SCISSOR_TEST);
                let discard = opengl::glIsEnabled(opengl::RASTERIZER_DISCARD);
                let mut mask = [0u8; 4];
                opengl::glGetBooleanv(opengl::COLOR_WRITEMASK, mask.as_mut_ptr());
                opengl::glDisable(opengl::SCISSOR_TEST);
                opengl::glDisable(opengl::RASTERIZER_DISCARD);
                opengl::glColorMask(1, 1, 1, 1);
                let (mut window_width, mut window_height) = (0, 0);
                eglQuerySurface(egl.display, window, EGL_WIDTH, &mut window_width);
                eglQuerySurface(egl.display, window, EGL_HEIGHT, &mut window_height);
                opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, 0);
                let mut clear = [0f32; 4];
                opengl::glGetFloatv(opengl::COLOR_CLEAR_VALUE, clear.as_mut_ptr());
                opengl::glClearColor(0.0, 0.0, 0.0, 1.0);
                opengl::glClear(opengl::COLOR_BUFFER_BIT);
                let (x0, y0, x1, y1) = picture_area(window_width, window_height);
                opengl::glBlitFramebuffer(
                    0,
                    0,
                    width,
                    height,
                    x0,
                    y0,
                    x1,
                    y1,
                    opengl::COLOR_BUFFER_BIT,
                    opengl::LINEAR,
                );
                // The iPhone screen ignores alpha and games often leave it at 0;
                // Android would show such a window as see-through.
                opengl::glColorMask(0, 0, 0, 1);
                opengl::glClear(opengl::COLOR_BUFFER_BIT);
                opengl::glClearColor(clear[0], clear[1], clear[2], clear[3]);
                opengl::glColorMask(mask[0], mask[1], mask[2], mask[3]);
                if scissor != 0 {
                    opengl::glEnable(opengl::SCISSOR_TEST);
                }
                if discard != 0 {
                    opengl::glEnable(opengl::RASTERIZER_DISCARD);
                }
            }
            shown = show_frame(egl, window, keep_window);
        } else if !egl.has_window {
            save_frame_if_asked(frame, width, height, false, turn);
            shown = true;
        }
        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, read as u32);
        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, draw as u32);
        shown
    }
}

/// Reports whether transform feedback is active, in which case rotated quad draws are illegal.
fn transform_feedback_active() -> bool {
    let mut active = [0u8; 1];
    unsafe { opengl::glGetBooleanv(opengl::TRANSFORM_FEEDBACK_ACTIVE, active.as_mut_ptr()) };
    active[0] != 0
}

/// Compiles the bufferless full-screen quad program used to rotate portrait frames upright.
unsafe fn make_present_program() -> (u32, i32, i32) {
    unsafe {
        let program = opengl::glCreateProgram();
        let compile = |kind: Enum, text: &[u8]| -> u32 {
            let shader = opengl::glCreateShader(kind);
            opengl::glShaderSource(shader, 1, &text.as_ptr(), &(text.len() as i32));
            opengl::glCompileShader(shader);
            let mut ok = 0;
            opengl::glGetShaderiv(shader, opengl::COMPILE_STATUS, &mut ok);
            if ok == 0 {
                let mut log = vec![0u8; SHADER_LOG_CAPACITY];
                let mut length = 0;
                opengl::glGetShaderInfoLog(shader, log.len() as i32, &mut length, log.as_mut_ptr());
                log.truncate(length.max(0) as usize);
                crate::log!(
                    "graphics: present shader did not compile: {}",
                    String::from_utf8_lossy(&log).trim()
                );
            }
            opengl::glAttachShader(program, shader);
            shader
        };
        let vertex_shader = compile(opengl::VERTEX_SHADER, VERTEX_SHADER_SOURCE);
        let fragment_shader = compile(opengl::FRAGMENT_SHADER, FRAGMENT_SHADER_SOURCE);
        opengl::glLinkProgram(program);
        let mut ok = 0;
        opengl::glGetProgramiv(program, opengl::LINK_STATUS, &mut ok);
        if ok == 0 {
            let mut log = vec![0u8; SHADER_LOG_CAPACITY];
            let mut length = 0;
            opengl::glGetProgramInfoLog(program, log.len() as i32, &mut length, log.as_mut_ptr());
            log.truncate(length.max(0) as usize);
            crate::log!(
                "graphics: present program did not link: {}",
                String::from_utf8_lossy(&log).trim()
            );
        }
        opengl::glDeleteShader(vertex_shader);
        opengl::glDeleteShader(fragment_shader);
        let turn = opengl::glGetUniformLocation(program, c"u_turn".as_ptr());
        let texture = opengl::glGetUniformLocation(program, c"u_texture".as_ptr());
        (program, turn, texture)
    }
}

/// Copies the bound read renderbuffer to a texture and draws it rotated into framebuffer 0.
unsafe fn present_es3_turned(
    egl: &Egl,
    state: &mut State,
    window: Surface,
    drawable: &Drawable,
    turn: (f64, f64, f64, f64),
) {
    let (width, height) = drawable.size;
    unsafe {
        let saved = Es3Saved::save();
        // The scissor box and colour mask would clip the copy and the draw;
        // everything is put back by `saved`.
        for &capability in &ES3_DISABLED_CAPABILITIES {
            opengl::glDisable(capability);
        }
        opengl::glColorMask(1, 1, 1, 1);
        // The picture's texture (RGBA8; an RGB565 source is converted on the copy).
        if state.turn_texture == 0 {
            opengl::glGenTextures(1, &mut state.turn_texture);
        }
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(opengl::TEXTURE_TWO_DIMENSIONAL, state.turn_texture);
        opengl::glBindSampler(0, 0);
        let size = (width.max(1), height.max(1));
        if state.turn_texture_size != size {
            // With an unpack buffer bound, a null pointer means offset zero.
            let mut unpack_buffer = 0;
            opengl::glGetIntegerv(opengl::PIXEL_UNPACK_BUFFER_BINDING, &mut unpack_buffer);
            opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, 0);
            opengl::glTexImage2D(
                opengl::TEXTURE_TWO_DIMENSIONAL,
                0,
                opengl::RGBA8 as i32,
                size.0,
                size.1,
                0,
                opengl::RGBA,
                opengl::UNSIGNED_BYTE,
                std::ptr::null(),
            );
            opengl::glTexParameteri(
                opengl::TEXTURE_TWO_DIMENSIONAL,
                opengl::TEXTURE_MIN_FILTER,
                opengl::LINEAR as i32,
            );
            opengl::glTexParameteri(
                opengl::TEXTURE_TWO_DIMENSIONAL,
                opengl::TEXTURE_MAG_FILTER,
                opengl::LINEAR as i32,
            );
            opengl::glTexParameteri(
                opengl::TEXTURE_TWO_DIMENSIONAL,
                opengl::TEXTURE_WRAP_HORIZONTAL,
                opengl::CLAMP_TO_EDGE as i32,
            );
            opengl::glTexParameteri(
                opengl::TEXTURE_TWO_DIMENSIONAL,
                opengl::TEXTURE_WRAP_VERTICAL,
                opengl::CLAMP_TO_EDGE as i32,
            );
            opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, unpack_buffer as u32);
            state.turn_texture_size = size;
        }
        if state.turn_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.turn_framebuffer);
            opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, state.turn_framebuffer);
            opengl::glFramebufferTexture2D(
                opengl::DRAW_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                opengl::TEXTURE_TWO_DIMENSIONAL,
                state.turn_texture,
                0,
            );
        } else {
            opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, state.turn_framebuffer);
        }
        // The read framebuffer (the renderbuffer) into our texture.
        opengl::glBlitFramebuffer(
            0,
            0,
            width,
            height,
            0,
            0,
            width,
            height,
            opengl::COLOR_BUFFER_BIT,
            opengl::NEAREST,
        );
        // Draw the quad over the window.
        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, 0);
        let (mut window_width, mut window_height) = (0, 0);
        eglQuerySurface(egl.display, window, EGL_WIDTH, &mut window_width);
        eglQuerySurface(egl.display, window, EGL_HEIGHT, &mut window_height);
        opengl::glClearColor(0.0, 0.0, 0.0, 1.0);
        opengl::glClear(opengl::COLOR_BUFFER_BIT);
        let (x0, y0, x1, y1) = picture_area(window_width, window_height);
        opengl::glViewport(x0, y0, x1 - x0, y1 - y0);
        if state.turn_program == 0 {
            (state.turn_program, state.turn_uniform, state.turn_sampler_uniform) = make_present_program();
        }
        opengl::glUseProgram(state.turn_program);
        opengl::glUniform1i(state.turn_sampler_uniform, 0);
        // The inverse turn R^-1 = [[scale_y, -skew_x], [-skew_y, scale_x]], as the shader's u_turn.
        let (scale_x, skew_y, skew_x, scale_y) = turn;
        let matrix = [scale_y as f32, -skew_x as f32, -skew_y as f32, scale_x as f32];
        opengl::glUniform4fv(state.turn_uniform, 1, matrix.as_ptr());
        if state.turn_vertex_array == 0 {
            opengl::glGenVertexArrays(1, &mut state.turn_vertex_array);
        }
        opengl::glBindVertexArray(state.turn_vertex_array);
        opengl::glDrawArrays(opengl::TRIANGLE_STRIP, 0, 4);
        // The iPhone screen ignores alpha (see the straight path).
        opengl::glColorMask(0, 0, 0, 1);
        opengl::glClear(opengl::COLOR_BUFFER_BIT);
        saved.restore();
    }
}
