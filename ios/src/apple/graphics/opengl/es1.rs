//! OpenGL ES 1.1 system functions and enum constants used to present ES 1 frames.
//!
//! Used by `crate::apple::graphics::eagl::present_es1` and `crate::apple::graphics::eagl::capture`
//! when saving, restoring, and blitting fixed-function OpenGL ES 1 state. Uses `super::{system,
//! Enum}`.
//!
//! Main parts, in order: OpenGL ES 1.1 capability, texture, matrix, and vertex-array enum
//! constants, followed by `system!` bindings for host ES 1.1 entry points.

use super::{system, Enum};

pub const FRAMEBUFFER_BINDING: Enum = 0x8CA6;
pub const LIGHTING: Enum = 0x0B50;
pub const ALPHA_TEST: Enum = 0x0BC0;
pub const DEPTH_TEST: Enum = 0x0B71;
pub const STENCIL_TEST: Enum = 0x0B90;
pub const CULL_FACE: Enum = 0x0B44;
pub const FOG: Enum = 0x0B60;
pub const COLOR_LOGIC_OP: Enum = 0x0BF2;
pub const CURRENT_COLOR: Enum = 0x0B00;
pub const SAMPLE_ALPHA_TO_ONE: Enum = 0x809F;
pub const CLIP_PLANE0: Enum = 0x3000;
pub const MAX_CLIP_PLANES: Enum = 0x0D32;
pub const MAX_TEXTURE_UNITS: Enum = 0x84E2;
pub const MATRIX_PALETTE: Enum = 0x8840;
pub const MATRIX_INDEX_ARRAY: Enum = 0x8844;
pub const WEIGHT_ARRAY: Enum = 0x86AD;
pub const POINT_SIZE_ARRAY: Enum = 0x8B9C;
pub const TEXTURE_CUBE_MAP: Enum = 0x8513;
pub const TEXTURE_GEN_COORDINATES: Enum = 0x8D60;
pub const ACTIVE_TEXTURE: Enum = 0x84E0;
pub const CLIENT_ACTIVE_TEXTURE: Enum = 0x84E1;
pub const TEXTURE0: Enum = 0x84C0;
pub const TEXTURE_TWO_DIMENSIONAL: Enum = 0x0DE1;
pub const TEXTURE_BINDING_TWO_DIMENSIONAL: Enum = 0x8069;
pub const TEXTURE_ENV: Enum = 0x2300;
pub const TEXTURE_ENV_MODE: Enum = 0x2200;
pub const REPLACE: Enum = 0x1E01;
pub const MATRIX_MODE: Enum = 0x0BA0;
pub const MODELVIEW: Enum = 0x1700;
pub const PROJECTION: Enum = 0x1701;
pub const TEXTURE: Enum = 0x1702;
pub const MODELVIEW_MATRIX: Enum = 0x0BA6;
pub const PROJECTION_MATRIX: Enum = 0x0BA7;
pub const TEXTURE_MATRIX: Enum = 0x0BA8;
pub const ARRAY_BUFFER: Enum = 0x8892;
pub const ARRAY_BUFFER_BINDING: Enum = 0x8894;
pub const VERTEX_ARRAY: Enum = 0x8074;
pub const NORMAL_ARRAY: Enum = 0x8075;
pub const COLOR_ARRAY: Enum = 0x8076;
pub const TEXTURE_COORD_ARRAY: Enum = 0x8078;
pub const VERTEX_ARRAY_SIZE: Enum = 0x807A;
pub const VERTEX_ARRAY_TYPE: Enum = 0x807B;
pub const VERTEX_ARRAY_STRIDE: Enum = 0x807C;
pub const VERTEX_ARRAY_POINTER: Enum = 0x808E;
pub const VERTEX_ARRAY_BUFFER_BINDING: Enum = 0x8896;
pub const TEXTURE_COORD_ARRAY_SIZE: Enum = 0x8088;
pub const TEXTURE_COORD_ARRAY_TYPE: Enum = 0x8089;
pub const TEXTURE_COORD_ARRAY_STRIDE: Enum = 0x808A;
pub const TEXTURE_COORD_ARRAY_POINTER: Enum = 0x8092;
pub const TEXTURE_COORD_ARRAY_BUFFER_BINDING: Enum = 0x889A;
pub const RGB: Enum = 0x1907;
pub const FLOAT: Enum = 0x1406;
pub const TRIANGLE_STRIP: Enum = 0x0005;
pub const TEXTURE_MIN_FILTER: Enum = 0x2801;
pub const TEXTURE_MAG_FILTER: Enum = 0x2800;
pub const TEXTURE_WRAP_HORIZONTAL: Enum = 0x2802;
pub const TEXTURE_WRAP_VERTICAL: Enum = 0x2803;
pub const CLAMP_TO_EDGE: Enum = 0x812F;

system! {
    glActiveTexture(unit: Enum);
    glClientActiveTexture(unit: Enum);
    glMatrixMode(mode: Enum);
    glLoadIdentity();
    glLoadMatrixf(matrix: *const f32);
    glTexEnvi(target: Enum, name: Enum, value: i32);
    glGetTexEnviv(target: Enum, name: Enum, out: *mut i32);
    glEnableClientState(array: Enum);
    glDisableClientState(array: Enum);
    glVertexPointer(size: i32, kind: Enum, stride: i32, pointer: usize);
    glTexCoordPointer(size: i32, kind: Enum, stride: i32, pointer: usize);
    glGetPointerv(name: Enum, out: *mut usize);
    glDrawArrays(mode: Enum, first: i32, count: i32);
    glColor4f(red: f32, green: f32, blue: f32, alpha: f32);
    glGenTextures(count: i32, out: *mut u32);
    glDeleteTextures(count: i32, textures: *const u32);
    glCopyTexSubImage2D(
        target: Enum,
        level: i32,
        x_offset: i32,
        y_offset: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32
    );
}
