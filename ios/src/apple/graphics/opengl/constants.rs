//! Shared OpenGL ES 2/3 and EGL enum constants used by the OpenGL and EAGL layers.
//!
//! Used by `super::{extensions, framebuffers, merged_textures, mod, shaders, textures}` and
//! re-exported at `super` for `crate::apple::graphics::eagl`. Uses `super::Enum`.
//!
//! Main parts, in order: public OpenGL ES state, framebuffer, texture, shader, and pixel-store
//! constants, followed by module-internal constants for queries, formats, and EGL version checks.

use super::Enum;
use std::ops::RangeInclusive;

pub const VIEWPORT: Enum = 0x0BA2;
pub const SCISSOR_BOX: Enum = 0x0C10;
pub const COLOR_CLEAR_VALUE: Enum = 0x0C22;
pub const BLEND: Enum = 0x0BE2;

pub const RENDERBUFFER: Enum = 0x8D41;
pub const RENDERBUFFER_BINDING: Enum = 0x8CA7;
pub const FRAMEBUFFER: Enum = 0x8D40;
pub const READ_FRAMEBUFFER: Enum = 0x8CA8;
pub const DRAW_FRAMEBUFFER: Enum = 0x8CA9;
pub const DRAW_FRAMEBUFFER_BINDING: Enum = 0x8CA6;
pub const READ_FRAMEBUFFER_BINDING: Enum = 0x8CAA;
pub const COLOR_ATTACHMENT0: Enum = 0x8CE0;
pub const COLOR_BUFFER_BIT: u32 = 0x4000;
pub const NEAREST: Enum = 0x2600;
pub const LINEAR: Enum = 0x2601;
pub const SCISSOR_TEST: Enum = 0x0C11;
pub const RASTERIZER_DISCARD: Enum = 0x8C89;
pub const COLOR_WRITEMASK: Enum = 0x0C23;
pub const RGBA8: Enum = 0x8058;
pub const RGB565: Enum = 0x8D62;
pub const RGBA: Enum = 0x1908;
pub const UNSIGNED_BYTE: Enum = 0x1401;
pub const RENDERBUFFER_WIDTH: Enum = 0x8D42;
pub const RENDERBUFFER_HEIGHT: Enum = 0x8D43;
pub const PIXEL_PACK_BUFFER: Enum = 0x88EB;
pub const PIXEL_PACK_BUFFER_BINDING: Enum = 0x88ED;
pub const PACK_ALIGNMENT: Enum = 0x0D05;
pub const FRAMEBUFFER_COMPLETE: Enum = 0x8CD5;
pub const TEXTURE_TWO_DIMENSIONAL: Enum = 0x0DE1;
pub const TEXTURE_BINDING_TWO_DIMENSIONAL: Enum = 0x8069;
pub const TEXTURE0: Enum = 0x84C0;
pub const ACTIVE_TEXTURE: Enum = 0x84E0;
pub const SAMPLER_BINDING: Enum = 0x8919;
pub const CURRENT_PROGRAM: Enum = 0x8B8D;
pub const VERTEX_ARRAY_BINDING: Enum = 0x85B5;
pub const VERTEX_SHADER: Enum = 0x8B31;
pub const FRAGMENT_SHADER: Enum = 0x8B30;
pub const DEPTH_TEST: Enum = 0x0B71;
pub const STENCIL_TEST: Enum = 0x0B90;
pub const CULL_FACE: Enum = 0x0B44;
pub const POLYGON_OFFSET_FILL: Enum = 0x8037;
pub const SAMPLE_ALPHA_TO_COVERAGE: Enum = 0x809E;
pub const SAMPLE_COVERAGE: Enum = 0x80A0;
pub const DITHER: Enum = 0x0BD0;
pub const TRANSFORM_FEEDBACK_ACTIVE: Enum = 0x8E24;
pub const TRIANGLE_STRIP: Enum = 0x0005;
pub const TEXTURE_MIN_FILTER: Enum = 0x2801;
pub const TEXTURE_MAG_FILTER: Enum = 0x2800;
pub const TEXTURE_WRAP_HORIZONTAL: Enum = 0x2802;
pub const TEXTURE_WRAP_VERTICAL: Enum = 0x2803;
pub const CLAMP_TO_EDGE: Enum = 0x812F;
pub const PIXEL_UNPACK_BUFFER: Enum = 0x88EC;
pub const PIXEL_UNPACK_BUFFER_BINDING: Enum = 0x88EF;
pub const UNPACK_ALIGNMENT: Enum = 0x0CF5;
pub const UNPACK_ROW_LENGTH: Enum = 0x0CF2;
pub const UNPACK_SKIP_ROWS: Enum = 0x0CF3;
pub const UNPACK_SKIP_PIXELS: Enum = 0x0CF4;
pub const PACK_ROW_LENGTH: Enum = 0x0D02;
pub const PACK_SKIP_ROWS: Enum = 0x0D03;
pub const PACK_SKIP_PIXELS: Enum = 0x0D04;
pub const COMPILE_STATUS: Enum = 0x8B81;
pub const LINK_STATUS: Enum = 0x8B82;

pub(super) const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
pub(super) const RENDERER: Enum = 0x1F01;
pub(super) const ATTACHMENT_OBJECT_TYPE: Enum = 0x8CD0;
pub(super) const ATTACHMENT_OBJECT_NAME: Enum = 0x8CD1;
pub(super) const ATTACHMENT_TEXTURE_LEVEL: Enum = 0x8CD2;
pub(super) const TEXTURE: Enum = 0x1702;
pub(super) const TEXTURE_WIDTH: Enum = 0x1000;
pub(super) const TEXTURE_HEIGHT: Enum = 0x1001;
pub(super) const BUFFER_SIZE: Enum = 0x8764;
pub(super) const MAP_WRITE_BIT: u32 = 0x2;
pub(super) const MAP_READ_BIT: u32 = 0x1;
pub(super) const EXTENSIONS: Enum = 0x1F03;
pub(super) const BGRA: Enum = 0x80E1;
pub(super) const HALF_FLOAT_OES: Enum = 0x8D61;
pub(super) const HALF_FLOAT: Enum = 0x140B;
pub(super) const MAX_SAMPLES: Enum = 0x8D57;
pub(super) const COMPRESSED_TEXTURE_FORMAT_COUNT: Enum = 0x86A2;
pub(super) const COMPRESSED_TEXTURE_FORMATS: Enum = 0x86A3;
pub(super) const MAX_TEXTURE_SIZE: Enum = 0x0D33;
pub(super) const MAX_CUBE_MAP_TEXTURE_SIZE: Enum = 0x851C;
pub(super) const MAX_RENDERBUFFER_SIZE: Enum = 0x84E8;
pub(super) const PROGRAM_BINARY_FORMAT_COUNT: Enum = 0x87FE;
pub(super) const PROGRAM_BINARY_FORMATS: Enum = 0x87FF;
pub(super) const RGBA_EIGHT_BITS: Enum = 0x8058;
pub(super) const BGRA_EIGHT_BITS: Enum = 0x93A1;
pub(super) const PVRTC_FORMATS: RangeInclusive<Enum> = 0x8C00..=0x8C03;
pub(super) const TEXTURE_MAX_LEVEL: Enum = 0x813D;
pub(super) const TEXTURE_MAX_ANISOTROPY: Enum = 0x84FE;
pub(super) const MAX_TEXTURE_MAX_ANISOTROPY: Enum = 0x84FF;
