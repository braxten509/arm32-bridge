//! What a shader returns: position and the other built-ins, values for the next stage, and colours.
//!
//! Used by `control_emit`, `entry`, `tessellation` and `mesh`. Uses `entry_metadata`,
//! `stage_inputs`, `arguments` and `translator`. Each member of the returned value goes to the
//! variable its description names.
//!
//! Main parts, in order: `Outputs`, `declare_outputs`, `emit_return`, the vertex built-ins and
//! `assign_locations`.

use super::arguments::RootField;
use super::entry_metadata::{argument_name, text_after};
use super::opcodes::{builtin, capability, decoration, mode, op, storage};
use super::stage_inputs::numeric_of;
use super::translator::{Kind, Translator};
use super::types::{lanes_of, Number};
use super::{SpirvNeeds, SpirvVarying, VaryingNumeric};
use crate::apple::graphics::metal_shaders::air_metadata::Description;
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;
use crate::apple::graphics::metal_shaders::glsl_shapes::identifier;

/// Where a position goes that nothing may be drawn from.
const OUTSIDE: f32 = 2.0;
const DECORATION_INDEX_SECOND: u32 = 1;

/// Where one member of the returned value goes.
#[derive(Clone, Copy)]
enum Target {
    /// A variable taking the value as 32-bit lanes of this kind.
    Variable(u32, VaryingNumeric, u32),
    ClipDistance(u32, u32),
    /// The first element of the sample mask array.
    SampleMask(u32),
    Layer,
    Viewport,
    Nothing,
}

/// A value for the next stage that still needs its location.
struct PendingOutput {
    name: String,
    variable: u32,
    components: u8,
    numeric: VaryingNumeric,
    flat: bool,
}

/// What has been declared of a shader's results.
#[derive(Default)]
pub(super) struct Outputs {
    targets: Vec<Target>,
    varyings: Vec<PendingOutput>,
    position: Option<u32>,
    point_size: Option<u32>,
    /// Values a layer or viewport was computed as, and the built-in variable when the chip has it.
    layer: Option<u32>,
    viewport: Option<u32>,
    /// Whether a `return` writes these outputs; false while other functions are written.
    pub open: bool,
    pub writes_depth: bool,
}

impl Translator<'_> {
    fn output_variable(&mut self, type_id: u32, built_in: Option<u32>) -> u32 {
        let variable = self.builder.global(storage::OUTPUT, type_id, None);
        if let Some(which) = built_in {
            self.builder.decorate(variable, decoration::BUILT_IN, &[which]);
        }
        variable
    }

    /// Declares a variable for every result the metadata lists.
    pub(super) fn declare_outputs(&mut self, entry: u32, outputs: &[&[Option<usize>]]) -> Result<(), String> {
        let module = self.module;
        for &items in outputs {
            let target = self.declare_output(entry, &Description { module, items })?;
            self.outputs.targets.push(target);
        }
        if matches!(self.kind, Kind::Vertex | Kind::PostTessellation) && self.options.points {
            let float = self.builder.type_f32();
            if self.outputs.point_size.is_none() {
                self.outputs.point_size = Some(self.output_variable(float, Some(builtin::POINT_SIZE)));
            }
        }
        self.outputs.open = true;
        Ok(())
    }

    fn declare_output(&mut self, entry: u32, description: &Description<'_>) -> Result<Target, String> {
        let type_name = text_after(description, "air.arg_type_name").unwrap_or_default();
        let numeric = numeric_of(type_name);
        let count = type_name.chars().last().and_then(|last| last.to_digit(10)).unwrap_or(1);
        let float = self.builder.type_f32();
        let word = self.builder.type_int(32, true);
        if description.has("air.position") {
            let four = self.builder.type_vector(float, 4);
            let variable = self.output_variable(four, Some(builtin::POSITION));
            if description.has("air.invariant") {
                self.builder.decorate(variable, decoration::INVARIANT, &[]);
            }
            self.outputs.position = Some(variable);
            return Ok(Target::Variable(variable, VaryingNumeric::Float, 4));
        }
        if description.has("air.point_size") {
            let variable = self.output_variable(float, Some(builtin::POINT_SIZE));
            self.outputs.point_size = Some(variable);
            return Ok(Target::Variable(variable, VaryingNumeric::Float, 1));
        }
        if description.has("air.clip_distance") {
            let length = description
                .integer_after("air.clip_distance_array_size")
                .unwrap_or(1)
                .max(1);
            self.builder.capability(capability::CLIP_DISTANCE);
            self.needs.insert(SpirvNeeds::CLIP_DISTANCE);
            let array = self.builder.type_array(float, length);
            let variable = self.output_variable(array, Some(builtin::CLIP_DISTANCE));
            return Ok(Target::ClipDistance(variable, length));
        }
        if description.has("air.render_target_array_index") {
            self.outputs.layer = self.layer_variable(capability::SHADER_LAYER, builtin::LAYER);
            return Ok(Target::Layer);
        }
        if description.has("air.viewport_array_index") {
            self.outputs.viewport = self.layer_variable(capability::SHADER_VIEWPORT_INDEX, builtin::VIEWPORT_INDEX);
            return Ok(Target::Viewport);
        }
        if description.has("air.depth") {
            let variable = self.output_variable(float, Some(builtin::FRAG_DEPTH));
            self.builder.execution_mode(entry, mode::DEPTH_REPLACING, &[]);
            match text_after(description, "air.depth_qualifier") {
                Some("air.greater") => self.builder.execution_mode(entry, mode::DEPTH_GREATER, &[]),
                Some("air.less") => self.builder.execution_mode(entry, mode::DEPTH_LESS, &[]),
                _ => {}
            }
            self.outputs.writes_depth = true;
            return Ok(Target::Variable(variable, VaryingNumeric::Float, 1));
        }
        if description.has("air.stencil") {
            if !self.options.stencil_export {
                return Err("the chip cannot take a stencil value from a shader".to_string());
            }
            self.builder.capability(capability::STENCIL_EXPORT);
            self.needs.insert(SpirvNeeds::STENCIL_EXPORT);
            let variable = self.output_variable(word, Some(builtin::FRAG_STENCIL_REF));
            self.builder.execution_mode(entry, mode::STENCIL_REF_REPLACING, &[]);
            return Ok(Target::Variable(variable, VaryingNumeric::Signed, 1));
        }
        if description.has("air.sample_mask") {
            let array = self.builder.type_array(word, 1);
            let variable = self.output_variable(array, Some(builtin::SAMPLE_MASK));
            return Ok(Target::SampleMask(variable));
        }
        if let Some(place) = description.integer_after("air.render_target") {
            let interface = self.interface_type(numeric, count);
            let variable = self.output_variable(interface, None);
            self.builder.decorate(variable, decoration::LOCATION, &[place]);
            // The second number after the key is which of the two sources of a blend it is.
            let source = description
                .position_of("air.render_target")
                .and_then(|at| description.integer_at(at + 2))
                .unwrap_or(0);
            if source == i64::from(DECORATION_INDEX_SECOND) {
                self.builder
                    .decorate(variable, decoration::INDEX, &[DECORATION_INDEX_SECOND]);
                self.needs.insert(SpirvNeeds::DUAL_SOURCE);
            }
            return Ok(Target::Variable(variable, numeric, count));
        }
        if description.has("air.vertex_output") {
            let key = text_after(description, "air.vertex_output").unwrap_or_else(|| argument_name(description));
            let interface = self.interface_type(numeric, count);
            let variable = self.output_variable(interface, None);
            let flat = description.has("air.flat") || numeric != VaryingNumeric::Float;
            self.outputs.varyings.push(PendingOutput {
                name: identifier(&format!("v_{key}")),
                variable,
                components: count as u8,
                numeric,
                flat,
            });
            return Ok(Target::Variable(variable, numeric, count));
        }
        if description.has("air.amplification_count") {
            return Ok(Target::Nothing);
        }
        Err(format!(
            "the shader returns '{}', which is not supported",
            argument_name(description)
        ))
    }

    /// A built-in variable for the layer or viewport, when a vertex shader may write one.
    fn layer_variable(&mut self, wanted: u32, which: u32) -> Option<u32> {
        if !self.options.layer_output {
            return None;
        }
        self.layer_capability(wanted);
        let word = self.builder.type_u32();
        Some(self.output_variable(word, Some(which)))
    }

    /// A returned value as the 32-bit lanes its variable holds.
    pub(super) fn as_interface(
        &mut self,
        value: u32,
        number: Number,
        lanes: u32,
        numeric: VaryingNumeric,
        count: u32,
    ) -> u32 {
        let scalar = self.number_type(number);
        let element = self.interface_type(numeric, 1);
        let parts: Vec<u32> = (0..count.max(1))
            .map(|lane| {
                if lane >= lanes {
                    return self.zero(element);
                }
                let one = match lanes {
                    1 => value,
                    _ => self.extract(scalar, value, lane),
                };
                if number.is_float() {
                    return self.as_f32(one);
                }
                if number == Number::Bool {
                    let (yes, no) = (self.every_lane(element, 1), self.every_lane(element, 0));
                    return self.builder.value(op::SELECT, element, &[one, yes, no]);
                }
                let one = match numeric {
                    VaryingNumeric::Signed => self.signed(one, number.bits()),
                    _ => one,
                };
                let word = self.builder.type_u32();
                let width = self.builder.width_of(self.builder.type_of(one));
                let wide = match width {
                    32 => one,
                    _ if numeric == VaryingNumeric::Signed => self.builder.value(op::SIGNED_CONVERT, word, &[one]),
                    _ => self.resized(one, 32),
                };
                self.bitcast(element, wide)
            })
            .collect();
        match parts.len() {
            1 => parts[0],
            _ => {
                let type_id = self.interface_type(numeric, count);
                self.construct(type_id, &parts)
            }
        }
    }

    /// Writes the outputs from the returned value and ends the function.
    pub(super) fn emit_return(&mut self, value: Option<usize>) -> Result<(), String> {
        if !self.outputs.open {
            match value {
                Some(value) => {
                    let value = self.value(value)?;
                    self.builder.terminate(op::RETURN_VALUE, &[value]);
                }
                None => self.builder.terminate(op::RETURN, &[]),
            }
            return Ok(());
        }
        let targets = self.outputs.targets.clone();
        if let (Some(value), false) = (value, targets.is_empty()) {
            let module = self.module;
            let type_index = self.air_type(value)?;
            let whole = self.value(value)?;
            let members: Vec<(usize, u32)> = match module.type_at(type_index) {
                AirType::Struct { fields, .. } => {
                    let mut members = Vec::with_capacity(fields.len());
                    for (member, &field) in fields.iter().enumerate() {
                        let kind = self.value_type_of(field)?;
                        members.push((field, self.extract(kind, whole, member as u32)));
                    }
                    members
                }
                _ => vec![(type_index, whole)],
            };
            for (&target, &(kind, member)) in targets.iter().zip(&members) {
                self.write_output(target, kind, member)?;
            }
        }
        if self.end_stage()? {
            return Ok(());
        }
        self.finish_outputs();
        if self.ordered {
            self.builder.effect(op::END_INVOCATION_INTERLOCK, &[]);
        }
        self.builder.terminate(op::RETURN, &[]);
        Ok(())
    }

    fn write_output(&mut self, target: Target, type_index: usize, value: u32) -> Result<(), String> {
        let module = self.module;
        match target {
            Target::Variable(variable, numeric, count) => {
                let (number, lanes) = lanes_of(module, type_index).ok_or("a result that is an aggregate")?;
                let value = self.as_interface(value, number, lanes, numeric, count);
                self.builder.effect(op::STORE, &[variable, value]);
            }
            Target::ClipDistance(variable, length) => {
                let element_index = match module.type_at(type_index) {
                    AirType::Array { element, .. } => Some(*element),
                    _ => None,
                };
                let float = self.builder.type_f32();
                let pointer = self.builder.type_pointer(storage::OUTPUT, float);
                for place in 0..length {
                    let one = match element_index {
                        Some(element) => {
                            let kind = self.value_type_of(element)?;
                            let one = self.extract(kind, value, place);
                            self.as_f32(one)
                        }
                        None => self.as_f32(value),
                    };
                    let index = self.builder.constant_u32(place);
                    let to = self.builder.value(op::ACCESS_CHAIN, pointer, &[variable, index]);
                    self.builder.effect(op::STORE, &[to, one]);
                }
            }
            Target::SampleMask(variable) => {
                let word = self.builder.type_int(32, true);
                let mask = self.resized(value, 32);
                let mask = self.bitcast(word, mask);
                let pointer = self.builder.type_pointer(storage::OUTPUT, word);
                let index = self.builder.constant_u32(0);
                let to = self.builder.value(op::ACCESS_CHAIN, pointer, &[variable, index]);
                self.builder.effect(op::STORE, &[to, mask]);
            }
            Target::Layer | Target::Viewport => {
                let layer = matches!(target, Target::Layer);
                let value = self.resized(value, 32);
                let variable = if layer {
                    self.outputs.layer
                } else {
                    self.outputs.viewport
                };
                match variable {
                    Some(variable) => self.builder.effect(op::STORE, &[variable, value]),
                    // Without the output, what is meant for another layer is thrown away.
                    None if layer => self.outputs.layer = Some(value),
                    None => self.outputs.viewport = Some(value),
                }
            }
            Target::Nothing => {}
        }
        Ok(())
    }

    /// A value for the next stage whose location is given with the others.
    pub(super) fn add_varying(
        &mut self,
        name: String,
        variable: u32,
        components: u8,
        numeric: VaryingNumeric,
        flat: bool,
    ) {
        self.outputs.varyings.push(PendingOutput {
            name,
            variable,
            components,
            numeric,
            flat,
        });
    }

    /// What every vertex shader ends with.
    fn finish_outputs(&mut self) {
        if let Some(variable) = self.outputs.point_size {
            if !self
                .outputs
                .targets
                .iter()
                .any(|target| matches!(target, Target::Variable(to, ..) if *to == variable))
            {
                let one = self.builder.constant_f32(1.0);
                self.builder.effect(op::STORE, &[variable, one]);
            }
        }
        if !self.options.layer_output && matches!(self.kind, Kind::Vertex | Kind::PostTessellation) {
            let (layer, viewport) = (self.outputs.layer.take(), self.outputs.viewport.take());
            for (value, field) in [(layer, RootField::TargetLayer), (viewport, RootField::TargetViewport)] {
                if let Some(value) = value {
                    self.cull_unless(value, field);
                }
            }
        }
    }

    /// Moves the vertex out of sight when `value` is not the layer or viewport being drawn.
    fn cull_unless(&mut self, value: u32, field: RootField) {
        let Some(position) = self.outputs.position else {
            return;
        };
        let wanted = self.root_value(field);
        let boolean = self.builder.type_bool();
        let float = self.builder.type_f32();
        let four = self.builder.type_vector(float, 4);
        let four_truths = self.builder.type_vector(boolean, 4);
        let other = self.builder.value(op::INTEGER_NOT_EQUAL, boolean, &[value, wanted]);
        let other = self.splat(four_truths, other);
        let outside = self.builder.constant_f32(OUTSIDE);
        let one = self.builder.constant_f32(1.0);
        let gone = self.builder.constant_composite(four, &[outside, outside, outside, one]);
        let here = self.builder.value(op::LOAD, four, &[position]);
        let chosen = self.builder.value(op::SELECT, four, &[other, gone, here]);
        self.builder.effect(op::STORE, &[position, chosen]);
    }

    /// Gives the values between stages their locations: the vertex side's own when given, else
    /// in the order of their names. Answers what the other side needs to know of them.
    pub(super) fn assign_locations(&mut self) -> Vec<SpirvVarying> {
        let mut found: Vec<(SpirvVarying, u32)> = self
            .outputs
            .varyings
            .iter()
            .map(|item| (&item.name, item.variable, item.components, item.numeric, item.flat))
            .chain(
                self.inputs
                    .varyings
                    .iter()
                    .map(|item| (&item.name, item.variable, item.components, item.numeric, item.flat)),
            )
            .map(|(name, variable, components, numeric, flat)| {
                let varying = SpirvVarying {
                    name: name.clone(),
                    location: 0,
                    components,
                    numeric,
                    flat,
                };
                (varying, variable)
            })
            .collect();
        found.sort_by(|left, right| left.0.name.cmp(&right.0.name));
        let wanted = &self.options.varyings;
        let mut next = wanted.iter().map(|(_, location)| location + 1).max().unwrap_or(0);
        for (varying, variable) in &mut found {
            let known = wanted.iter().find(|(name, _)| *name == varying.name);
            varying.location = match known {
                Some(&(_, location)) => location,
                None => {
                    next += 1;
                    next - 1
                }
            };
            self.builder
                .decorate(*variable, decoration::LOCATION, &[varying.location]);
        }
        found.into_iter().map(|(varying, _)| varying).collect()
    }
}
