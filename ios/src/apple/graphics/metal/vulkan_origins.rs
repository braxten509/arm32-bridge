//! Which library and constants each function came from, so that Vulkan can ask for its SPIR-V.
//!
//! Used by `super::libraries` and `super::newer::linking`, which note every function they make, and by
//! `super::vulkan_pipelines`, which asks. Uses `crate::apple::graphics::metal_shaders`.
//!
//! A function is found again by its name and translated text, which differ whenever its constants or
//! its source do. This is also the one place that fills the shader side's `SpirvOptions`, and the one
//! that refuses a module the chip cannot run.
//!
//! Main parts, in order: `remember`, `Asked` and `spirv`, `lacks`, then the functions only SPIR-V has.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::backend::vulkan;
use crate::apple::graphics::metal_shaders::{
    keep_shaders_without_glsl, ConstantValues, LinkedFunction, ShaderLibrary, SpirvNeeds, SpirvOptions, SpirvShader,
    StageInLayout, TranslatedFunction,
};
use crate::apple::graphics::vulkan::device::Features;

struct Origin {
    library: Arc<ShaderLibrary>,
    constants: ConstantValues,
}

fn origins() -> &'static Mutex<HashMap<(String, u64), Arc<Origin>>> {
    static ORIGINS: OnceLock<Mutex<HashMap<(String, u64), Arc<Origin>>>> = OnceLock::new();
    ORIGINS.get_or_init(Mutex::default)
}

fn key(translated: &TranslatedFunction) -> (String, u64) {
    let mut hasher = DefaultHasher::new();
    translated.glsl_source.hash(&mut hasher);
    (translated.name.clone(), hasher.finish())
}

/// Notes where a function came from. Nothing is kept while the game's Metal runs over OpenGL ES.
pub(super) fn remember(translated: &TranslatedFunction, library: &Arc<ShaderLibrary>, constants: &ConstantValues) {
    if vulkan().is_none() {
        return;
    }
    let origin = Arc::new(Origin {
        library: Arc::clone(library),
        constants: constants.clone(),
    });
    origins()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key(translated), origin);
}

/// What the pipeline a module goes into asks of it.
#[derive(Clone, Default)]
pub(super) struct Asked {
    /// The locations the vertex side gave its values, by name, for a fragment shader.
    pub(super) varyings: Vec<(String, u32)>,
    /// The pipeline draws points.
    pub(super) points: bool,
    /// Samples per pixel of the pass.
    pub(super) samples: u32,
    /// The pipeline draws into more than one layer at once.
    pub(super) multiview: bool,
    /// `SpirvOptions::tessellation_spacing` and `tessellation_clockwise`.
    pub(super) spacing: u8,
    pub(super) clockwise: bool,
    /// The functions the pipeline's function tables can hold.
    pub(super) linked: Vec<LinkedFunction>,
    /// The stage-input layout of a compute pipeline.
    pub(super) stage_in: Option<Arc<StageInLayout>>,
}

fn options(features: &Features, asked: &Asked) -> SpirvOptions {
    SpirvOptions {
        float16: features.float16,
        min_lod: features.min_lod,
        int8: features.int8,
        int16: features.int16,
        storage8: features.storage8,
        storage16: features.storage16,
        demote: features.demote,
        layer_output: features.output_layer && features.output_viewport,
        atomic_float: features.atomic_float,
        barycentric: features.barycentric,
        stencil_export: features.stencil_export,
        multiview: asked.multiview,
        interlock: features.interlock,
        points: asked.points,
        samples: asked.samples.max(1),
        varyings: asked.varyings.clone(),
        tessellation_spacing: asked.spacing,
        tessellation_clockwise: asked.clockwise,
        linked: asked.linked.clone(),
        stage_in: asked.stage_in.clone(),
        // `per_primitive` is a mesh pipeline's, which the chip side does not draw.
        ..SpirvOptions::default()
    }
}

/// The function as SPIR-V, for this chip and pipeline.
pub(super) fn spirv(
    translated: &TranslatedFunction,
    features: &Features,
    asked: &Asked,
) -> Result<Arc<SpirvShader>, String> {
    let found = origins()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key(translated))
        .cloned();
    let name = &translated.name;
    let origin = found.ok_or_else(|| format!("Vulkan: where {name} came from is not known (a linked function?)"))?;
    let shader = origin
        .library
        .spirv(name, &origin.constants, &options(features, asked))?;
    match lacks(shader.needs, features) {
        Some(what) => Err(format!("Vulkan: {name} needs {what}, which this chip does not have")),
        None => Ok(shader),
    }
}

/// The first thing a module uses that the chip does not have.
fn lacks(needs: SpirvNeeds, features: &Features) -> Option<&'static str> {
    let subgroup = |bit: u32| features.subgroup_operations & bit != 0;
    let offered = [
        (SpirvNeeds::FLOAT16, features.float16, "16-bit floats"),
        (SpirvNeeds::INT8, features.int8, "8-bit whole numbers"),
        (SpirvNeeds::INT16, features.int16, "16-bit whole numbers"),
        (SpirvNeeds::STORAGE_8, features.storage8, "8-bit buffer access"),
        (SpirvNeeds::STORAGE_16, features.storage16, "16-bit buffer access"),
        (SpirvNeeds::CUBE_ARRAY, features.cube_array, "cube arrays"),
        (SpirvNeeds::INT64_IMAGES, false, "64-bit images"),
        (SpirvNeeds::INT64_ATOMICS, features.int64_atomics, "64-bit atomics"),
        (
            SpirvNeeds::NON_UNIFORM_STORAGE,
            features.non_uniform_storage,
            "non-uniform storage image indexing",
        ),
        (SpirvNeeds::MIN_LOD, features.min_lod, "a least level of detail"),
        (
            SpirvNeeds::READ_WITHOUT_FORMAT,
            features.image_without_format,
            "image reads without a format",
        ),
        (
            SpirvNeeds::WRITE_WITHOUT_FORMAT,
            features.image_without_format,
            "image writes without a format",
        ),
        (SpirvNeeds::SUBGROUP_BASIC, subgroup(1), "subgroups"),
        (SpirvNeeds::SUBGROUP_VOTE, subgroup(2), "subgroup votes"),
        (SpirvNeeds::SUBGROUP_ARITHMETIC, subgroup(4), "subgroup sums"),
        (SpirvNeeds::SUBGROUP_BALLOT, subgroup(8), "subgroup ballots"),
        (SpirvNeeds::SUBGROUP_SHUFFLE, subgroup(0x10), "subgroup shuffles"),
        (SpirvNeeds::SUBGROUP_QUAD, subgroup(0x80), "quad operations"),
        (SpirvNeeds::DEMOTE, features.demote, "demoting to a helper"),
        (SpirvNeeds::ATOMIC_FLOAT, features.atomic_float, "float atomics"),
        (SpirvNeeds::MULTIVIEW, features.multiview, "multiview"),
        (SpirvNeeds::STORAGE_MULTISAMPLE, false, "multisampled storage images"),
        (
            SpirvNeeds::SAMPLE_SHADING,
            features.sample_shading,
            "shading each sample",
        ),
        (SpirvNeeds::PRIMITIVE_ID, features.primitive_id, "primitive numbers"),
        (
            SpirvNeeds::LAYER_OUTPUT,
            features.output_layer && features.output_viewport,
            "choosing the layer in the vertex shader",
        ),
        (SpirvNeeds::BARYCENTRIC, features.barycentric, "barycentric coordinates"),
        (
            SpirvNeeds::DUAL_SOURCE,
            features.dual_source_blend,
            "dual-source blending",
        ),
        (SpirvNeeds::CLIP_DISTANCE, features.clip_distance, "clip distances"),
        (SpirvNeeds::STENCIL_EXPORT, features.stencil_export, "writing stencil"),
        (SpirvNeeds::INTERLOCK, features.interlock, "raster order groups"),
        (SpirvNeeds::TESSELLATION, features.tessellation, "tessellation"),
        (SpirvNeeds::MESH, false, "mesh shaders"),
        (SpirvNeeds::RAY_QUERY, false, "ray queries"),
        (SpirvNeeds::RAY_CULLING, false, "ray culling"),
    ];
    offered
        .iter()
        .find(|(need, has, _)| needs.contains(*need) && !has)
        .map(|&(_, _, what)| what)
}

/// Has libraries whose functions only SPIR-V has load, before a game's library is read.
pub(super) fn before_loading() {
    if vulkan().is_some() {
        keep_shaders_without_glsl();
    }
}

/// The names of the functions of `library` that only the Vulkan way can run.
pub(super) fn also_named(library: &ShaderLibrary) -> &[String] {
    if vulkan().is_some() {
        &library.untranslated
    } else {
        &[]
    }
}

/// A function OpenGL ES has no text for, made from its SPIR-V's reflection; `None` when the library
/// has no such one or the game's Metal runs over OpenGL ES.
pub(super) fn only_spirv(
    library: &Arc<ShaderLibrary>,
    name: &str,
    constants: &ConstantValues,
) -> Option<Result<TranslatedFunction, String>> {
    let backend = vulkan()?;
    if !library.untranslated.iter().any(|untranslated| untranslated == name) {
        return None;
    }
    let wanted = options(&backend.device.features, &Asked::default());
    let made = library
        .spirv(name, constants, &wanted)
        .map(|shader| TranslatedFunction {
            name: name.to_string(),
            stage: shader.stage,
            glsl_source: marker(library, name, constants),
            vertex_attributes: shader.attributes.clone(),
            bindings: shader.bindings.clone(),
            reflected_arguments: shader.reflected_arguments.clone(),
            held: Vec::new(),
            argument_layouts: shader.argument_layouts.clone(),
            shared_buffers: shader.shared_buffers.clone(),
            outputs_depth: shader.outputs_depth,
            corner_varyings: Vec::new(),
            constants: library.listed_constants(name),
            stage_in: shader.stage_in.clone(),
        });
    Some(made)
}

/// Stands where the OpenGL ES text would, and differs whenever the function would.
fn marker(library: &Arc<ShaderLibrary>, name: &str, constants: &ConstantValues) -> String {
    let mut by_index: Vec<_> = constants.by_index.iter().collect();
    by_index.sort_by_key(|(index, _)| **index);
    let mut by_name: Vec<_> = constants.by_name.iter().collect();
    by_name.sort_by_key(|(name, _)| *name);
    let mut hasher = DefaultHasher::new();
    by_index.hash(&mut hasher);
    by_name.hash(&mut hasher);
    format!(
        "// Only SPIR-V: {name} of library {:p} with constants {:x}",
        Arc::as_ptr(library),
        hasher.finish()
    )
}
