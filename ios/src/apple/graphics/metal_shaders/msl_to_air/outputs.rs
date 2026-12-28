//! What a shader gives back: the members of its result and how Apple's compiler describes them.
//!
//! Used by `entry`. Uses `value`, `types` and `describe`. The result is kept in one variable while
//! the body runs and taken apart at the end.
//!
//! Main parts, in order: `outputs`, and the description of one result.

use super::super::msl_types::{MslAttribute, MslFunction};
use super::super::ShaderStage;
use super::describe::link_name;
use super::entry::detail;
use super::types::Type;
use super::value::{Lowerer, Place, Value};

impl Lowerer<'_> {
    /// Returns from the entry function; gives the result descriptions and the returned type.
    pub(super) fn outputs(
        &mut self,
        stage: ShaderStage,
        function: &MslFunction,
        place: Option<Place>,
    ) -> Result<(Vec<usize>, usize), String> {
        let Some(place) = place else {
            self.body
                .push(super::super::bitcode_model::AirInstruction::Return { value: None });
            return Ok((Vec::new(), self.builder.void_type()));
        };
        if stage == ShaderStage::Compute {
            return Err("a kernel that returns a value".to_string());
        }
        let Type::Struct(fields) = place.kind.clone() else {
            // A lone result is the position of a vertex, or the first colour of a fragment.
            let attribute = match stage {
                ShaderStage::Vertex => MslAttribute::Position,
                _ => MslAttribute::Color(0),
            };
            let described = self.output(stage, &function.name, &place.kind, &[attribute])?;
            let value = self.load_place(&place)?;
            self.body
                .push(super::super::bitcode_model::AirInstruction::Return { value: Some(value.id) });
            let returned = self.builder.value_type(&value.kind);
            return Ok((vec![described], returned));
        };
        let mut described = Vec::new();
        let mut parts: Vec<Value> = Vec::new();
        for (number, field) in fields.fields.iter().enumerate() {
            if !self.present(&field.attributes) {
                continue;
            }
            described.push(self.output(stage, &field.name, &field.value_type, &field.attributes)?);
            let member = self.member_place(&place, number)?;
            let value = match &field.value_type {
                Type::Array(..) => {
                    let type_index = self.builder.value_type(&field.value_type);
                    let id = self.body.load(type_index, member.address, 0);
                    Value::new(id, field.value_type.clone())
                }
                _ => self.load_place(&member)?,
            };
            parts.push(value);
        }
        let types: Vec<usize> = parts.iter().map(|part| self.builder.value_type(&part.kind)).collect();
        let returned = self.builder.struct_type(types);
        let mut whole = self.builder.zero(returned);
        for (at, part) in parts.iter().enumerate() {
            whole = self.body.insert_value(returned, whole, part.id, vec![at as u64]);
        }
        self.body
            .push(super::super::bitcode_model::AirInstruction::Return { value: Some(whole) });
        Ok((described, returned))
    }

    fn output(
        &mut self,
        stage: ShaderStage,
        name: &str,
        kind: &Type,
        attributes: &[MslAttribute],
    ) -> Result<usize, String> {
        use MslAttribute as A;
        let value_type = kind.loaded();
        let mut type_name = value_type.metal_name();
        let has = |wanted: &A| attributes.contains(wanted);
        let other = |word: &str| {
            attributes
                .iter()
                .any(|attribute| matches!(attribute, A::Other(known) if known == word))
        };
        let color = attributes.iter().find_map(|attribute| match attribute {
            A::Color(place) => Some(*place),
            _ => None,
        });
        let mut words = Vec::new();
        if let Some(place) = color {
            let source = attributes.iter().find_map(|attribute| match attribute {
                A::Index(source) => Some(*source),
                _ => None,
            });
            words.push(self.builder.text("air.render_target"));
            words.push(self.builder.said_int(u64::from(place)));
            words.push(self.builder.said_int(u64::from(source.unwrap_or(0))));
        } else if has(&A::Position) {
            words.push(self.builder.text("air.position"));
            if other("invariant") {
                words.push(self.builder.text("air.invariant"));
            }
        } else if has(&A::PointSize) {
            words.push(self.builder.text("air.point_size"));
        } else if has(&A::ClipDistance) {
            let length = match kind {
                Type::Array(element, length) => {
                    type_name = element.metal_name();
                    *length
                }
                _ => 1,
            };
            words.push(self.builder.text("air.clip_distance"));
            words.push(self.builder.text("air.clip_distance_array_size"));
            words.push(self.builder.said_int(length));
        } else if has(&A::RenderTargetArrayIndex) {
            words.push(self.builder.text("air.render_target_array_index"));
        } else if has(&A::ViewportArrayIndex) {
            words.push(self.builder.text("air.viewport_array_index"));
        } else if has(&A::Depth) {
            let which = match detail(attributes, "depth") {
                Some("greater") => "air.greater",
                Some("less") => "air.less",
                _ => "air.any",
            };
            for word in ["air.depth", "air.depth_qualifier", which] {
                words.push(self.builder.text(word));
            }
        } else if has(&A::SampleMask) {
            words.push(self.builder.text("air.sample_mask"));
        } else if other("stencil") {
            words.push(self.builder.text("air.stencil"));
        } else if stage == ShaderStage::Vertex {
            words.push(self.builder.text("air.vertex_output"));
            let key = link_name(name, &value_type, attributes);
            words.push(self.builder.text(&key));
        } else {
            return Err(format!("the result '{name}' has no meaning the translator knows"));
        }
        words.extend(self.name_words(&type_name, name));
        Ok(self.builder.tuple(&words))
    }
}
