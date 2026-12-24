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
//! (`ShaderStage`, `ResourceKind`, `ResourceBinding`, `VertexAttribute`, `TranslatedFunction`,
//! `ShaderLibrary`), and the `compile_metallib` and `compile_msl` entry points.

mod air_instructions;
mod air_intrinsics;
mod air_memory;
mod air_metadata;
mod air_to_glsl;
mod air_values;
mod bitcode;
mod bitcode_functions;
mod bitcode_metadata;
mod bitcode_model;
mod bitcode_reader;
mod glsl_memory;
mod glsl_shapes;
mod metallib;
mod msl_attributes;
mod msl_builtins;
mod msl_condition;
mod msl_expressions;
mod msl_lexer;
mod msl_parser;
mod msl_preprocess;
mod msl_scope;
mod msl_statement_parser;
mod msl_statements;
mod msl_textures;
mod msl_to_glsl;
mod msl_types;

/// Execution stage of a translated Metal shader entry point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
}

/// Kind of shader resource bound to a Metal index slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Buffer,
    Texture2D,
    TextureCube,
    Texture3D,
    Texture2DArray,
    Sampler,
}

/// Reflection metadata mapping one Metal resource slot to its GLSL declaration and binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceBinding {
    pub name: String,
    pub kind: ResourceKind,
    pub metal_index: u32,
    pub gl_binding: u32,
    pub byte_size: Option<u32>,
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
    pub local_size: [u32; 3],
    pub outputs_depth: bool,
}

/// Collection of translated Metal shader functions from one `.metallib` or MSL source unit.
#[derive(Clone, Debug)]
pub struct ShaderLibrary {
    pub functions: Vec<TranslatedFunction>,
}

/// Parses an Apple `.metallib` binary (`MTLB` magic) and translates its AIR bitcode functions.
///
/// A function that uses something the translator lacks is logged and left out; the call fails
/// only when none translate.
pub fn compile_metallib(bytes: &[u8]) -> Result<ShaderLibrary, String> {
    let archive = metallib::parse_metallib(bytes)?;
    let results = archive.functions.iter().map(|entry| {
        let translated = metallib::unwrap_bitcode(entry.bitcode)
            .and_then(bitcode::decode_bitcode)
            .and_then(|module| air_to_glsl::translate_air_entry(&module, &entry.name, entry.stage));
        (entry.name.as_str(), translated)
    });
    collect_library(results)
}

/// Parses Metal Shading Language (MSL) source code and translates all entry points.
pub fn compile_msl(source: &str, defines: &[(String, String)]) -> Result<ShaderLibrary, String> {
    let preprocessed = msl_preprocess::preprocess_msl(source, defines)?;
    let tokens = msl_lexer::tokenize(&preprocessed)?;
    let program = msl_parser::parse_program(&tokens)?;
    collect_library(msl_to_glsl::translate_program(&program)?.into_iter())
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
        _ => Ok(ShaderLibrary { functions }),
    }
}
