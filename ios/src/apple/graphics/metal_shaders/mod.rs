//! Pure-Rust Metal shader compiler frontend translating `.metallib` AIR bitcode and MSL to GLSL ES.
//!
//! Used by the Metal-over-GLES3 runtime to compile precompiled `.metallib` archives and runtime
//! Metal Shading Language sources into valid OpenGL ES 3.00 vertex/fragment shaders and OpenGL ES
//! 3.10 compute shaders.
//!
//! Both paths share `glsl_shapes` (types and Metal sizes) and `glsl_memory` (buffer reads at
//! Metal's byte offsets). The `bitcode*` and `air_*` modules serve `.metallib` archives, and the
//! `msl_*` modules serve source strings.
//!
//! Main parts, in order: internal module declarations, public shader reflection and library types
//! (`ShaderStage`, `ResourceKind`, `SamplerChoice`, `FunctionConstant`, `ResourceBinding`,
//! `VertexAttribute`, `TranslatedFunction`, `ShaderLibrary`), and the `compile_metallib` and `compile_msl` entry points.

mod air_corners;
mod air_held;
mod air_inline;
mod air_instructions;
mod air_intrinsics;
mod air_math;
mod air_memory;
mod air_metadata;
mod air_operators;
mod air_samplers;
mod air_to_glsl;
mod air_values;
mod argument_layouts;
mod bitcode;
mod bitcode_functions;
mod bitcode_metadata;
mod bitcode_model;
mod bitcode_reader;
mod glsl_memory;
mod glsl_shapes;
mod glsl_subgroups;
mod glsl_textures;
mod linking;
mod metallib;
mod msl_argument_buffers;
mod msl_attributes;
mod msl_builtins;
mod msl_condition;
mod msl_constants;
mod msl_expressions;
mod msl_helper_dispatch;
mod msl_helpers;
mod msl_lexer;
mod msl_members;
mod msl_operators;
mod msl_parser;
mod msl_pointers;
mod msl_preprocess;
#[cfg(test)]
mod msl_reading_tests;
mod msl_resources;
mod msl_samplers;
mod msl_scope;
mod msl_special_calls;
mod msl_statement_parser;
mod msl_statements;
mod msl_tables;
mod msl_templates;
mod msl_texture_arrays;
mod msl_textures;
mod msl_to_glsl;
mod msl_type_parser;
mod msl_types;
mod reflection;

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

pub use argument_layouts::{ArgumentLayout, ArgumentSlot, HeldKind, HELD_BYTES};
pub(crate) use bitcode_model::{AirConstant, AirFunction, AirGlobalValue, AirInstruction, AirModule};
pub(crate) use glsl_shapes::STRAIGHT_MARK;
pub use linking::{function_number, signatures, Signature};
pub use reflection::{
    ReflectedArgument, ReflectedArgumentKind, ReflectedArray, ReflectedMember, ReflectedStruct, DATA_TYPE_ARRAY,
    DATA_TYPE_NONE, DATA_TYPE_POINTER, DATA_TYPE_STRUCT,
};

/// The line that sets a compute shader's group size, which the game only names when it runs it.
pub const GROUP_SIZE_LINE: &str = "layout(local_size_x = 1, local_size_y = 1, local_size_z = 1) in;";
/// Stands at the start of a compute shader, where threads outside the grid must stop.
pub const GRID_GUARD_LINE: &str = "// threads outside the grid stop here";
/// Followed by a buffer's index: how many 32-bit words the game gives that shared memory.
pub const SHARED_WORDS: &str = "SHARED_WORDS_";
/// Ends the name of the uniform that says at which 32-bit word a kernel's buffer starts.
pub const STORAGE_START: &str = "_start";
/// The uniform that holds the first copy a draw asks for.
pub const FIRST_INSTANCE: &str = "first_instance";
/// The uniform that holds the number added to every index of a draw.
pub const FIRST_VERTEX: &str = "first_vertex";
/// The uniform naming which render-target array layer the current pass draw targets.
pub const TARGET_LAYER: &str = "metal_target_layer";
/// The uniform naming which viewport index the current pass draw targets.
pub const TARGET_VIEWPORT: &str = "metal_target_viewport";
/// The uniform array holding active framebuffer MSAA sample positions (`.xy` per sample).
pub const SAMPLE_POSITIONS: &str = "metal_sample_positions";
/// Set in a sampler written in a shader when its coordinates count pixels.
pub const FIXED_SAMPLER_COUNTS_PIXELS: u64 = 1 << 15;

/// The first number of the things a shader takes out of an argument buffer, above any a game uses.
pub const FIRST_HELD_INDEX: u32 = 1 << 16;

/// Execution stage of a translated Metal shader entry point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
}

/// Kind of shader resource bound to a Metal index slot.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    Buffer,
    Texture2D,
    TextureCube,
    Texture3D,
    Texture2DArray,
    TextureCubeArray,
    /// Several samples for each pixel, which a shader reads one by one.
    Texture2DSamples,
    /// Layered multisampled 2D texture array.
    Texture2DSamplesArray,
    Sampler,
}

/// Which sampler a shader looks at a texture with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SamplerChoice {
    /// None: the shader only reads single pixels.
    #[default]
    Unsampled,
    /// The one the game sets at this index.
    Slot(u32),
    /// One written in the shader itself, packed the way Apple's compiler does.
    Fixed(u64),
}

/// A constant that a game may set when it asks for a function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionConstant {
    pub name: String,
    /// The type's Metal name, as in `bool` or `float4`.
    pub type_name: String,
    pub index: u32,
}

/// The values a game gives for function constants, as raw bytes.
#[derive(Clone, Debug, Default)]
pub struct ConstantValues {
    pub by_index: HashMap<u32, Vec<u8>>,
    pub by_name: HashMap<String, Vec<u8>>,
}

impl ConstantValues {
    /// The bytes given for a constant, or `None` when the game left it out.
    pub fn bytes(&self, constant: &FunctionConstant) -> Option<&[u8]> {
        let given = self
            .by_index
            .get(&constant.index)
            .or_else(|| self.by_name.get(&constant.name));
        given.map(Vec::as_slice)
    }
}

/// Reflection metadata mapping one Metal resource slot to its GLSL declaration and binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceBinding {
    pub name: String,
    pub kind: ResourceKind,
    pub metal_index: u32,
    pub gl_binding: u32,
    pub byte_size: Option<u32>,
    /// For a texture: the sampler it is looked at with.
    pub sampler: SamplerChoice,
    /// For a texture: whether the shader compares depths instead of reading them.
    pub compares: bool,
}

/// A texture, sampler or buffer that a shader takes out of an argument buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldResource {
    /// The number the translated shader knows it by.
    pub metal_index: u32,
    /// The buffer that names it, which may itself be one of these, and where in it.
    pub buffer_index: u32,
    pub offset: u64,
    pub kind: HeldKind,
}

/// Reflection metadata for one vertex shader input attribute (`[[attribute(N)]]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VertexAttribute {
    pub name: String,
    pub location: u32,
    pub components: u8,
    pub is_integer: bool,
}

/// A single compiled Metal entry point translated to OpenGL ES 3.00 or 3.10 GLSL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedFunction {
    pub name: String,
    pub stage: ShaderStage,
    pub glsl_source: String,
    pub vertex_attributes: Vec<VertexAttribute>,
    pub bindings: Vec<ResourceBinding>,
    pub reflected_arguments: Vec<ReflectedArgument>,
    /// What it takes out of argument buffers, those needed for finding others first.
    pub held: Vec<HeldResource>,
    /// What each argument buffer holds, by the buffer's index.
    pub argument_layouts: Vec<(u32, ArgumentLayout)>,
    /// Indices of the memory a compute threadgroup shares, sized by the game when it runs.
    pub shared_buffers: Vec<u32>,
    pub outputs_depth: bool,
    /// Varyings that are not blended and can matter for it: those a vertex shader may give
    /// another value at each corner, or those a fragment shader takes from one corner.
    pub corner_varyings: Vec<String>,
    /// Constants the game may set; the text here was made with those it gave.
    pub constants: Vec<FunctionConstant>,
}

/// Collection of translated Metal shader functions from one `.metallib` or MSL source unit.
#[derive(Clone, Debug)]
pub struct ShaderLibrary {
    pub functions: Vec<TranslatedFunction>,
    /// Where the functions came from, kept to translate them again with other constants.
    origin: Option<Origin>,
    /// The source after preprocessing, for linking with other libraries; `None` for an archive.
    pub source: Option<Arc<str>>,
    /// The functions that function tables can hold, by name.
    pub visible: Vec<String>,
}

/// What a library was made of.
#[derive(Clone, Debug)]
enum Origin {
    Archive(Arc<[u8]>),
    Source(Arc<[msl_lexer::Token]>),
}

impl ShaderLibrary {
    /// One function translated with the constants the game gives; `None` when there is no such one.
    pub fn specialized(&self, name: &str, constants: &ConstantValues) -> Option<Result<TranslatedFunction, String>> {
        let function = self.functions.iter().find(|function| function.name == name)?;
        let origin = self.origin.as_ref().filter(|_| !function.constants.is_empty());
        Some(match origin {
            None => Ok(function.clone()),
            Some(Origin::Archive(bytes)) => metallib::parse_metallib(bytes).and_then(|archive| {
                let entry = archive.functions.iter().find(|entry| entry.name == name);
                translate_entry(entry.ok_or("the function is gone")?, constants)
            }),
            Some(Origin::Source(tokens)) => msl_parser::parse_program(tokens, constants).and_then(|program| {
                let results = msl_to_glsl::translate_program(&program)?;
                let entry = results.into_iter().find(|(entry, _)| *entry == name);
                entry.ok_or("the function is gone")?.1
            }),
        })
    }
}

/// Parses an Apple `.metallib` binary (`MTLB` magic) and translates its AIR bitcode functions.
///
/// A function that uses something the translator lacks is logged and left out; the call fails
/// only when none translate.
pub fn compile_metallib(bytes: &[u8]) -> Result<ShaderLibrary, String> {
    let archive = metallib::parse_metallib(bytes)?;
    let results = archive
        .functions
        .iter()
        .map(|entry| (entry.name.as_str(), translate_entry(entry, &ConstantValues::default())));
    let mut library = collect_library(results)?;
    if library.functions.iter().any(|function| !function.constants.is_empty()) {
        library.origin = Some(Origin::Archive(bytes.into()));
    }
    Ok(library)
}

/// Lists all function names stored inside a `.metallib` archive.
pub(crate) fn list_metallib_names(bytes: &[u8]) -> Result<Vec<String>, String> {
    let archive = metallib::parse_metallib(bytes)?;
    Ok(archive.functions.into_iter().map(|entry| entry.name).collect())
}

/// Decodes one named function's LLVM/AIR module from a `.metallib` archive.
pub(crate) fn decode_metallib_entry(bytes: &[u8], name: &str) -> Result<AirModule, String> {
    let archive = metallib::parse_metallib(bytes)?;
    let entry = archive
        .functions
        .iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| format!("metallib has no function named {name}"))?;
    metallib::unwrap_bitcode(entry.bitcode).and_then(bitcode::decode_bitcode)
}

fn translate_entry(
    entry: &metallib::MetallibFunction<'_>,
    constants: &ConstantValues,
) -> Result<TranslatedFunction, String> {
    let module = metallib::unwrap_bitcode(entry.bitcode).and_then(bitcode::decode_bitcode)?;
    air_to_glsl::translate_air_entry(&module, &entry.name, entry.stage, constants)
}

/// The types Metal itself declares for draws and dispatches whose sizes lie in a buffer (on one line, so the
/// numbers of the game's lines stay).
const INDIRECT_ARGUMENTS: &str = "struct MTLDispatchThreadgroupsIndirectArguments { uint threadgroupsPerGrid[3]; }; \
    struct MTLStageInRegionIndirectArguments { uint stageInOrigin[3]; uint stageInSize[3]; }; \
    struct MTLDrawPrimitivesIndirectArguments { \
    uint vertexCount; uint instanceCount; uint vertexStart; uint baseInstance; }; \
    struct MTLDrawIndexedPrimitivesIndirectArguments { \
    uint indexCount; uint instanceCount; uint indexStart; int baseVertex; uint baseInstance; }; \
    struct MTLDrawPatchIndirectArguments { \
    uint patchCount; uint instanceCount; uint patchStart; uint baseInstance; }; ";

/// Parses Metal Shading Language (MSL) source code and translates all entry points.
pub fn compile_msl(source: &str, defines: &[(String, String)]) -> Result<ShaderLibrary, String> {
    let result = translate_msl(source, defines);
    if let Err(reason) = &result {
        keep_failed(source, reason);
    }
    result
}

/// Keeps a source that didn't translate in the folder that `IOS_FAILED_SHADERS` names, for finding faults.
fn keep_failed(source: &str, reason: &str) {
    let Ok(folder) = std::env::var("IOS_FAILED_SHADERS") else {
        return;
    };
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    let path = Path::new(&folder).join(format!("{:016x}.metal", hasher.finish()));
    if let Err(error) = std::fs::write(&path, format!("// {reason}\n{source}")) {
        crate::log!("Metal: {} not written: {error}", path.display());
    }
}

fn translate_msl(source: &str, defines: &[(String, String)]) -> Result<ShaderLibrary, String> {
    let mut preprocessed = msl_preprocess::preprocess_msl(source, defines)?;
    if preprocessed.contains("IndirectArguments") {
        preprocessed.insert_str(0, INDIRECT_ARGUMENTS);
    }
    let tokens = msl_lexer::tokenize(&preprocessed)?;
    let program = msl_parser::parse_program(&tokens, &ConstantValues::default())?;
    let results = msl_to_glsl::translate_program(&program)?;
    let first_failure = results
        .iter()
        .find_map(|(name, result)| Some((name, result.as_ref().err()?)));
    if let Some((name, reason)) = first_failure {
        keep_failed(source, &format!("{name}: {reason}"));
    }
    let mut library = collect_library(results.into_iter())?;
    library.visible = program.visible.clone();
    library.source = Some(preprocessed.into());
    if !program.constants.is_empty() {
        library.origin = Some(Origin::Source(tokens.into()));
    }
    Ok(library)
}

/// Keeps the functions that translated and reports the rest.
fn collect_library<'a>(
    results: impl Iterator<Item = (&'a str, Result<TranslatedFunction, String>)>,
) -> Result<ShaderLibrary, String> {
    let mut functions = Vec::new();
    let mut first_failure = None;
    for (name, result) in results {
        match result {
            Ok(function) => functions.push(function),
            Err(reason) => {
                crate::log!("Metal shader {name}: not translated: {reason}");
                first_failure.get_or_insert_with(|| format!("Metal shader {name}: {reason}"));
            }
        }
    }
    match first_failure {
        Some(reason) if functions.is_empty() => Err(reason),
        _ => Ok(ShaderLibrary {
            functions,
            origin: None,
            source: None,
            visible: Vec::new(),
        }),
    }
}
