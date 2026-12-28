//! The second way out for compiled Metal shaders: SPIR-V for Vulkan, straight from AIR bitcode.
//!
//! Used by the Vulkan chip side through `ShaderLibrary::spirv`. Uses the folder's bitcode reader
//! and reflection. What the two sides agreed on (where buffers, textures and the root table lie)
//! is in `root_table` and in the types here. `METAL_KEEP_SPIRV=folder` writes every module made
//! there as `NAME.spv`.
//!
//! Main parts, in order: `SpirvShader`, `SpirvOptions`, `SpirvNeeds`, the cache, then
//! `ShaderLibrary::spirv` and the keeping of modules.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::argument_layouts::ArgumentLayout;
use super::bitcode_model::AirModule;
use super::reflection::ReflectedArgument;
use super::stage_in::{self, StageInLayout, StageInUse};
use super::{
    bitcode, metallib, msl_lexer, msl_parser, msl_to_air, ConstantEntry, ConstantValues, Origin, ResourceBinding,
    ShaderLibrary, ShaderStage, VertexAttribute,
};

mod arguments;
mod atomics;
mod calls;
mod constants;
mod control_emit;
mod control_tree;
mod convert;
mod described_buffers;
mod entry;
mod entry_metadata;
mod function_tables;
mod imageblocks;
mod instructions;
mod integers;
mod interpolation;
mod math;
mod matrices;
mod memory;
mod memory_words;
mod mesh;
mod module_builder;
mod moved_sampling;
mod opcodes;
mod operators;
mod pointers;
mod rays;
pub mod root_table;
mod sampling;
mod stage_inputs;
mod stage_outputs;
mod subgroups;
mod tessellation;
mod texture_access;
mod textures;
mod translator;
mod types;
mod without_glsl;

/// The most functions one shader may lead to by naming their addresses.
const MOST_REFERRED: usize = 1024;

use translator::Kind;
pub use without_glsl::keep_shaders_without_glsl;
pub(super) use without_glsl::keeps_shaders_without_glsl;

/// One compiled SPIR-V module, whose entry point is `main`, and what the chip side must know.
#[derive(Clone, Debug)]
pub struct SpirvShader {
    pub words: Vec<u32>,
    pub stage: ShaderStage,
    /// Samplers written in the shader, in the order of the root table's `fixed_samplers`.
    pub fixed_samplers: Vec<u64>,
    /// Values between vertex and fragment shader, linked by name.
    pub varyings: Vec<SpirvVarying>,
    pub attributes: Vec<VertexAttribute>,
    /// Colour places read through input attachments, or tile images, one bit each.
    pub reads_colors: u32,
    pub writes_buffers: bool,
    pub writes_images: bool,
    /// Optional Vulkan features the module uses.
    pub needs: SpirvNeeds,
    pub bindings: Vec<ResourceBinding>,
    pub reflected_arguments: Vec<ReflectedArgument>,
    /// What each argument buffer holds, by the buffer's index.
    pub argument_layouts: Vec<(u32, ArgumentLayout)>,
    /// Threadgroup memory the game sizes: constant `3 + index` is its length in words.
    pub shared_buffers: Vec<u32>,
    pub outputs_depth: bool,
    /// For a `[[patch]]`, object or mesh shader: its own settings.
    pub geometry: Option<SpirvGeometry>,
    /// What a kernel that takes a stage input needs bound.
    pub stage_in: Option<StageInUse>,
}

/// The settings of the shader kinds `ShaderStage` has no name for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpirvGeometry {
    /// Tessellation control and evaluation, both `main`, of patches of `control_points`.
    Patch {
        quads: bool,
        control_points: u32,
    },
    /// A task shader.
    Object,
    Mesh,
}

/// How a value between stages is typed there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VaryingNumeric {
    Float,
    Signed,
    Unsigned,
}

/// One value between vertex and fragment shader.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SpirvVarying {
    pub name: String,
    pub location: u32,
    pub components: u8,
    pub numeric: VaryingNumeric,
    pub flat: bool,
}

/// A function a function table may hold, taken from whichever library has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LinkedFunction {
    pub name: String,
    /// What `ShaderLibrary::function_bitcode` gave for it.
    pub bitcode: Arc<[u8]>,
}

/// What the chip can do and what the rest of the pipeline asks of a module.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SpirvOptions {
    pub float16: bool,
    /// `shaderResourceMinLod`. Without it a lookup's least level is worked out in the shader.
    pub min_lod: bool,
    pub int8: bool,
    pub int16: bool,
    pub storage8: bool,
    pub storage16: bool,
    /// `VK_EXT_shader_demote_to_helper_invocation`.
    pub demote: bool,
    /// `shaderOutputLayer` and `shaderOutputViewportIndex`.
    pub layer_output: bool,
    /// `shaderBufferFloat32AtomicAdd`.
    pub atomic_float: bool,
    pub barycentric: bool,
    pub stencil_export: bool,
    pub multiview: bool,
    /// Fragment shader pixel interlock.
    pub interlock: bool,
    /// The pipeline draws points, so the vertex shader writes their size.
    pub points: bool,
    /// Samples per pixel of the pass a fragment shader draws in.
    pub samples: u32,
    /// The locations the vertex side gave its values, by name.
    pub varyings: Vec<(String, u32)>,
    /// A patch pipeline's partition: 0 whole numbers, 1 fractional odd, 2 fractional even.
    pub tessellation_spacing: u8,
    /// Whether a patch pipeline's triangles wind clockwise.
    pub tessellation_clockwise: bool,
    /// The mesh side's per-primitive values, which a fragment shader must mark the same way.
    pub per_primitive: Vec<String>,
    /// The functions its function tables can hold.
    pub linked: Vec<LinkedFunction>,
    /// The stage-input layout of a kernel's pipeline.
    pub stage_in: Option<Arc<StageInLayout>>,
}

/// Optional Vulkan features, one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SpirvNeeds(pub u64);

impl SpirvNeeds {
    pub const FLOAT16: Self = Self(1 << 0);
    pub const INT8: Self = Self(1 << 1);
    pub const INT16: Self = Self(1 << 2);
    pub const STORAGE_8: Self = Self(1 << 3);
    pub const STORAGE_16: Self = Self(1 << 4);
    pub const CUBE_ARRAY: Self = Self(1 << 5);
    pub const INT64_IMAGES: Self = Self(1 << 6);
    pub const INT64_ATOMICS: Self = Self(1 << 7);
    pub const NON_UNIFORM_STORAGE: Self = Self(1 << 8);
    pub const MIN_LOD: Self = Self(1 << 9);
    pub const READ_WITHOUT_FORMAT: Self = Self(1 << 10);
    pub const WRITE_WITHOUT_FORMAT: Self = Self(1 << 11);
    pub const SUBGROUP_BASIC: Self = Self(1 << 12);
    pub const SUBGROUP_VOTE: Self = Self(1 << 13);
    pub const SUBGROUP_BALLOT: Self = Self(1 << 14);
    pub const SUBGROUP_SHUFFLE: Self = Self(1 << 15);
    pub const SUBGROUP_ARITHMETIC: Self = Self(1 << 16);
    pub const SUBGROUP_QUAD: Self = Self(1 << 17);
    pub const DEMOTE: Self = Self(1 << 18);
    pub const ATOMIC_FLOAT: Self = Self(1 << 19);
    pub const MULTIVIEW: Self = Self(1 << 20);
    pub const SAMPLE_SHADING: Self = Self(1 << 21);
    /// The `geometryShader` feature, which reading a primitive's number asks for.
    pub const PRIMITIVE_ID: Self = Self(1 << 22);
    pub const LAYER_OUTPUT: Self = Self(1 << 23);
    pub const BARYCENTRIC: Self = Self(1 << 24);
    pub const DUAL_SOURCE: Self = Self(1 << 25);
    pub const CLIP_DISTANCE: Self = Self(1 << 26);
    pub const STENCIL_EXPORT: Self = Self(1 << 27);
    pub const INTERLOCK: Self = Self(1 << 28);
    pub const TESSELLATION: Self = Self(1 << 29);
    pub const MESH: Self = Self(1 << 30);
    pub const RAY_QUERY: Self = Self(1 << 31);
    /// `rayTraversalPrimitiveCulling`.
    pub const RAY_CULLING: Self = Self(1 << 32);
    /// `shaderStorageImageMultisample`, for a tile function in a multisampled pass.
    pub const STORAGE_MULTISAMPLE: Self = Self(1 << 33);

    pub fn insert(&mut self, more: Self) {
        self.0 |= more.0;
    }

    pub fn contains(self, wanted: Self) -> bool {
        self.0 & wanted.0 == wanted.0
    }
}

type Key = (String, Vec<(String, ConstantEntry)>, SpirvOptions);
type Cell = Arc<OnceLock<Result<Arc<SpirvShader>, String>>>;

/// The modules a library has made, each kept after the first time.
#[derive(Clone, Debug, Default)]
pub(super) struct Cache(Arc<Mutex<HashMap<Key, Cell>>>);

/// The constants in an order that does not depend on how they were collected.
fn constants_key(constants: &ConstantValues) -> Vec<(String, ConstantEntry)> {
    let mut key: Vec<(String, ConstantEntry)> = constants
        .by_index
        .iter()
        .map(|(index, entry)| (index.to_string(), entry.clone()))
        .chain(
            constants
                .by_name
                .iter()
                .map(|(name, entry)| (name.clone(), entry.clone())),
        )
        .collect();
    key.sort_by(|left, right| left.0.cmp(&right.0));
    key
}

impl ShaderLibrary {
    /// One function as SPIR-V, made with the game's constants and the chip's features.
    pub fn spirv(
        &self,
        name: &str,
        constants: &ConstantValues,
        options: &SpirvOptions,
    ) -> Result<Arc<SpirvShader>, String> {
        let Some(origin) = &self.origin else {
            return Err("the library keeps nothing to make SPIR-V from".to_string());
        };
        let key = (name.to_string(), constants_key(constants), options.clone());
        // The lock is not held while the module is made.
        let cell = {
            let mut known = self.spirv_cache.0.lock().unwrap_or_else(PoisonError::into_inner);
            known.entry(key).or_default().clone()
        };
        cell.get_or_init(|| {
            let made = match origin {
                Origin::Archive(bytes) => translate(bytes, name, constants, options),
                Origin::Source(tokens) => translate_text(tokens, name, constants, options),
            };
            match &made {
                Ok(shader) => keep(name, &shader.words),
                Err(reason) => crate::log!("Metal shader {name}: no SPIR-V: {reason}"),
            }
            made.map(Arc::new)
        })
        .clone()
    }

    /// What another pipeline links into its function tables: a function's bitcode, or for a library
    /// made from text, the text and the function's name.
    pub fn function_bitcode(&self, name: &str) -> Option<Arc<[u8]>> {
        match &self.origin {
            Some(Origin::Archive(bytes)) => {
                let archive = metallib::parse_metallib(bytes).ok()?;
                let found = find_bitcode(&archive, name)?;
                Some(found.into())
            }
            Some(Origin::Source(_)) => {
                let source = self
                    .source
                    .as_ref()
                    .filter(|_| self.visible.iter().any(|known| known == name))?;
                Some(
                    [TEXT_FUNCTION, name.as_bytes(), &[0], source.as_bytes()]
                        .concat()
                        .into(),
                )
            }
            None => None,
        }
    }
}

/// What a linked function taken from text begins with, where bitcode has its own magic number.
const TEXT_FUNCTION: &[u8] = b"MSL\0";

/// The module of a function a function table may hold.
fn linked_module(bytes: &[u8]) -> Result<AirModule, String> {
    let Some(text) = bytes.strip_prefix(TEXT_FUNCTION) else {
        return metallib::unwrap_bitcode(bytes).and_then(bitcode::decode_bitcode);
    };
    let split = text
        .iter()
        .position(|&byte| byte == 0)
        .ok_or("a linked function has no name")?;
    let (name, source) = (&text[..split], &text[split + 1..]);
    let name = std::str::from_utf8(name).map_err(|_| "a linked function's name is not text")?;
    let source = std::str::from_utf8(source).map_err(|_| "a linked function's text is damaged")?;
    let tokens = msl_lexer::tokenize(source)?;
    let program = msl_parser::parse_program(&tokens, &ConstantValues::default())?;
    msl_to_air::lower_visible(&program, name)
}

/// As `translate`, for a library made from text.
fn translate_text(
    tokens: &[msl_lexer::Token],
    name: &str,
    constants: &ConstantValues,
    options: &SpirvOptions,
) -> Result<SpirvShader, String> {
    let program = msl_parser::parse_program(tokens, constants)?;
    let module = msl_to_air::lower(&program, name)?;
    let mut linked = Vec::new();
    for function in &options.linked {
        linked.push((function.name.clone(), linked_module(&function.bitcode)?));
    }
    stage_in::into_spirv(module, name, options.stage_in.as_ref(), |module| {
        entry::translate(module, &linked, name, options, constants)
    })
}

fn find_bitcode<'a>(archive: &metallib::MetallibArchive<'a>, name: &str) -> Option<&'a [u8]> {
    archive
        .functions
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| entry.bitcode)
        .or_else(|| {
            let other = archive.others.iter().find(|(known, _)| known == name);
            other.map(|&(_, bitcode)| bitcode)
        })
}

fn translate(
    bytes: &[u8],
    name: &str,
    constants: &ConstantValues,
    options: &SpirvOptions,
) -> Result<SpirvShader, String> {
    let archive = metallib::parse_metallib(bytes)?;
    let code = find_bitcode(&archive, name).ok_or_else(|| format!("no function named {name}"))?;
    let decode = |code: &[u8]| metallib::unwrap_bitcode(code).and_then(bitcode::decode_bitcode);
    let module = decode(code)?;
    let mut linked = Vec::new();
    let mut seen = Vec::new();
    for function in &options.linked {
        let found = linked_module(&function.bitcode)?;
        add_referred(&archive, &found, &mut linked, &mut seen)?;
        linked.push((function.name.clone(), found));
    }
    add_referred(&archive, &module, &mut linked, &mut seen)?;
    stage_in::into_spirv(module, name, options.stage_in.as_ref(), |module| {
        entry::translate(module, &linked, name, options, constants)
    })
}

/// Adds the library's functions that `module` names by address, each after those it names itself.
fn add_referred(
    archive: &metallib::MetallibArchive,
    module: &AirModule,
    linked: &mut Vec<(String, AirModule)>,
    seen: &mut Vec<String>,
) -> Result<(), String> {
    for name in function_tables::referred_functions(module) {
        if seen.iter().any(|known| known == name) {
            continue;
        }
        if seen.len() >= MOST_REFERRED {
            return Err("the shader names too many functions".to_string());
        }
        seen.push(name.to_string());
        let Some(code) = find_bitcode(archive, name) else {
            continue;
        };
        let found = metallib::unwrap_bitcode(code).and_then(bitcode::decode_bitcode)?;
        add_referred(archive, &found, linked, seen)?;
        linked.push((name.to_string(), found));
    }
    Ok(())
}

/// Writes the module into the folder that `METAL_KEEP_SPIRV` names, for checking.
fn keep(name: &str, words: &[u32]) {
    let Some(folder) = std::env::var_os("METAL_KEEP_SPIRV") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    let safe: String = name
        .chars()
        .map(|letter| match letter.is_ascii_alphanumeric() || letter == '_' {
            true => letter,
            false => '-',
        })
        .take(120)
        .collect();
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    // Another module of the same name, made with other constants, gets a number of its own.
    let mut path = folder.join(format!("{safe}.spv"));
    for number in 2.. {
        match std::fs::read(&path) {
            Ok(kept) if kept != bytes => path = folder.join(format!("{safe}.{number}.spv")),
            _ => break,
        }
    }
    if let Err(error) = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, &bytes)) {
        crate::log!("METAL_KEEP_SPIRV: {name} was not written: {error}");
    }
}
