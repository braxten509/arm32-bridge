//! Apple Metal enumeration constants, error domains, and pixel-format metadata for GLES 3.
//!
//! Used by sibling Metal modules (`backend`, `buffers`, `textures`, `samplers_sync`, `device`,
//! `gles_symbols`, `gles_textures`, `gles_draw`, `metal_layer`, `metal_view`, `libraries`,
//! `pipelines`, `pipeline_descriptors`, `pass_descriptors`) and `core_video::metal_texture_cache`.
//!
//! Uses `crate::apple::core_data::string` and `crate::loader::symbols`.
//!
//! Main parts, in order: error domain constants, Metal enum constants, `PixelFormatInfo`,
//! `register_constants`, and `pixel_format_info`.

use super::texture_loader::OPTION_NAMES;
use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

pub(super) const LIBRARY_ERROR_DOMAIN: &str = "MTLLibraryErrorDomain";
pub(super) const BINARY_ARCHIVE_ERROR_DOMAIN: &str = "MTLBinaryArchiveDomain";
pub(super) const BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE: isize = 3;
pub(super) const COMMAND_BUFFER_ERROR_DOMAIN: &str = "MTLCommandBufferErrorDomain";
pub(super) const TEXTURE_LOADER_ERROR_DOMAIN: &str = "MTKTextureLoaderErrorDomain";

// `MTLPipelineOption`
pub(super) const PIPELINE_OPTION_ARGUMENT_INFO: usize = 1 << 0;
pub(super) const PIPELINE_OPTION_BUFFER_TYPE_INFO: usize = 1 << 1;
pub(super) const PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS: usize = 1 << 2;
pub(super) const PIPELINE_OPTION_REFLECTION_MASK: usize =
    PIPELINE_OPTION_ARGUMENT_INFO | PIPELINE_OPTION_BUFFER_TYPE_INFO;

// `MTLTextureType`
pub(super) const TEXTURE_TYPE_TWO_DIMENSIONAL: usize = 2;
pub(super) const TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY: usize = 3;
pub(super) const TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE: usize = 4;
pub(super) const TEXTURE_TYPE_CUBE: usize = 5;
pub(super) const TEXTURE_TYPE_CUBE_ARRAY: usize = 6;
pub(super) const TEXTURE_TYPE_THREE_DIMENSIONAL: usize = 7;
pub(super) const TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY: usize = 8;

// `MTLPixelFormat`
pub(crate) const PIXEL_FORMAT_INVALID: usize = 0;
pub(crate) const PIXEL_FORMAT_ALPHA8_UNORM: usize = 1;
pub(crate) const PIXEL_FORMAT_RED8_UNORM: usize = 10;
pub(crate) const PIXEL_FORMAT_RED8_UNORM_SRGB: usize = 11;
pub(crate) const PIXEL_FORMAT_RED8_SNORM: usize = 12;
pub(crate) const PIXEL_FORMAT_RED8_UINT: usize = 13;
pub(crate) const PIXEL_FORMAT_RED8_SINT: usize = 14;
pub(crate) const PIXEL_FORMAT_RED16_UNORM: usize = 20;
pub(crate) const PIXEL_FORMAT_RED16_SNORM: usize = 22;
pub(crate) const PIXEL_FORMAT_RED16_UINT: usize = 23;
pub(crate) const PIXEL_FORMAT_RED16_SINT: usize = 24;
pub(crate) const PIXEL_FORMAT_RED16_FLOAT: usize = 25;
pub(crate) const PIXEL_FORMAT_RG8_UNORM: usize = 30;
pub(crate) const PIXEL_FORMAT_RG8_UNORM_SRGB: usize = 31;
pub(crate) const PIXEL_FORMAT_RG8_SNORM: usize = 32;
pub(crate) const PIXEL_FORMAT_RG8_UINT: usize = 33;
pub(crate) const PIXEL_FORMAT_RG8_SINT: usize = 34;
pub(crate) const PIXEL_FORMAT_BGR565_UNORM: usize = 40;
pub(crate) const PIXEL_FORMAT_ABGR1555_UNORM: usize = 41;
pub(crate) const PIXEL_FORMAT_ABGR4_UNORM: usize = 42;
pub(crate) const PIXEL_FORMAT_BGR5551_UNORM: usize = 43;
pub(crate) const PIXEL_FORMAT_RED32_UINT: usize = 53;
pub(crate) const PIXEL_FORMAT_RED32_SINT: usize = 54;
pub(crate) const PIXEL_FORMAT_RED32_FLOAT: usize = 55;
pub(crate) const PIXEL_FORMAT_RG16_UNORM: usize = 60;
pub(crate) const PIXEL_FORMAT_RG16_SNORM: usize = 62;
pub(crate) const PIXEL_FORMAT_RG16_UINT: usize = 63;
pub(crate) const PIXEL_FORMAT_RG16_SINT: usize = 64;
pub(crate) const PIXEL_FORMAT_RG16_FLOAT: usize = 65;
pub(crate) const PIXEL_FORMAT_RGBA8_UNORM: usize = 70;
pub(crate) const PIXEL_FORMAT_RGBA8_UNORM_SRGB: usize = 71;
pub(crate) const PIXEL_FORMAT_RGBA8_SNORM: usize = 72;
pub(crate) const PIXEL_FORMAT_RGBA8_UINT: usize = 73;
pub(crate) const PIXEL_FORMAT_RGBA8_SINT: usize = 74;
pub(crate) const PIXEL_FORMAT_BGRA8_UNORM: usize = 80;
pub(crate) const PIXEL_FORMAT_BGRA8_UNORM_SRGB: usize = 81;
pub(crate) const PIXEL_FORMAT_RGB10_ALPHA2_UNORM: usize = 90;
pub(crate) const PIXEL_FORMAT_RGB10_ALPHA2_UINT: usize = 91;
pub(crate) const PIXEL_FORMAT_RG11_BLUE10_FLOAT: usize = 92;
pub(crate) const PIXEL_FORMAT_BGR10_ALPHA2_UNORM: usize = 94;
pub(crate) const PIXEL_FORMAT_RGB9_EXP5_FLOAT: usize = 93;
pub(crate) const PIXEL_FORMAT_RG32_UINT: usize = 103;
pub(crate) const PIXEL_FORMAT_RG32_SINT: usize = 104;
pub(crate) const PIXEL_FORMAT_RG32_FLOAT: usize = 105;
pub(crate) const PIXEL_FORMAT_RGBA16_UNORM: usize = 110;
pub(crate) const PIXEL_FORMAT_RGBA16_SNORM: usize = 112;
pub(crate) const PIXEL_FORMAT_RGBA16_UINT: usize = 113;
pub(crate) const PIXEL_FORMAT_RGBA16_SINT: usize = 114;
pub(crate) const PIXEL_FORMAT_RGBA16_FLOAT: usize = 115;
pub(crate) const PIXEL_FORMAT_RGBA32_UINT: usize = 123;
pub(crate) const PIXEL_FORMAT_RGBA32_SINT: usize = 124;
pub(crate) const PIXEL_FORMAT_RGBA32_FLOAT: usize = 125;
pub(crate) const PIXEL_FORMAT_PVRTC_RGB_TWO_BPP: usize = 160;
pub(crate) const PIXEL_FORMAT_PVRTC_RGB_TWO_BPP_SRGB: usize = 161;
pub(crate) const PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP: usize = 162;
pub(crate) const PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP_SRGB: usize = 163;
pub(crate) const PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP: usize = 164;
pub(crate) const PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP_SRGB: usize = 165;
pub(crate) const PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP: usize = 166;
pub(crate) const PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP_SRGB: usize = 167;
pub(crate) const PIXEL_FORMAT_EAC_RED11_UNORM: usize = 170;
pub(crate) const PIXEL_FORMAT_EAC_RED11_SNORM: usize = 172;
pub(crate) const PIXEL_FORMAT_EAC_RG11_UNORM: usize = 174;
pub(crate) const PIXEL_FORMAT_EAC_RG11_SNORM: usize = 176;
pub(crate) const PIXEL_FORMAT_EAC_RGBA8: usize = 178;
pub(crate) const PIXEL_FORMAT_EAC_RGBA8_SRGB: usize = 179;
pub(crate) const PIXEL_FORMAT_ETC2_RGB8: usize = 180;
pub(crate) const PIXEL_FORMAT_ETC2_RGB8_SRGB: usize = 181;
pub(crate) const PIXEL_FORMAT_ETC2_RGB8_ALPHA1: usize = 182;
pub(crate) const PIXEL_FORMAT_ETC2_RGB8_ALPHA1_SRGB: usize = 183;
pub(crate) const PIXEL_FORMAT_ASTC_4X4_SRGB: usize = 186;
pub(crate) const PIXEL_FORMAT_ASTC_5X4_SRGB: usize = 187;
pub(crate) const PIXEL_FORMAT_ASTC_5X5_SRGB: usize = 188;
pub(crate) const PIXEL_FORMAT_ASTC_6X5_SRGB: usize = 189;
pub(crate) const PIXEL_FORMAT_ASTC_6X6_SRGB: usize = 190;
pub(crate) const PIXEL_FORMAT_ASTC_8X5_SRGB: usize = 192;
pub(crate) const PIXEL_FORMAT_ASTC_8X6_SRGB: usize = 193;
pub(crate) const PIXEL_FORMAT_ASTC_8X8_SRGB: usize = 194;
pub(crate) const PIXEL_FORMAT_ASTC_10X5_SRGB: usize = 195;
pub(crate) const PIXEL_FORMAT_ASTC_10X6_SRGB: usize = 196;
pub(crate) const PIXEL_FORMAT_ASTC_10X8_SRGB: usize = 197;
pub(crate) const PIXEL_FORMAT_ASTC_10X10_SRGB: usize = 198;
pub(crate) const PIXEL_FORMAT_ASTC_12X10_SRGB: usize = 199;
pub(crate) const PIXEL_FORMAT_ASTC_12X12_SRGB: usize = 200;
pub(crate) const PIXEL_FORMAT_ASTC_4X4_LDR: usize = 204;
pub(crate) const PIXEL_FORMAT_ASTC_5X4_LDR: usize = 205;
pub(crate) const PIXEL_FORMAT_ASTC_5X5_LDR: usize = 206;
pub(crate) const PIXEL_FORMAT_ASTC_6X5_LDR: usize = 207;
pub(crate) const PIXEL_FORMAT_ASTC_6X6_LDR: usize = 208;
pub(crate) const PIXEL_FORMAT_ASTC_8X5_LDR: usize = 210;
pub(crate) const PIXEL_FORMAT_ASTC_8X6_LDR: usize = 211;
pub(crate) const PIXEL_FORMAT_ASTC_8X8_LDR: usize = 212;
pub(crate) const PIXEL_FORMAT_ASTC_10X5_LDR: usize = 213;
pub(crate) const PIXEL_FORMAT_ASTC_10X6_LDR: usize = 214;
pub(crate) const PIXEL_FORMAT_ASTC_10X8_LDR: usize = 215;
pub(crate) const PIXEL_FORMAT_ASTC_10X10_LDR: usize = 216;
pub(crate) const PIXEL_FORMAT_ASTC_12X10_LDR: usize = 217;
pub(crate) const PIXEL_FORMAT_ASTC_12X12_LDR: usize = 218;
/// Two pixels sharing their colour differences: bytes green, blue, green, red.
pub(crate) const PIXEL_FORMAT_GBGR422: usize = 240;
/// As `PIXEL_FORMAT_GBGR422` in the order blue, green, red, green.
pub(crate) const PIXEL_FORMAT_BGRG422: usize = 241;
pub(crate) const PIXEL_FORMAT_DEPTH16_UNORM: usize = 250;
pub(crate) const PIXEL_FORMAT_DEPTH32_FLOAT: usize = 252;
pub(crate) const PIXEL_FORMAT_STENCIL8: usize = 253;
pub(crate) const PIXEL_FORMAT_DEPTH24_UNORM_STENCIL8: usize = 255;
pub(crate) const PIXEL_FORMAT_DEPTH32_FLOAT_STENCIL8: usize = 260;

// `MTLStorageMode` and `MTLResourceOptions`
pub(super) const STORAGE_MODE_SHARED: usize = 0;
pub(super) const STORAGE_MODE_PRIVATE: usize = 2;
pub(super) const RESOURCE_STORAGE_MODE_SHIFT: usize = 4;
pub(super) const RESOURCE_STORAGE_MODE_MASK: usize = 0xF << RESOURCE_STORAGE_MODE_SHIFT;
pub(super) const RESOURCE_CPU_CACHE_MODE_MASK: usize = 0xF;

// `MTLTextureUsage`
pub(super) const TEXTURE_USAGE_SHADER_READ: usize = 1;
pub(super) const TEXTURE_USAGE_SHADER_WRITE: usize = 2;
pub(super) const TEXTURE_USAGE_RENDER_TARGET: usize = 4;

// `MTLLoadAction` and `MTLStoreAction`
pub(super) const LOAD_ACTION_DONT_CARE: usize = 0;
pub(super) const LOAD_ACTION_LOAD: usize = 1;
pub(super) const LOAD_ACTION_CLEAR: usize = 2;
pub(super) const STORE_ACTION_DONT_CARE: usize = 0;
pub(super) const STORE_ACTION_STORE: usize = 1;
pub(super) const STORE_ACTION_MULTISAMPLE_RESOLVE: usize = 2;
pub(super) const STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE: usize = 3;

// `MTLCompareFunction`
pub(super) const COMPARE_NEVER: usize = 0;
pub(super) const COMPARE_LESS: usize = 1;
pub(super) const COMPARE_EQUAL: usize = 2;
pub(super) const COMPARE_LESS_EQUAL: usize = 3;
pub(super) const COMPARE_GREATER: usize = 4;
pub(super) const COMPARE_NOT_EQUAL: usize = 5;
pub(super) const COMPARE_GREATER_EQUAL: usize = 6;
pub(super) const COMPARE_ALWAYS: usize = 7;

// `MTLStencilOperation`
pub(super) const STENCIL_KEEP: usize = 0;
pub(super) const STENCIL_ZERO: usize = 1;
pub(super) const STENCIL_REPLACE: usize = 2;
pub(super) const STENCIL_INCREMENT_CLAMP: usize = 3;
pub(super) const STENCIL_DECREMENT_CLAMP: usize = 4;
pub(super) const STENCIL_INVERT: usize = 5;
pub(super) const STENCIL_INCREMENT_WRAP: usize = 6;
pub(super) const STENCIL_DECREMENT_WRAP: usize = 7;

// `MTLBlendFactor` and `MTLBlendOperation`
pub(super) const BLEND_FACTOR_ZERO: usize = 0;
pub(super) const BLEND_FACTOR_ONE: usize = 1;
pub(super) const BLEND_FACTOR_SOURCE_COLOR: usize = 2;
pub(super) const BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR: usize = 3;
pub(super) const BLEND_FACTOR_SOURCE_ALPHA: usize = 4;
pub(super) const BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA: usize = 5;
pub(super) const BLEND_FACTOR_DESTINATION_COLOR: usize = 6;
pub(super) const BLEND_FACTOR_ONE_MINUS_DESTINATION_COLOR: usize = 7;
pub(super) const BLEND_FACTOR_DESTINATION_ALPHA: usize = 8;
pub(super) const BLEND_FACTOR_ONE_MINUS_DESTINATION_ALPHA: usize = 9;
pub(super) const BLEND_FACTOR_SOURCE_ALPHA_SATURATED: usize = 10;
pub(super) const BLEND_FACTOR_BLEND_COLOR: usize = 11;
pub(super) const BLEND_FACTOR_ONE_MINUS_BLEND_COLOR: usize = 12;
pub(super) const BLEND_FACTOR_BLEND_ALPHA: usize = 13;
pub(super) const BLEND_FACTOR_ONE_MINUS_BLEND_ALPHA: usize = 14;
pub(super) const BLEND_OPERATION_ADD: usize = 0;
pub(super) const BLEND_OPERATION_SUBTRACT: usize = 1;
pub(super) const BLEND_OPERATION_REVERSE_SUBTRACT: usize = 2;
pub(super) const BLEND_OPERATION_MIN: usize = 3;
pub(super) const BLEND_OPERATION_MAX: usize = 4;
pub(super) const COLOR_WRITE_MASK_ALL: usize = 0xF;

// `MTLCullMode`, `MTLWinding`, `MTLPrimitiveType`, `MTLIndexType`, `MTLVertexStepFunction`
pub(super) const CULL_NONE: usize = 0;
pub(super) const CULL_FRONT: usize = 1;
pub(super) const CULL_BACK: usize = 2;
pub(super) const WINDING_CLOCKWISE: usize = 0;
pub(super) const PRIMITIVE_POINT: usize = 0;
pub(super) const PRIMITIVE_LINE: usize = 1;
pub(super) const PRIMITIVE_LINE_STRIP: usize = 2;
pub(super) const PRIMITIVE_TRIANGLE: usize = 3;
pub(super) const PRIMITIVE_TRIANGLE_STRIP: usize = 4;
pub(super) const INDEX_TYPE_UINT16: usize = 0;
pub(super) const STEP_FUNCTION_CONSTANT: usize = 0;
pub(super) const STEP_FUNCTION_PER_VERTEX: usize = 1;
pub(super) const STEP_FUNCTION_PER_INSTANCE: usize = 2;

// `MTLSampler*`
pub(super) const SAMPLER_FILTER_NEAREST: usize = 0;
pub(super) const SAMPLER_FILTER_LINEAR: usize = 1;
pub(super) const SAMPLER_MIP_NOT_MIPMAPPED: usize = 0;
pub(super) const SAMPLER_MIP_NEAREST: usize = 1;
pub(super) const SAMPLER_MIP_LINEAR: usize = 2;
pub(super) const SAMPLER_ADDRESS_CLAMP_TO_EDGE: usize = 0;
pub(super) const SAMPLER_ADDRESS_MIRROR_CLAMP_TO_EDGE: usize = 1;
pub(super) const SAMPLER_ADDRESS_REPEAT: usize = 2;
pub(super) const SAMPLER_ADDRESS_MIRROR_REPEAT: usize = 3;
pub(super) const SAMPLER_ADDRESS_CLAMP_TO_ZERO: usize = 4;
pub(super) const SAMPLER_ADDRESS_CLAMP_TO_BORDER: usize = 5;
pub(super) const SAMPLER_BORDER_TRANSPARENT_BLACK: usize = 0;
pub(super) const SAMPLER_BORDER_OPAQUE_BLACK: usize = 1;
pub(super) const SAMPLER_BORDER_OPAQUE_WHITE: usize = 2;

// `MTLCommandBufferStatus` and `MTLFunctionType`
pub(super) const COMMAND_STATUS_NOT_ENQUEUED: usize = 0;
pub(super) const COMMAND_STATUS_ENQUEUED: usize = 1;
pub(super) const COMMAND_STATUS_COMMITTED: usize = 2;
pub(super) const COMMAND_STATUS_SCHEDULED: usize = 3;
pub(super) const COMMAND_STATUS_COMPLETED: usize = 4;
pub(super) const COMMAND_STATUS_ERROR: usize = 5;
pub(super) const FUNCTION_TYPE_VERTEX: usize = 1;
pub(super) const FUNCTION_TYPE_FRAGMENT: usize = 2;
pub(super) const FUNCTION_TYPE_KERNEL: usize = 3;

/// GLES 3 upload, layout, and classification metadata for an `MTLPixelFormat`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PixelFormatInfo {
    pub bytes_per_block: usize,
    pub block_width: usize,
    pub block_height: usize,
    pub gl_internal: u32,
    pub gl_format: u32,
    pub gl_type: u32,
    pub is_bgra: bool,
    pub is_depth: bool,
    pub is_stencil: bool,
    pub is_compressed: bool,
    pub pvrtc_two_bits: Option<bool>,
}

/// Registers Metal and MetalKit string error-domain constants.
pub(super) fn register_constants(registry: &mut Registry) {
    for (symbol, text) in [
        ("MTLLibraryErrorDomain", LIBRARY_ERROR_DOMAIN),
        ("MTLCommandBufferErrorDomain", COMMAND_BUFFER_ERROR_DOMAIN),
        ("MTKTextureLoaderErrorDomain", TEXTURE_LOADER_ERROR_DOMAIN),
    ]
    .into_iter()
    .chain(OPTION_NAMES.map(|name| (name, name)))
    {
        if registry.get(symbol).is_none() {
            registry.data(symbol, leak(string::make(text)));
        }
    }
}

/// Returns GLES 3 format mapping and byte layout metadata for an Apple `MTLPixelFormat`.
pub(crate) fn pixel_format_info(format: usize) -> PixelFormatInfo {
    const fn plain(bytes_per_block: usize, gl_internal: u32, gl_format: u32, gl_type: u32) -> PixelFormatInfo {
        PixelFormatInfo {
            bytes_per_block,
            block_width: 1,
            block_height: 1,
            gl_internal,
            gl_format,
            gl_type,
            is_bgra: false,
            is_depth: false,
            is_stencil: false,
            is_compressed: false,
            pvrtc_two_bits: None,
        }
    }
    const fn compressed(
        bytes_per_block: usize,
        block_width: usize,
        block_height: usize,
        gl_internal: u32,
    ) -> PixelFormatInfo {
        PixelFormatInfo {
            bytes_per_block,
            block_width,
            block_height,
            gl_internal,
            gl_format: 0x1908,
            gl_type: 0x1401,
            is_bgra: false,
            is_depth: false,
            is_stencil: false,
            is_compressed: true,
            pvrtc_two_bits: None,
        }
    }
    const fn pvrtc(two_bits: bool, srgb: bool) -> PixelFormatInfo {
        PixelFormatInfo {
            bytes_per_block: 8,
            block_width: if two_bits { 8 } else { 4 },
            block_height: 4,
            gl_internal: if srgb { 0x8C43 } else { 0x8058 },
            gl_format: 0x1908,
            gl_type: 0x1401,
            is_bgra: false,
            is_depth: false,
            is_stencil: false,
            is_compressed: false,
            pvrtc_two_bits: Some(two_bits),
        }
    }

    match format {
        PIXEL_FORMAT_ALPHA8_UNORM | PIXEL_FORMAT_RED8_UNORM | PIXEL_FORMAT_RED8_UNORM_SRGB => {
            plain(1, 0x8229, 0x1903, 0x1401)
        }
        PIXEL_FORMAT_RED8_SNORM => plain(1, 0x8F94, 0x1903, 0x1400),
        PIXEL_FORMAT_RED8_UINT => plain(1, 0x8232, 0x8D94, 0x1401),
        PIXEL_FORMAT_RED8_SINT => plain(1, 0x8231, 0x8D94, 0x1400),
        PIXEL_FORMAT_RED16_UNORM => plain(2, 0x822A, 0x1903, 0x1403),
        PIXEL_FORMAT_RED16_UINT => plain(2, 0x8234, 0x8D94, 0x1403),
        PIXEL_FORMAT_RED16_SNORM => plain(2, 0x8F98, 0x1903, 0x1402),
        PIXEL_FORMAT_RED16_SINT => plain(2, 0x8233, 0x8D94, 0x1402),
        PIXEL_FORMAT_RED16_FLOAT => plain(2, 0x822D, 0x1903, 0x140B),
        PIXEL_FORMAT_RG8_UNORM | PIXEL_FORMAT_RG8_UNORM_SRGB => plain(2, 0x822B, 0x8227, 0x1401),
        PIXEL_FORMAT_RG8_SNORM => plain(2, 0x8F95, 0x8227, 0x1400),
        PIXEL_FORMAT_RG8_UINT => plain(2, 0x8238, 0x8228, 0x1401),
        PIXEL_FORMAT_RG8_SINT => plain(2, 0x8237, 0x8228, 0x1400),
        PIXEL_FORMAT_BGR565_UNORM => plain(2, 0x8D62, 0x1907, 0x8363),
        PIXEL_FORMAT_ABGR1555_UNORM | PIXEL_FORMAT_BGR5551_UNORM => plain(2, 0x8057, 0x1908, 0x8034),
        PIXEL_FORMAT_ABGR4_UNORM => plain(2, 0x8056, 0x1908, 0x8033),
        PIXEL_FORMAT_RED32_UINT => plain(4, 0x8236, 0x8D94, 0x1405),
        PIXEL_FORMAT_RED32_SINT => plain(4, 0x8235, 0x8D94, 0x1404),
        PIXEL_FORMAT_RED32_FLOAT => plain(4, 0x822E, 0x1903, 0x1406),
        PIXEL_FORMAT_RG16_UNORM => plain(4, 0x822C, 0x8227, 0x1403),
        PIXEL_FORMAT_RG16_UINT => plain(4, 0x823A, 0x8228, 0x1403),
        PIXEL_FORMAT_RG16_SNORM => plain(4, 0x8F99, 0x8227, 0x1402),
        PIXEL_FORMAT_RG16_SINT => plain(4, 0x8239, 0x8228, 0x1402),
        PIXEL_FORMAT_RG16_FLOAT => plain(4, 0x822F, 0x8227, 0x140B),
        PIXEL_FORMAT_RGBA8_UNORM => plain(4, 0x8058, 0x1908, 0x1401),
        PIXEL_FORMAT_RGBA8_UNORM_SRGB => plain(4, 0x8C43, 0x1908, 0x1401),
        PIXEL_FORMAT_RGBA8_SNORM => plain(4, 0x8F97, 0x1908, 0x1400),
        PIXEL_FORMAT_RGBA8_UINT => plain(4, 0x8D7C, 0x8D99, 0x1401),
        PIXEL_FORMAT_RGBA8_SINT => plain(4, 0x8D8E, 0x8D99, 0x1400),
        PIXEL_FORMAT_BGRA8_UNORM => PixelFormatInfo {
            is_bgra: true,
            ..plain(4, 0x8058, 0x1908, 0x1401)
        },
        PIXEL_FORMAT_BGRA8_UNORM_SRGB => PixelFormatInfo {
            is_bgra: true,
            ..plain(4, 0x8C43, 0x1908, 0x1401)
        },
        PIXEL_FORMAT_RGB10_ALPHA2_UNORM => plain(4, 0x8059, 0x1908, 0x8368),
        PIXEL_FORMAT_RGB10_ALPHA2_UINT => plain(4, 0x906F, 0x8D99, 0x8368),
        PIXEL_FORMAT_RG11_BLUE10_FLOAT => plain(4, 0x8C3A, 0x1907, 0x8C3B),
        PIXEL_FORMAT_RGB9_EXP5_FLOAT => plain(4, 0x8C3D, 0x1907, 0x8C3E),
        PIXEL_FORMAT_RG32_UINT => plain(8, 0x823C, 0x8228, 0x1405),
        PIXEL_FORMAT_RG32_SINT => plain(8, 0x823B, 0x8228, 0x1404),
        PIXEL_FORMAT_RG32_FLOAT => plain(8, 0x8230, 0x8227, 0x1406),
        PIXEL_FORMAT_RGBA16_UNORM => plain(8, 0x805B, 0x1908, 0x1403),
        PIXEL_FORMAT_RGBA16_UINT => plain(8, 0x8D76, 0x8D99, 0x1403),
        PIXEL_FORMAT_RGBA16_SNORM => plain(8, 0x8F9B, 0x1908, 0x1402),
        PIXEL_FORMAT_RGBA16_SINT => plain(8, 0x8D88, 0x8D99, 0x1402),
        PIXEL_FORMAT_RGBA16_FLOAT => plain(8, 0x881A, 0x1908, 0x140B),
        PIXEL_FORMAT_RGBA32_UINT => plain(16, 0x8D70, 0x8D99, 0x1405),
        PIXEL_FORMAT_RGBA32_SINT => plain(16, 0x8D82, 0x8D99, 0x1404),
        PIXEL_FORMAT_RGBA32_FLOAT => plain(16, 0x8814, 0x1908, 0x1406),
        PIXEL_FORMAT_PVRTC_RGB_TWO_BPP | PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP => pvrtc(true, false),
        PIXEL_FORMAT_PVRTC_RGB_TWO_BPP_SRGB | PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP_SRGB => pvrtc(true, true),
        PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP | PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP => pvrtc(false, false),
        PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP_SRGB | PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP_SRGB => pvrtc(false, true),
        PIXEL_FORMAT_EAC_RED11_UNORM => compressed(8, 4, 4, 0x9270),
        PIXEL_FORMAT_EAC_RED11_SNORM => compressed(8, 4, 4, 0x9271),
        PIXEL_FORMAT_EAC_RG11_UNORM => compressed(16, 4, 4, 0x9272),
        PIXEL_FORMAT_EAC_RG11_SNORM => compressed(16, 4, 4, 0x9273),
        PIXEL_FORMAT_ETC2_RGB8 => compressed(8, 4, 4, 0x9274),
        PIXEL_FORMAT_ETC2_RGB8_SRGB => compressed(8, 4, 4, 0x9275),
        PIXEL_FORMAT_ETC2_RGB8_ALPHA1 => compressed(8, 4, 4, 0x9276),
        PIXEL_FORMAT_ETC2_RGB8_ALPHA1_SRGB => compressed(8, 4, 4, 0x9277),
        PIXEL_FORMAT_EAC_RGBA8 => compressed(16, 4, 4, 0x9278),
        PIXEL_FORMAT_EAC_RGBA8_SRGB => compressed(16, 4, 4, 0x9279),
        PIXEL_FORMAT_ASTC_4X4_LDR => compressed(16, 4, 4, 0x93B0),
        PIXEL_FORMAT_ASTC_5X4_LDR => compressed(16, 5, 4, 0x93B1),
        PIXEL_FORMAT_ASTC_5X5_LDR => compressed(16, 5, 5, 0x93B2),
        PIXEL_FORMAT_ASTC_6X5_LDR => compressed(16, 6, 5, 0x93B3),
        PIXEL_FORMAT_ASTC_6X6_LDR => compressed(16, 6, 6, 0x93B4),
        PIXEL_FORMAT_ASTC_8X5_LDR => compressed(16, 8, 5, 0x93B5),
        PIXEL_FORMAT_ASTC_8X6_LDR => compressed(16, 8, 6, 0x93B6),
        PIXEL_FORMAT_ASTC_8X8_LDR => compressed(16, 8, 8, 0x93B7),
        PIXEL_FORMAT_ASTC_10X5_LDR => compressed(16, 10, 5, 0x93B8),
        PIXEL_FORMAT_ASTC_10X6_LDR => compressed(16, 10, 6, 0x93B9),
        PIXEL_FORMAT_ASTC_10X8_LDR => compressed(16, 10, 8, 0x93BA),
        PIXEL_FORMAT_ASTC_10X10_LDR => compressed(16, 10, 10, 0x93BB),
        PIXEL_FORMAT_ASTC_12X10_LDR => compressed(16, 12, 10, 0x93BC),
        PIXEL_FORMAT_ASTC_12X12_LDR => compressed(16, 12, 12, 0x93BD),
        PIXEL_FORMAT_ASTC_4X4_SRGB => compressed(16, 4, 4, 0x93D0),
        PIXEL_FORMAT_ASTC_5X4_SRGB => compressed(16, 5, 4, 0x93D1),
        PIXEL_FORMAT_ASTC_5X5_SRGB => compressed(16, 5, 5, 0x93D2),
        PIXEL_FORMAT_ASTC_6X5_SRGB => compressed(16, 6, 5, 0x93D3),
        PIXEL_FORMAT_ASTC_6X6_SRGB => compressed(16, 6, 6, 0x93D4),
        PIXEL_FORMAT_ASTC_8X5_SRGB => compressed(16, 8, 5, 0x93D5),
        PIXEL_FORMAT_ASTC_8X6_SRGB => compressed(16, 8, 6, 0x93D6),
        PIXEL_FORMAT_ASTC_8X8_SRGB => compressed(16, 8, 8, 0x93D7),
        PIXEL_FORMAT_ASTC_10X5_SRGB => compressed(16, 10, 5, 0x93D8),
        PIXEL_FORMAT_ASTC_10X6_SRGB => compressed(16, 10, 6, 0x93D9),
        PIXEL_FORMAT_ASTC_10X8_SRGB => compressed(16, 10, 8, 0x93DA),
        PIXEL_FORMAT_ASTC_10X10_SRGB => compressed(16, 10, 10, 0x93DB),
        PIXEL_FORMAT_ASTC_12X10_SRGB => compressed(16, 12, 10, 0x93DC),
        PIXEL_FORMAT_ASTC_12X12_SRGB => compressed(16, 12, 12, 0x93DD),
        PIXEL_FORMAT_DEPTH16_UNORM => PixelFormatInfo {
            is_depth: true,
            ..plain(2, 0x81A5, 0x1902, 0x1403)
        },
        PIXEL_FORMAT_DEPTH32_FLOAT => PixelFormatInfo {
            is_depth: true,
            ..plain(4, 0x8CAC, 0x1902, 0x1406)
        },
        PIXEL_FORMAT_STENCIL8 => PixelFormatInfo {
            is_stencil: true,
            ..plain(1, 0x8D48, 0x1901, 0x1401)
        },
        PIXEL_FORMAT_DEPTH24_UNORM_STENCIL8 => PixelFormatInfo {
            is_depth: true,
            is_stencil: true,
            ..plain(4, 0x88F0, 0x84F9, 0x84FA)
        },
        PIXEL_FORMAT_DEPTH32_FLOAT_STENCIL8 => PixelFormatInfo {
            is_depth: true,
            is_stencil: true,
            ..plain(8, 0x8CAD, 0x84F9, 0x8DAD)
        },
        // BGR10A2, and the stencil of a depth picture.
        PIXEL_FORMAT_BGR10_ALPHA2_UNORM => plain(4, 0x8059, 0x1908, 0x8368),
        261 => plain(8, 0x8CAD, 0x84F9, 0x8DAD),
        262 => plain(4, 0x88F0, 0x84F9, 0x84FA),
        // The float ASTC formats (222 to 236) have the block sizes of the LDR ones, 18 below them.
        222..=236 => pixel_format_info(format - 18),
        PIXEL_FORMAT_GBGR422 | PIXEL_FORMAT_BGRG422 => PixelFormatInfo {
            block_width: 2,
            ..plain(4, 0x8058, 0x1908, 0x1401)
        },
        // BC1 and BC4 keep a block of 4 by 4 pixels in 8 bytes, the other BC kinds in 16.
        130 | 131 | 140 | 141 => compressed(8, 4, 4, 0x8058),
        132..=135 | 142 | 143 | 150..=153 => compressed(16, 4, 4, 0x8058),
        _ => plain(4, 0x8058, 0x1908, 0x1401),
    }
}
