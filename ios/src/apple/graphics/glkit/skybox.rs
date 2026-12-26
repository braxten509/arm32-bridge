//! `GLKSkyboxEffect`: a cube around the viewer that shows the pictures of a cube texture.
//!
//! Used by `super::register`. Uses `super::{effect, effect_parts, numbers, shading, stack}` and
//! `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: the cube, `register`, the settings, `prepare`, `draw`.

use super::effect::{cube_texture, transform};
use super::effect_parts as parts;
use super::math::{Vector3, Vector4};
use super::numbers::{self, number_property};
use super::{call_parent, shading, stack};
use crate::apple::core_data::string;
use crate::apple::graphics::{eagl, opengl};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple_objects::runtime::{Id, Sel};

opengl::system! {
    glGenBuffers(count: i32, out: *mut u32);
    glDeleteBuffers(count: i32, names: *const u32);
    glBufferData(target: opengl::Enum, size: isize, data: *const f32, usage: opengl::Enum);
    glDeleteVertexArrays(count: i32, names: *const u32);
    glEnableVertexAttribArray(index: u32);
    glVertexAttribPointer(index: u32, size: i32, kind: opengl::Enum, normalized: u8, stride: i32, offset: usize);
}

const OBJECT_INSTANCE_SIZE: usize = 8;
const ARRAY_BUFFER: opengl::Enum = 0x8892;
const ARRAY_BUFFER_BINDING: opengl::Enum = 0x8894;
const STREAM_DRAW: opengl::Enum = 0x88E0;
const FLOAT: opengl::Enum = 0x1406;
/// The values the shader gets: four matrix columns, then the center and size.
const GROUPS: usize = 6;

/// One strip of triangles over all six sides, with corners at 0 and 1.
const CUBE: [[f32; 3]; 14] = [
    [0.0, 1.0, 1.0],
    [1.0, 1.0, 1.0],
    [0.0, 0.0, 1.0],
    [1.0, 0.0, 1.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 1.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [1.0, 1.0, 0.0],
];

const CORNERS: &str = "\
precision highp float;
uniform highp vec4 values[6];
attribute vec4 place;
varying vec3 toward;
void main() {
    toward = place.xyz - 0.5;
    vec3 at = values[4].xyz + toward * values[5].xyz;
    gl_Position = mat4(values[0], values[1], values[2], values[3]) * vec4(at, 1.0);
}
";
const PIXELS: &str = "\
precision highp float;
uniform samplerCube around;
varying vec3 toward;
void main() { gl_FragColor = textureCube(around, toward); }
";

/// Defines `GLKSkyboxEffect`.
pub(super) fn register() {
    let skybox = define_class("GLKSkyboxEffect", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        skybox,
        &[
            ("transform", transform as usize),
            ("textureCubeMap", cube_texture as usize),
            ("center", center as usize),
            ("setCenter:", set_center as usize),
            ("xSize", width as usize),
            ("setXSize:", set_width as usize),
            ("ySize", height as usize),
            ("setYSize:", set_height as usize),
            ("zSize", depth as usize),
            ("setZSize:", set_depth as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("prepareToDraw", prepare as usize),
            ("draw", draw as usize),
            ("dealloc", dealloc as usize),
            ("description", description as usize),
        ],
    );
}

number_property!(center, set_center, "center", Vector3, [0.0; 3]);
define_property!(width, set_width, "xSize", f32, 1.0);
define_property!(height, set_height, "ySize", f32, 1.0);
define_property!(depth, set_depth, "zSize", f32, 1.0);
define_property!(label, set_label, "label", copy, 0);

extern "C" fn description(_: Id, _: Sel) -> Id {
    string::make("GLKSkyboxEffect")
}

extern "C" fn dealloc(this: Id, _: Sel) {
    numbers::forget(this);
    call_parent(this, "NSObject", "dealloc");
}

extern "C" fn prepare(this: Id, _: Sel) {
    if eagl::current_egl_context() == 0 || eagl::current_is_es1() {
        return;
    }
    let Some(program) = shading::program_for(CORNERS, PIXELS) else {
        return;
    };
    let (modelview, projection) = parts::matrices(transform(this, 0));
    let whole = stack::multiply(&projection, &modelview).values;
    let mut values = [Vector4 { values: [0.0; 4] }; GROUPS];
    for (column, group) in whole.chunks_exact(4).enumerate() {
        values[column].values.copy_from_slice(group);
    }
    values[4].values[..3].copy_from_slice(&center(this, 0).values);
    values[5].values[..3].copy_from_slice(&[width(this, 0), height(this, 0), depth(this, 0)]);
    unsafe {
        opengl::glUseProgram(program.name);
        opengl::glUniform4fv(program.values, GROUPS as i32, values.as_ptr().cast());
    }
    if let Some((name, _, _)) = parts::texture_numbers(cube_texture(this, 0)) {
        shading::put_cube(name);
    }
}

/// Draws the cube with lists of its own, so the game's stay as they are.
extern "C" fn draw(_: Id, _: Sel) {
    if eagl::current_egl_context() == 0 || eagl::current_is_es1() {
        return;
    }
    unsafe {
        let (mut lists, mut buffer, mut lists_before, mut buffer_before) = (0u32, 0u32, 0, 0);
        opengl::glGetIntegerv(opengl::VERTEX_ARRAY_BINDING, &mut lists_before);
        opengl::glGetIntegerv(ARRAY_BUFFER_BINDING, &mut buffer_before);
        opengl::glGenVertexArrays(1, &mut lists);
        opengl::glBindVertexArray(lists);
        glGenBuffers(1, &mut buffer);
        opengl::glBindBuffer(ARRAY_BUFFER, buffer);
        let bytes = std::mem::size_of_val(&CUBE) as isize;
        glBufferData(ARRAY_BUFFER, bytes, CUBE.as_ptr().cast(), STREAM_DRAW);
        glEnableVertexAttribArray(0);
        glVertexAttribPointer(0, 3, FLOAT, 0, 0, 0);
        opengl::glDrawArrays(opengl::TRIANGLE_STRIP, 0, CUBE.len() as i32);
        opengl::glBindVertexArray(lists_before as u32);
        opengl::glBindBuffer(ARRAY_BUFFER, buffer_before as u32);
        glDeleteVertexArrays(1, &lists);
        glDeleteBuffers(1, &buffer);
    }
}
