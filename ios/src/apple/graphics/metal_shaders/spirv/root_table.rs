//! Where each thing lies in the root table, the uniform block (set 0, binding 0) every stage reads.
//!
//! Used by the translator to declare and read the block, and by the Vulkan chip side to fill it.
//! Uses nothing. Byte offsets in scalar layout.
//!
//! Main parts, in order: the buffer addresses, draw and dispatch numbers, the places of textures
//! and samplers, grid sizes, sample positions, shared memory lengths, fixed samplers, the table's
//! size, and what only tessellation shaders or tile functions read past its end.

/// 31 `u64` addresses of the buffer slots 0..30.
pub const BUFFERS_AT: u32 = 0;
pub const BUFFER_SLOTS: u32 = 31;
/// `i32`, the number added to every index of a draw.
pub const FIRST_VERTEX_AT: u32 = 248;
/// `u32`, the first instance a draw asks for.
pub const FIRST_INSTANCE_AT: u32 = 252;
/// 128 `u32` places of the texture slots in the big set.
pub const TEXTURES_AT: u32 = 256;
pub const TEXTURE_SLOTS: u32 = 128;
/// 16 `u32` places of the sampler slots.
pub const SAMPLERS_AT: u32 = 768;
pub const SAMPLER_SLOTS: u32 = 16;
/// Every sampler lies twice in the big set: at its place as made, and this much further on without
/// its comparison, which lookups that compare nothing take.
pub const PLAIN_SAMPLERS_FROM: u32 = 1024;
/// 3 `u32`: threads in the grid.
pub const GRID_AT: u32 = 832;
/// 3 `u32`: threads per group.
pub const GROUP_AT: u32 = 844;
/// 3 `u32`: groups in the grid.
pub const GROUPS_AT: u32 = 856;
pub const TARGET_LAYER_AT: u32 = 868;
pub const TARGET_VIEWPORT_AT: u32 = 872;
pub const SAMPLE_COUNT_AT: u32 = 876;
/// 16 pairs of `f32`.
pub const SAMPLE_POSITIONS_AT: u32 = 880;
/// 31 `u32`: the lengths of threadgroup memory in 32-bit words.
pub const SHARED_WORDS_AT: u32 = 1008;
/// 16 `u32` places of the samplers written in the shader, in `SpirvShader::fixed_samplers` order.
pub const FIXED_SAMPLERS_AT: u32 = 1132;
pub const FIXED_SAMPLER_SLOTS: u32 = 16;
pub const ROOT_BYTES: u32 = 1200;
/// `u64`: the address of the tessellation factor buffer, read only by the control stage of a
/// `[[patch]]` pipeline, whose table is therefore 16 bytes longer.
pub const TESSELLATION_FACTORS_AT: u32 = 1200;
/// `f32`: the factor scale the game set.
pub const TESSELLATION_SCALE_AT: u32 = 1208;
/// `u32`: how many patches each instance has in the factor buffer (0 when all share them).
pub const TESSELLATION_INSTANCE_STRIDE_AT: u32 = 1212;
pub const TESSELLATION_ROOT_BYTES: u32 = 1216;
/// `u64`: the address of the buffer that stands for tile memory, read only by tile functions that
/// lay their imageblock out themselves; their table is this much longer.
pub const IMAGEBLOCK_AT: u32 = 1216;
/// `u32`: pixels in one row of the pass.
pub const IMAGEBLOCK_ROW_AT: u32 = 1224;
/// `u32`: bytes from one sample's record to the next, the pass's imageblock sample length.
pub const IMAGEBLOCK_STRIDE_AT: u32 = 1228;
pub const IMAGEBLOCK_ROOT_BYTES: u32 = 1232;
pub(super) const SAMPLE_POSITION_SLOTS: u32 = 16;
