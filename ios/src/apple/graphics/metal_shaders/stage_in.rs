//! A kernel's stage input: the layout a pipeline gives it, and translating a kernel with it.
//!
//! Used by `mod` when a function is made and by the drawing sides when a compute pipeline is made.
//! Uses `stage_in_fetch`, which puts plain buffer reads in the kernel in place of its arguments.
//!
//! Main parts, in order: the layout, what a translated kernel tells of it, the translations of
//! compiled and written kernels, then SPIR-V.

use std::sync::Arc;

use super::msl_types::{MslAttribute, MslFunction, MslProgram};
use super::spirv::SpirvShader;
use super::{
    air_to_glsl, msl_parser, msl_to_air, msl_to_glsl, spirv, stage_in_fetch, stage_in_values, AirModule,
    ConstantValues, Origin, ShaderLibrary, ShaderStage, TranslatedFunction,
};

/// Metal's numbers for how a stage input picks its place in a buffer.
///
/// The step rate divides the thread's coordinate for every one but this.
pub const STEP_CONSTANT: u32 = 0;
/// One place for each row of the grid. Any number not named here is one place for each column:
/// `threadPositionInGridX` (5), and the 1 that a layout nothing has set says.
pub const STEP_Y: u32 = 6;
/// One for each column, looked up in the index buffer first.
pub const STEP_X_INDEXED: u32 = 7;
pub const STEP_Y_INDEXED: u32 = 8;

/// What the names of the arguments added for the stage input start with.
pub(super) const ADDED_NAME: &str = "metal_stage_in";

/// One attribute of a stage input, its format already taken apart as a vertex's is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StageAttribute {
    /// The number after `attribute` in the shader.
    pub location: u32,
    pub components: u32,
    /// The GL type of one component, or of the whole packed word.
    pub element: u32,
    pub normalized: bool,
    /// Blue and red change places.
    pub blue_first: bool,
    pub offset: u32,
    pub buffer: u32,
}

/// How one buffer of a stage input is stepped through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StageBuffer {
    pub buffer: u32,
    pub stride: u32,
    pub step_function: u32,
    pub step_rate: u32,
}

/// `MTLStageInputOutputDescriptor`, as far as a pipeline is made with it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct StageInLayout {
    pub attributes: Vec<StageAttribute>,
    pub buffers: Vec<StageBuffer>,
    /// Bytes of one index in the index buffer.
    pub index_bytes: u32,
    pub index_buffer: u32,
}

impl StageInLayout {
    /// What the layout says of the shader's attribute `location`.
    pub fn attribute(&self, location: u32) -> Option<(&StageAttribute, &StageBuffer)> {
        let attribute = self
            .attributes
            .iter()
            .find(|attribute| attribute.location == location)?;
        let buffer = self.buffers.iter().find(|buffer| buffer.buffer == attribute.buffer)?;
        Some((attribute, buffer))
    }

    /// How many elements have the attribute's bytes whole within `remaining` bytes of its buffer.
    pub fn readable(&self, location: u32, remaining: u64) -> u32 {
        let Some((attribute, buffer)) = self.attribute(location) else {
            return 0;
        };
        let span = attribute.span();
        match remaining.checked_sub(span) {
            None => 0,
            Some(_) if buffer.stride == 0 => u32::MAX,
            Some(beyond) => u32::try_from(beyond / u64::from(buffer.stride) + 1).unwrap_or(u32::MAX),
        }
    }
}

impl StageBuffer {
    /// Whether the step looks the element up in the index buffer.
    pub fn indexed(&self) -> bool {
        matches!(self.step_function, STEP_X_INDEXED | STEP_Y_INDEXED)
    }
}

impl StageAttribute {
    /// The bytes from an element's start to the attribute's end.
    pub(super) fn span(&self) -> u64 {
        let (size, packed) = stage_in_values::component_bytes(self.element);
        let count = if packed { 1 } else { self.components };
        u64::from(self.offset) + u64::from(size) * u64::from(count)
    }
}

/// What a kernel with a stage input or a stage-in region was translated with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageInUse {
    pub layout: Option<Arc<StageInLayout>>,
    /// The buffer slot that takes the region's six words, if the kernel reads them.
    pub region_slot: Option<u32>,
    /// The buffer slot that takes how far each buffer may be read: one word for each of
    /// `attributes`, as `StageInLayout::readable` counts, then the number of whole indices.
    pub limits_slot: Option<u32>,
    /// The attributes the kernel reads, lowest first. With any, a pipeline of it needs a layout.
    pub attributes: Vec<u32>,
}

/// Translates an AIR entry for OpenGL ES, its stage input read from buffers where it has one.
pub(super) fn translate_air(
    module: &AirModule,
    name: &str,
    stage: ShaderStage,
    constants: &ConstantValues,
    layout: Option<&Arc<StageInLayout>>,
) -> Result<TranslatedFunction, String> {
    let rewritten = match stage {
        ShaderStage::Compute => stage_in_fetch::rewrite(module, name, layout.map(|layout| &**layout))?,
        _ => None,
    };
    let Some(rewritten) = rewritten else {
        return air_to_glsl::translate_air_entry(module, name, stage, constants);
    };
    let mut translated = air_to_glsl::translate_air_entry(&rewritten.module, name, stage, constants)?;
    translated
        .reflected_arguments
        .retain(|argument| !argument.name.starts_with(ADDED_NAME));
    translated.stage_in = Some(rewritten.in_use(layout));
    Ok(translated)
}

/// Whether a written kernel takes a stage input or asks for the stage-in region.
fn takes_stage_input(function: &MslFunction) -> bool {
    function.stage == Some(ShaderStage::Compute)
        && function.parameters.iter().any(|parameter| {
            parameter.attributes.iter().any(|attribute| {
                matches!(
                    attribute,
                    MslAttribute::StageIn | MslAttribute::GridOrigin | MslAttribute::GridSize
                )
            })
        })
}

/// Translates one entry of a written library for OpenGL ES.
pub(super) fn translate_written(
    program: &MslProgram,
    name: &str,
    constants: &ConstantValues,
    layout: Option<&Arc<StageInLayout>>,
) -> Result<TranslatedFunction, String> {
    let plain = || {
        let results = msl_to_glsl::translate_program(program)?;
        let entry = results.into_iter().find(|(entry, _)| *entry == name);
        entry.ok_or("the function is gone")?.1
    };
    let function = program.functions.iter().find(|function| function.name == name);
    let Some(function) = function.filter(|function| takes_stage_input(function)) else {
        return plain();
    };
    // The reads are put into AIR, so this kernel goes the way of a compiled one.
    let lowered = msl_to_air::lower(program, name)
        .and_then(|module| translate_air(&module, name, ShaderStage::Compute, constants, layout));
    match lowered {
        Ok(translated) => Ok(translated),
        // With no attributes the region is where the grid starts, which needs no rewrite.
        Err(reason) if !has_attributes(function) => plain().or(Err(reason)),
        Err(reason) => Err(reason),
    }
}

fn has_attributes(function: &MslFunction) -> bool {
    let mut parameters = function.parameters.iter();
    parameters.any(|parameter| parameter.attributes.contains(&MslAttribute::StageIn))
}

/// Replaces what `msl_to_glsl` made of the kernels that take a stage input.
pub(super) fn retranslate_written<'a>(
    program: &'a MslProgram,
    constants: &ConstantValues,
    results: &mut [(&'a str, Result<TranslatedFunction, String>)],
) {
    for function in program.functions.iter().filter(|function| takes_stage_input(function)) {
        for (name, result) in results.iter_mut() {
            if *name == function.name {
                *result = translate_written(program, name, constants, None);
            }
        }
    }
}

impl ShaderLibrary {
    /// A kernel made with a pipeline's stage-input layout.
    ///
    /// `known` is the function as it was made. Where OpenGL ES cannot run it and SPIR-V is a second
    /// way, its text is kept and only the layout is noted.
    pub fn with_stage_input(
        &self,
        known: &TranslatedFunction,
        constants: &ConstantValues,
        layout: &Arc<StageInLayout>,
    ) -> Result<TranslatedFunction, String> {
        let name = known.name.as_str();
        let made = match self.origin.as_ref() {
            Some(Origin::Archive(bytes)) => super::decode_metallib_entry(bytes, name)
                .and_then(|module| translate_air(&module, name, ShaderStage::Compute, constants, Some(layout))),
            Some(Origin::Source(tokens)) => msl_parser::parse_program(tokens, constants)
                .and_then(|program| translate_written(&program, name, constants, Some(layout))),
            None => Err("the library no longer has the function".to_string()),
        };
        match made {
            Err(_) if spirv::keeps_shaders_without_glsl() => Ok(TranslatedFunction {
                stage_in: Some(StageInUse {
                    layout: Some(Arc::clone(layout)),
                    region_slot: None,
                    limits_slot: None,
                    attributes: known
                        .stage_in
                        .as_ref()
                        .map(|used| used.attributes.clone())
                        .unwrap_or_default(),
                }),
                ..known.clone()
            }),
            made => made,
        }
    }
}

/// Makes SPIR-V of a module with the kernel's stage input read from buffers, and notes what the
/// drawing side has to give it.
pub(super) fn into_spirv(
    module: AirModule,
    name: &str,
    layout: Option<&Arc<StageInLayout>>,
    make: impl FnOnce(&AirModule) -> Result<SpirvShader, String>,
) -> Result<SpirvShader, String> {
    let Some(rewritten) = stage_in_fetch::rewrite(&module, name, layout.map(|layout| &**layout))? else {
        return make(&module);
    };
    let mut shader = make(&rewritten.module)?;
    shader
        .reflected_arguments
        .retain(|argument| !argument.name.starts_with(ADDED_NAME));
    shader.stage_in = Some(rewritten.in_use(layout));
    Ok(shader)
}
