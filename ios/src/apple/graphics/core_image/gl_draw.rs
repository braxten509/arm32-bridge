//! Draws a rendered Core Image picture into an `EAGLContext`'s current framebuffer.
//!
//! Used by `super::context`. Uses `graphics::opengl` and the `EAGLContext` class. As on iOS,
//! the game's blending, scissor box and color mask apply; everything changed here is put back.
//!
//! Main parts, in order: shaders and constants, `draw` with the state it puts back, the GL
//! objects kept per context, and the program builder.

use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::opengl::{self, Enum};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// Properties of the `EAGLContext` naming the objects made in it.
const PROGRAM: &str = "CIDrawProgram";
const VERTEX_ARRAY: &str = "CIDrawVertexArray";
const TEXTURE: &str = "CIDrawTexture";
/// Capabilities that would clip or discard the drawn rectangle.
const DISABLED_CAPABILITIES: [Enum; 7] = [
    opengl::DEPTH_TEST,
    opengl::STENCIL_TEST,
    opengl::CULL_FACE,
    opengl::POLYGON_OFFSET_FILL,
    opengl::SAMPLE_ALPHA_TO_COVERAGE,
    opengl::SAMPLE_COVERAGE,
    opengl::RASTERIZER_DISCARD,
];
/// Pixel-unpacking settings reset for the upload, with the value they are reset to.
const UNPACKING: [(Enum, i32); 4] = [
    (opengl::UNPACK_ALIGNMENT, 4),
    (opengl::UNPACK_ROW_LENGTH, 0),
    (opengl::UNPACK_SKIP_ROWS, 0),
    (opengl::UNPACK_SKIP_PIXELS, 0),
];

/// The picture's top row is the texture's first, so `v` runs downwards.
const VERTEX_SHADER_SOURCE: &[u8] = b"#version 300 es\n\
out vec2 v_uv;\n\
void main() {\n\
    vec2 n = vec2(float((gl_VertexID & 1) * 2 - 1), float((gl_VertexID >> 1) * 2 - 1));\n\
    gl_Position = vec4(n, 0.0, 1.0);\n\
    v_uv = vec2((n.x + 1.0) * 0.5, (1.0 - n.y) * 0.5);\n\
}\n";

const FRAGMENT_SHADER_SOURCE: &[u8] = b"#version 300 es\n\
precision mediump float;\n\
uniform sampler2D u_texture;\n\
in vec2 v_uv;\n\
out vec4 v_color;\n\
void main() {\n\
    v_color = texture(u_texture, v_uv);\n\
}\n";

struct Objects {
    program: u32,
    vertex_array: u32,
    texture: u32,
}

/// Draws `rgba` (`width` x `height`, top row first) over the framebuffer pixels `into`,
/// whose origin is bottom-left.
pub(super) fn draw(screen: Id, rgba: &[u8], width: usize, height: usize, into: Rect) {
    if width == 0 || height == 0 {
        return;
    }
    let class = runtime::class_named("EAGLContext");
    let previous = runtime::send(class, "currentContext", &[]);
    if previous != screen {
        runtime::send(class, "setCurrentContext:", &[screen]);
    }
    if unsafe { opengl::eglGetCurrentContext() } != 0 {
        unsafe { draw_current(screen, rgba, width, height, into) };
    }
    if previous != screen {
        runtime::send(class, "setCurrentContext:", &[previous]);
    }
}

unsafe fn draw_current(screen: Id, rgba: &[u8], width: usize, height: usize, into: Rect) {
    unsafe {
        let get = |name| {
            let mut value = 0;
            opengl::glGetIntegerv(name, &mut value);
            value
        };
        let program = get(opengl::CURRENT_PROGRAM);
        let vertex_array = get(opengl::VERTEX_ARRAY_BINDING);
        let active_texture = get(opengl::ACTIVE_TEXTURE);
        opengl::glActiveTexture(opengl::TEXTURE0);
        let texture = get(opengl::TEXTURE_BINDING_TWO_DIMENSIONAL);
        let sampler = get(opengl::SAMPLER_BINDING);
        let unpack_buffer = get(opengl::PIXEL_UNPACK_BUFFER_BINDING);
        let unpacking = UNPACKING.map(|(name, _)| get(name));
        let mut viewport = [0; 4];
        opengl::glGetIntegerv(opengl::VIEWPORT, viewport.as_mut_ptr());
        let enabled: Vec<Enum> = DISABLED_CAPABILITIES
            .into_iter()
            .filter(|&capability| opengl::glIsEnabled(capability) != 0)
            .collect();

        let objects = objects_for(screen);
        opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, 0);
        for (name, value) in UNPACKING {
            opengl::glPixelStorei(name, value);
        }
        opengl::glBindSampler(0, 0);
        opengl::glBindTexture(opengl::TEXTURE_TWO_DIMENSIONAL, objects.texture);
        opengl::glTexImage2D(
            opengl::TEXTURE_TWO_DIMENSIONAL,
            0,
            opengl::RGBA8 as i32,
            width as i32,
            height as i32,
            0,
            opengl::RGBA,
            opengl::UNSIGNED_BYTE,
            rgba.as_ptr(),
        );
        for &capability in &enabled {
            opengl::glDisable(capability);
        }
        opengl::glViewport(
            into.origin.x.round() as i32,
            into.origin.y.round() as i32,
            into.size.width.round() as i32,
            into.size.height.round() as i32,
        );
        opengl::glUseProgram(objects.program);
        opengl::glBindVertexArray(objects.vertex_array);
        opengl::glDrawArrays(opengl::TRIANGLE_STRIP, 0, 4);

        opengl::glBindVertexArray(vertex_array as u32);
        opengl::glUseProgram(program as u32);
        opengl::glBindTexture(opengl::TEXTURE_TWO_DIMENSIONAL, texture as u32);
        opengl::glBindSampler(0, sampler as u32);
        opengl::glActiveTexture(active_texture as Enum);
        opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, unpack_buffer as u32);
        for ((name, _), value) in UNPACKING.into_iter().zip(unpacking) {
            opengl::glPixelStorei(name, value);
        }
        for capability in enabled {
            opengl::glEnable(capability);
        }
        opengl::glViewport(viewport[0], viewport[1], viewport[2], viewport[3]);
    }
}

/// Returns or creates the GL drawing objects stored on an `EAGLContext`.
///
/// The objects are noted on the context object so a new context starts without them. Call with
/// texture unit 0 active; the texture binding is left changed.
unsafe fn objects_for(screen: Id) -> Objects {
    if let (Some(program), Some(vertex_array), Some(texture)) = (
        property_get(screen, PROGRAM),
        property_get(screen, VERTEX_ARRAY),
        property_get(screen, TEXTURE),
    ) {
        return Objects {
            program: program as u32,
            vertex_array: vertex_array as u32,
            texture: texture as u32,
        };
    }
    let mut objects = Objects {
        program: 0,
        vertex_array: 0,
        texture: 0,
    };
    unsafe {
        objects.program = make_program();
        opengl::glGenVertexArrays(1, &mut objects.vertex_array);
        opengl::glGenTextures(1, &mut objects.texture);
        opengl::glBindTexture(opengl::TEXTURE_TWO_DIMENSIONAL, objects.texture);
        for (name, value) in [
            (opengl::TEXTURE_MIN_FILTER, opengl::LINEAR),
            (opengl::TEXTURE_MAG_FILTER, opengl::LINEAR),
            (opengl::TEXTURE_WRAP_HORIZONTAL, opengl::CLAMP_TO_EDGE),
            (opengl::TEXTURE_WRAP_VERTICAL, opengl::CLAMP_TO_EDGE),
        ] {
            opengl::glTexParameteri(opengl::TEXTURE_TWO_DIMENSIONAL, name, value as i32);
        }
    }
    property_set(screen, PROGRAM, u64::from(objects.program));
    property_set(screen, VERTEX_ARRAY, u64::from(objects.vertex_array));
    property_set(screen, TEXTURE, u64::from(objects.texture));
    objects
}

/// Compiles the program that stretches a texture over the viewport.
unsafe fn make_program() -> u32 {
    unsafe {
        let program = opengl::glCreateProgram();
        for (kind, text) in [
            (opengl::VERTEX_SHADER, VERTEX_SHADER_SOURCE),
            (opengl::FRAGMENT_SHADER, FRAGMENT_SHADER_SOURCE),
        ] {
            let shader = opengl::glCreateShader(kind);
            opengl::glShaderSource(shader, 1, &text.as_ptr(), &(text.len() as i32));
            opengl::glCompileShader(shader);
            opengl::glAttachShader(program, shader);
            opengl::glDeleteShader(shader);
        }
        opengl::glLinkProgram(program);
        let mut linked = 0;
        opengl::glGetProgramiv(program, opengl::LINK_STATUS, &mut linked);
        if linked == 0 {
            crate::log!("CoreImage: the drawing program did not link");
        }
        program
    }
}
