//! The two small shaders that lay a picture over a game's render pass, written as SPIR-V words.
//!
//! Used by `super::vulkan_pipelines`, for the scenes `super::picture_passes` draws into a game's
//! encoder. They do what the Metal source in `picture_passes` does: a strip of four corners, and a
//! sample of texture 0 with sampler 0, found through the fragment stage's root table.
//!
//! Main parts, in order: `Words`, the assembler; `vertex` and `fragment`.

use crate::apple::graphics::metal_shaders::root_table::{SAMPLERS_AT, TEXTURES_AT};

const MAGIC: u32 = 0x0723_0203;
/// SPIR-V 1.5, which Vulkan 1.2 takes.
const VERSION: u32 = 0x0001_0500;

const CAPABILITY_SHADER: u32 = 1;
const CAPABILITY_SAMPLED_IMAGE_ARRAY_DYNAMIC_INDEXING: u32 = 29;
const CAPABILITY_RUNTIME_DESCRIPTOR_ARRAY: u32 = 5302;

const STORAGE_UNIFORM_CONSTANT: u32 = 0;
const STORAGE_INPUT: u32 = 1;
const STORAGE_UNIFORM: u32 = 2;
const STORAGE_OUTPUT: u32 = 3;

const DECORATION_BLOCK: u32 = 2;
const DECORATION_BUILT_IN: u32 = 11;
const DECORATION_LOCATION: u32 = 30;
const DECORATION_BINDING: u32 = 33;
const DECORATION_DESCRIPTOR_SET: u32 = 34;
const DECORATION_OFFSET: u32 = 35;

const BUILT_IN_POSITION: u32 = 0;
const BUILT_IN_VERTEX_INDEX: u32 = 42;

/// Instructions as they are put together.
#[derive(Default)]
struct Words(Vec<u32>);

impl Words {
    fn put(&mut self, operation: u32, operands: &[u32]) {
        self.0.push(((operands.len() as u32 + 1) << 16) | operation);
        self.0.extend_from_slice(operands);
    }

    /// An entry point named `main`, with every global it uses.
    fn entry(&mut self, model: u32, function: u32, globals: &[u32]) {
        let mut operands = vec![model, function, u32::from_le_bytes(*b"main"), 0];
        operands.extend_from_slice(globals);
        self.put(15, &operands);
    }

    /// The module with its header; `bound` is one more than the largest number used.
    fn module(self, bound: u32) -> Vec<u32> {
        let mut words = vec![MAGIC, VERSION, 0, bound, 0];
        words.extend(self.0);
        words
    }
}

/// Four corners of the whole viewport, with the place of each in the picture.
pub(super) fn vertex() -> Vec<u32> {
    // The numbers of types, constants, variables and results.
    const MAIN: u32 = 1;
    const VOID: u32 = 2;
    const TAKES_NOTHING: u32 = 3;
    const FLOAT: u32 = 4;
    const TWO: u32 = 5;
    const FOUR: u32 = 6;
    const INT: u32 = 7;
    const IN_INT: u32 = 8;
    const OUT_FOUR: u32 = 9;
    const OUT_TWO: u32 = 10;
    const NUMBER: u32 = 11;
    const POSITION: u32 = 12;
    const SPOT: u32 = 13;
    const ONE_INT: u32 = 14;
    const ZERO: u32 = 15;
    const ONE: u32 = 16;
    const MINUS_ONE: u32 = 17;
    const TWICE: u32 = 18;
    const MINUS_TWICE: u32 = 19;
    let mut words = Words::default();
    words.put(17, &[CAPABILITY_SHADER]);
    words.put(14, &[0, 1]);
    words.entry(0, MAIN, &[NUMBER, POSITION, SPOT]);
    words.put(71, &[NUMBER, DECORATION_BUILT_IN, BUILT_IN_VERTEX_INDEX]);
    words.put(71, &[POSITION, DECORATION_BUILT_IN, BUILT_IN_POSITION]);
    words.put(71, &[SPOT, DECORATION_LOCATION, 0]);
    words.put(19, &[VOID]);
    words.put(33, &[TAKES_NOTHING, VOID]);
    words.put(22, &[FLOAT, 32]);
    words.put(23, &[TWO, FLOAT, 2]);
    words.put(23, &[FOUR, FLOAT, 4]);
    words.put(21, &[INT, 32, 1]);
    words.put(32, &[IN_INT, STORAGE_INPUT, INT]);
    words.put(32, &[OUT_FOUR, STORAGE_OUTPUT, FOUR]);
    words.put(32, &[OUT_TWO, STORAGE_OUTPUT, TWO]);
    words.put(43, &[INT, ONE_INT, 1]);
    for (number, value) in [
        (ZERO, 0.0f32),
        (ONE, 1.0),
        (MINUS_ONE, -1.0),
        (TWICE, 2.0),
        (MINUS_TWICE, -2.0),
    ] {
        words.put(43, &[FLOAT, number, value.to_bits()]);
    }
    words.put(59, &[IN_INT, NUMBER, STORAGE_INPUT]);
    words.put(59, &[OUT_FOUR, POSITION, STORAGE_OUTPUT]);
    words.put(59, &[OUT_TWO, SPOT, STORAGE_OUTPUT]);
    words.put(54, &[VOID, MAIN, 0, TAKES_NOTHING]);
    words.put(248, &[20]);
    words.put(61, &[INT, 21, NUMBER]);
    // across = number & 1, down = number >> 1
    words.put(199, &[INT, 22, 21, ONE_INT]);
    words.put(195, &[INT, 23, 21, ONE_INT]);
    words.put(111, &[FLOAT, 24, 22]);
    words.put(111, &[FLOAT, 25, 23]);
    // position = (across * 2 - 1, 1 - down * 2, 0, 1)
    words.put(133, &[FLOAT, 26, 24, TWICE]);
    words.put(129, &[FLOAT, 27, 26, MINUS_ONE]);
    words.put(133, &[FLOAT, 28, 25, MINUS_TWICE]);
    words.put(129, &[FLOAT, 29, 28, ONE]);
    words.put(80, &[FOUR, 30, 27, 29, ZERO, ONE]);
    words.put(62, &[POSITION, 30]);
    words.put(80, &[TWO, 31, 24, 25]);
    words.put(62, &[SPOT, 31]);
    words.put(253, &[]);
    words.put(56, &[]);
    words.module(32)
}

/// The picture's color at a place, through texture 0 and sampler 0.
pub(super) fn fragment() -> Vec<u32> {
    const MAIN: u32 = 1;
    const VOID: u32 = 2;
    const TAKES_NOTHING: u32 = 3;
    const FLOAT: u32 = 4;
    const TWO: u32 = 5;
    const FOUR: u32 = 6;
    const UINT: u32 = 7;
    const ROOT: u32 = 8;
    const ROOT_POINTER: u32 = 9;
    const NUMBER_POINTER: u32 = 10;
    const IMAGE: u32 = 11;
    const IMAGES: u32 = 12;
    const IMAGES_POINTER: u32 = 13;
    const IMAGE_POINTER: u32 = 14;
    const SAMPLER: u32 = 15;
    const SAMPLERS: u32 = 16;
    const SAMPLERS_POINTER: u32 = 17;
    const SAMPLER_POINTER: u32 = 18;
    const SAMPLED: u32 = 19;
    const IN_TWO: u32 = 20;
    const OUT_FOUR: u32 = 21;
    const ZERO: u32 = 22;
    const ONE: u32 = 23;
    const ROOT_TABLE: u32 = 24;
    const TEXTURES: u32 = 25;
    const SAMPLER_LIST: u32 = 26;
    const SPOT: u32 = 27;
    const COLOR: u32 = 28;
    let mut words = Words::default();
    words.put(17, &[CAPABILITY_SHADER]);
    words.put(17, &[CAPABILITY_SAMPLED_IMAGE_ARRAY_DYNAMIC_INDEXING]);
    words.put(17, &[CAPABILITY_RUNTIME_DESCRIPTOR_ARRAY]);
    words.put(14, &[0, 1]);
    words.entry(4, MAIN, &[ROOT_TABLE, TEXTURES, SAMPLER_LIST, SPOT, COLOR]);
    words.put(16, &[MAIN, 7]);
    words.put(71, &[ROOT, DECORATION_BLOCK]);
    words.put(72, &[ROOT, 0, DECORATION_OFFSET, TEXTURES_AT]);
    words.put(72, &[ROOT, 1, DECORATION_OFFSET, SAMPLERS_AT]);
    // The fragment stage's root table is binding 1 of set 0; textures and samplers are set 1.
    for (variable, set, binding) in [(ROOT_TABLE, 0, 1), (TEXTURES, 1, 0), (SAMPLER_LIST, 1, 2)] {
        words.put(71, &[variable, DECORATION_DESCRIPTOR_SET, set]);
        words.put(71, &[variable, DECORATION_BINDING, binding]);
    }
    words.put(71, &[SPOT, DECORATION_LOCATION, 0]);
    words.put(71, &[COLOR, DECORATION_LOCATION, 0]);
    words.put(19, &[VOID]);
    words.put(33, &[TAKES_NOTHING, VOID]);
    words.put(22, &[FLOAT, 32]);
    words.put(23, &[TWO, FLOAT, 2]);
    words.put(23, &[FOUR, FLOAT, 4]);
    words.put(21, &[UINT, 32, 0]);
    words.put(30, &[ROOT, UINT, UINT]);
    words.put(32, &[ROOT_POINTER, STORAGE_UNIFORM, ROOT]);
    words.put(32, &[NUMBER_POINTER, STORAGE_UNIFORM, UINT]);
    // A 2D picture that is sampled.
    words.put(25, &[IMAGE, FLOAT, 1, 0, 0, 0, 1, 0]);
    words.put(29, &[IMAGES, IMAGE]);
    words.put(32, &[IMAGES_POINTER, STORAGE_UNIFORM_CONSTANT, IMAGES]);
    words.put(32, &[IMAGE_POINTER, STORAGE_UNIFORM_CONSTANT, IMAGE]);
    words.put(26, &[SAMPLER]);
    words.put(29, &[SAMPLERS, SAMPLER]);
    words.put(32, &[SAMPLERS_POINTER, STORAGE_UNIFORM_CONSTANT, SAMPLERS]);
    words.put(32, &[SAMPLER_POINTER, STORAGE_UNIFORM_CONSTANT, SAMPLER]);
    words.put(27, &[SAMPLED, IMAGE]);
    words.put(32, &[IN_TWO, STORAGE_INPUT, TWO]);
    words.put(32, &[OUT_FOUR, STORAGE_OUTPUT, FOUR]);
    words.put(43, &[UINT, ZERO, 0]);
    words.put(43, &[UINT, ONE, 1]);
    words.put(59, &[ROOT_POINTER, ROOT_TABLE, STORAGE_UNIFORM]);
    words.put(59, &[IMAGES_POINTER, TEXTURES, STORAGE_UNIFORM_CONSTANT]);
    words.put(59, &[SAMPLERS_POINTER, SAMPLER_LIST, STORAGE_UNIFORM_CONSTANT]);
    words.put(59, &[IN_TWO, SPOT, STORAGE_INPUT]);
    words.put(59, &[OUT_FOUR, COLOR, STORAGE_OUTPUT]);
    words.put(54, &[VOID, MAIN, 0, TAKES_NOTHING]);
    words.put(248, &[29]);
    words.put(65, &[NUMBER_POINTER, 30, ROOT_TABLE, ZERO]);
    words.put(61, &[UINT, 31, 30]);
    words.put(65, &[NUMBER_POINTER, 32, ROOT_TABLE, ONE]);
    words.put(61, &[UINT, 33, 32]);
    words.put(65, &[IMAGE_POINTER, 34, TEXTURES, 31]);
    words.put(61, &[IMAGE, 35, 34]);
    words.put(65, &[SAMPLER_POINTER, 36, SAMPLER_LIST, 33]);
    words.put(61, &[SAMPLER, 37, 36]);
    words.put(86, &[SAMPLED, 38, 35, 37]);
    words.put(61, &[TWO, 39, SPOT]);
    words.put(87, &[FOUR, 40, 38, 39]);
    words.put(62, &[COLOR, 40]);
    words.put(253, &[]);
    words.put(56, &[]);
    words.module(41)
}
