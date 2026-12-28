//! `air.interpolate_*`: a fragment shader asking for a blended value at a place of its choice.
//!
//! Used by `calls`. Uses `stage_inputs`, which declared the input behind each `interpolant`.
//! Metal counts an offset from the pixel's upper left corner, SPIR-V from its middle.
//!
//! Main part: `interpolate`.

use super::opcodes::{capability, glsl};
use super::translator::Translator;
use super::SpirvNeeds;

/// Where the middle of a pixel lies from its corner.
const MIDDLE: f32 = 0.5;

impl Translator<'_> {
    /// `air.interpolate_<center|centroid|sample|offset>_<perspective|no_perspective>`.
    pub(super) fn interpolate(&mut self, result: Option<usize>, head: &str, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(token)) = (result, arguments.first()) else {
            return Ok(());
        };
        let &(variable, number, count) = self
            .inputs
            .interpolants
            .get(token)
            .ok_or("an interpolant that is not an argument of the shader")?;
        self.builder.capability(capability::INTERPOLATION_FUNCTION);
        self.needs.insert(SpirvNeeds::SAMPLE_SHADING);
        let float = self.builder.type_f32();
        let interface = match count {
            1 => float,
            _ => self.builder.type_vector(float, count),
        };
        let kind = head.strip_prefix("interpolate_").unwrap_or(head);
        let value = if kind.starts_with("centroid") {
            self.builder.glsl(glsl::INTERPOLATE_AT_CENTROID, interface, &[variable])
        } else if kind.starts_with("sample") {
            let &sample = arguments.get(1).ok_or("a sample number is missing")?;
            let sample = self.index_value(sample)?;
            self.builder
                .glsl(glsl::INTERPOLATE_AT_SAMPLE, interface, &[variable, sample])
        } else {
            let two = self.builder.type_vector(float, 2);
            let offset = if kind.starts_with("offset") {
                let &offset = arguments.get(1).ok_or("an offset is missing")?;
                let offset = self.value(offset)?;
                let offset = self.as_f32(offset);
                let middle = self.builder.constant_f32(MIDDLE);
                let middle = self.builder.constant_composite(two, &[middle, middle]);
                self.builder
                    .value(super::opcodes::op::FLOAT_SUB, two, &[offset, middle])
            } else {
                self.builder.constant_null(two)
            };
            self.builder
                .glsl(glsl::INTERPOLATE_AT_OFFSET, interface, &[variable, offset])
        };
        let type_index = self.air_type(result)?;
        let value = if number.is_float() {
            self.value_of_texel(value, type_index)?
        } else {
            value
        };
        self.define(result, value);
        Ok(())
    }
}
