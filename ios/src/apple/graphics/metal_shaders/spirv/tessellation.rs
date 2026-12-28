//! A `[[patch]]` vertex function as tessellation shaders.
//!
//! Used by `entry` and `calls`. Uses `entry_metadata`, `stage_outputs`, `arguments` and
//! `translator`.
//!
//! The module holds three entry points, all `main`: a vertex shader made here that hands the
//! attributes on, a control shader made here that reads the factor buffer, and the game's
//! function as the evaluation shader. A per-patch attribute is read at the patch's first control
//! point.
//!
//! Main parts, in order: what is kept, `write_tessellation` and its arguments, the control point
//! read, then the vertex and control shaders.

use super::arguments::RootField;
use super::entry_metadata::{read_entry, text_after};
use super::memory::Place;
use super::opcodes::{builtin, capability, decoration, glsl, mode, model, op, storage};
use super::stage_inputs::numeric_of;
use super::translator::Translator;
use super::types::Number;
use super::{SpirvGeometry, SpirvNeeds, VaryingNumeric};
use crate::apple::graphics::metal_shaders::air_metadata::Description;
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;
use crate::apple::graphics::metal_shaders::glsl_shapes::identifier;
use crate::apple::graphics::metal_shaders::VertexAttribute;

/// The most control points a Metal patch and a Vulkan patch both have.
const MOST_CONTROL_POINTS: u32 = 32;
/// Bytes of one patch's factors: halves for the edges, then for the inside.
const TRIANGLE_FACTOR_BYTES: u64 = 8;
const QUAD_FACTOR_BYTES: u64 = 12;

/// One attribute of a patch or of its control points.
#[derive(Clone, Copy)]
struct Attribute {
    location: u32,
    numeric: VaryingNumeric,
    components: u32,
    /// The variable the evaluation shader reads.
    seen: u32,
}

/// What is known of the patch while its shaders are written.
#[derive(Default)]
pub(super) struct Patch {
    quads: bool,
    control_points: u32,
    /// The members of a control point, in the order of the struct AIR's read gives.
    point: Vec<Attribute>,
    whole: Vec<Attribute>,
    /// The evaluation shader's input for the instance's number, when it asks.
    instance: Option<u32>,
}

impl Translator<'_> {
    pub(super) fn write_tessellation(&mut self) -> Result<(), String> {
        self.builder.capability(capability::TESSELLATION);
        self.needs.insert(SpirvNeeds::TESSELLATION);
        let main = self.main;
        let module = self.module;
        let metadata = read_entry(module, self.function, self.kind)?;
        for &node in &metadata.extras {
            let Some(items) = module.metadata_tuple(node) else {
                continue;
            };
            let description = Description { module, items };
            if description.string_at(0) == Some("air.patch") {
                self.patch.quads = description.string_at(1) == Some("quad");
                self.patch.control_points = description
                    .integer_after("air.patch_control_point")
                    .unwrap_or(0)
                    .clamp(1, MOST_CONTROL_POINTS);
            }
        }
        if self.patch.control_points == 0 {
            return Err("a patch without control points".to_string());
        }
        self.declare_outputs(main, &metadata.outputs)?;
        self.bind_arguments(&metadata)?;
        self.write_body()?;
        self.builder.end_function();
        // Each stage lists its own inputs and outputs, and every other variable.
        let evaluation = self.builder.globals().to_vec();
        self.builder
            .entry_point(model::TESSELLATION_EVALUATION, main, &evaluation);
        let shape = if self.patch.quads { mode::QUADS } else { mode::TRIANGLES };
        let spacing = match self.options.tessellation_spacing {
            1 => mode::SPACING_FRACTIONAL_ODD,
            2 => mode::SPACING_FRACTIONAL_EVEN,
            _ => mode::SPACING_EQUAL,
        };
        let winding = if self.options.tessellation_clockwise {
            mode::VERTEX_ORDER_CW
        } else {
            mode::VERTEX_ORDER_CCW
        };
        for wanted in [shape, spacing, winding] {
            self.builder.execution_mode(main, wanted, &[]);
        }
        self.write_pass_through()?;
        self.write_control()?;
        self.geometry = Some(SpirvGeometry::Patch {
            quads: self.patch.quads,
            control_points: self.patch.control_points,
        });
        Ok(())
    }

    /// The arguments only a patch function has; `false` for any other.
    pub(super) fn patch_argument(
        &mut self,
        id: usize,
        type_index: usize,
        description: &Description<'_>,
    ) -> Result<bool, String> {
        let module = self.module;
        if description.has("air.patch_control_point_input") {
            // Every list in the description that names a location is one member.
            let members: Vec<&[Option<usize>]> = (0..description.items.len())
                .filter_map(|index| description.node_at(index))
                .filter_map(|node| module.metadata_tuple(node))
                .collect();
            for items in members {
                let member = Description { module, items };
                if member.has("air.location_index") {
                    let attribute = self.patch_attribute(&member, false)?;
                    self.patch.point.push(attribute);
                }
            }
            let kind = self.value_type_of(type_index)?;
            let token = self.zero(kind);
            self.values.insert(id, token);
        } else if description.has("air.patch_input") {
            let attribute = self.patch_attribute(description, true)?;
            self.patch.whole.push(attribute);
            let interface = self.interface_type(attribute.numeric, attribute.components);
            let loaded = self.builder.value(op::LOAD, interface, &[attribute.seen]);
            let value = self.value_of_interface(loaded, type_index)?;
            self.values.insert(id, value);
        } else if description.has("air.position_in_patch") {
            let float = self.builder.type_f32();
            let three = self.builder.type_vector(float, 3);
            let place = self.builtin_input(builtin::TESS_COORD, three);
            let value = self.value_of_interface(place, type_index)?;
            self.values.insert(id, value);
        } else if description.has("air.patch_id") {
            let word = self.builder.type_u32();
            let patch = self.builtin_input(builtin::PRIMITIVE_ID, word);
            let value = self.value_of_interface(patch, type_index)?;
            self.values.insert(id, value);
        } else if description.has("air.instance_id") {
            let word = self.builder.type_u32();
            let variable = self.builder.global(storage::INPUT, word, None);
            self.builder.decorate(variable, decoration::PATCH, &[]);
            self.patch.instance = Some(variable);
            let instance = self.builder.value(op::LOAD, word, &[variable]);
            let value = self.value_of_interface(instance, type_index)?;
            self.values.insert(id, value);
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// The evaluation shader's input for one attribute.
    fn patch_attribute(&mut self, member: &Description<'_>, per_patch: bool) -> Result<Attribute, String> {
        let type_name = text_after(member, "air.arg_type_name").unwrap_or_default();
        let location = member
            .integer_after("air.location_index")
            .ok_or("a patch attribute without a location")?;
        let components = type_name.chars().last().and_then(|last| last.to_digit(10)).unwrap_or(1);
        let numeric = numeric_of(type_name);
        let interface = self.interface_type(numeric, components);
        let held = match per_patch {
            true => interface,
            false => self.builder.type_array(interface, MOST_CONTROL_POINTS),
        };
        let seen = self.builder.global(storage::INPUT, held, None);
        self.builder.decorate(seen, decoration::LOCATION, &[location]);
        if per_patch {
            self.builder.decorate(seen, decoration::PATCH, &[]);
        }
        Ok(Attribute {
            location,
            numeric,
            components,
            seen,
        })
    }

    /// `MTL_CONTROL_POINT_FN(index, points)`: one control point's attributes.
    pub(super) fn control_point(&mut self, result: Option<usize>, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&index)) = (result, arguments.first()) else {
            return Ok(());
        };
        let index = self.index_value(index)?;
        let type_index = self.air_type(result)?;
        let module = self.module;
        let AirType::Struct { fields, .. } = module.type_at(type_index) else {
            return Err("a control point that is no struct".to_string());
        };
        let mut parts = Vec::with_capacity(fields.len());
        for (number, &field) in fields.iter().enumerate() {
            let attribute = *self
                .patch
                .point
                .get(number)
                .ok_or("a control point member without an attribute")?;
            let interface = self.interface_type(attribute.numeric, attribute.components);
            let pointer = self.builder.type_pointer(storage::INPUT, interface);
            let from = self.builder.value(op::ACCESS_CHAIN, pointer, &[attribute.seen, index]);
            let loaded = self.builder.value(op::LOAD, interface, &[from]);
            parts.push(self.value_of_interface(loaded, field)?);
        }
        let type_id = self.value_type_of(type_index)?;
        let value = self.construct(type_id, &parts);
        self.define(result, value);
        Ok(())
    }

    /// The variables that are no stage's inputs or outputs, which every stage may list.
    fn shared_variables(&self) -> Vec<u32> {
        self.builder
            .globals()
            .iter()
            .copied()
            .filter(|&variable| {
                let (_, pointer) = self.builder.shape_of(self.builder.type_of(variable));
                !matches!(pointer.first(), Some(&(storage::INPUT | storage::OUTPUT)))
            })
            .collect()
    }

    fn stage_variable(&mut self, class: u32, type_id: u32, location: Option<u32>) -> u32 {
        let variable = self.builder.global(class, type_id, None);
        if let Some(location) = location {
            self.builder.decorate(variable, decoration::LOCATION, &[location]);
        }
        variable
    }

    /// Every attribute location, and the one after them that carries the instance's number.
    fn attribute_places(&self) -> (Vec<(Attribute, bool)>, u32) {
        let all: Vec<(Attribute, bool)> = self
            .patch
            .point
            .iter()
            .map(|&attribute| (attribute, false))
            .chain(self.patch.whole.iter().map(|&attribute| (attribute, true)))
            .collect();
        let next = all
            .iter()
            .map(|(attribute, _)| attribute.location + 1)
            .max()
            .unwrap_or(0);
        (all, next)
    }

    fn write_pass_through(&mut self) -> Result<(), String> {
        let nothing = self.builder.type_void();
        let function = self.builder.id();
        self.builder.begin_function(function, nothing, &[]);
        let (attributes, instance_place) = self.attribute_places();
        let mut used = Vec::new();
        for (attribute, _) in attributes {
            let interface = self.interface_type(attribute.numeric, attribute.components);
            let from = self.stage_variable(storage::INPUT, interface, Some(attribute.location));
            let to = self.stage_variable(storage::OUTPUT, interface, Some(attribute.location));
            let value = self.builder.value(op::LOAD, interface, &[from]);
            self.builder.effect(op::STORE, &[to, value]);
            used.extend([from, to]);
            self.inputs.attributes.push(VertexAttribute {
                name: identifier(&format!("in_attribute_{}", attribute.location)),
                location: attribute.location,
                components: attribute.components as u8,
                is_integer: attribute.numeric != VaryingNumeric::Float,
            });
        }
        if self.patch.instance.is_some() {
            let word = self.builder.type_u32();
            let from = self.stage_variable(storage::INPUT, word, None);
            self.builder
                .decorate(from, decoration::BUILT_IN, &[builtin::INSTANCE_INDEX]);
            let to = self.stage_variable(storage::OUTPUT, word, Some(instance_place));
            let value = self.builder.value(op::LOAD, word, &[from]);
            self.builder.effect(op::STORE, &[to, value]);
            used.extend([from, to]);
        }
        self.builder.terminate(op::RETURN, &[]);
        self.builder.end_function();
        self.builder.entry_point(model::VERTEX, function, &used);
        Ok(())
    }

    fn write_control(&mut self) -> Result<(), String> {
        let nothing = self.builder.type_void();
        let function = self.builder.id();
        self.builder.begin_function(function, nothing, &[]);
        let word = self.builder.type_u32();
        let points = self.patch.control_points;
        let (attributes, instance_place) = self.attribute_places();
        let mut used = Vec::new();
        let turn = self.stage_variable(storage::INPUT, word, None);
        self.builder
            .decorate(turn, decoration::BUILT_IN, &[builtin::INVOCATION_ID]);
        let turn_value = self.builder.value(op::LOAD, word, &[turn]);
        used.push(turn);
        let zero = self.builder.constant_u32(0);
        for (attribute, per_patch) in attributes {
            let interface = self.interface_type(attribute.numeric, attribute.components);
            let in_array = self.builder.type_array(interface, MOST_CONTROL_POINTS);
            let from = self.stage_variable(storage::INPUT, in_array, Some(attribute.location));
            let held = match per_patch {
                true => interface,
                false => self.builder.type_array(interface, points),
            };
            let to = self.stage_variable(storage::OUTPUT, held, Some(attribute.location));
            used.extend([from, to]);
            let in_pointer = self.builder.type_pointer(storage::INPUT, interface);
            let index = if per_patch { zero } else { turn_value };
            let at = self.builder.value(op::ACCESS_CHAIN, in_pointer, &[from, index]);
            let value = self.builder.value(op::LOAD, interface, &[at]);
            if per_patch {
                self.builder.decorate(to, decoration::PATCH, &[]);
                self.builder.effect(op::STORE, &[to, value]);
            } else {
                let out_pointer = self.builder.type_pointer(storage::OUTPUT, interface);
                let out = self.builder.value(op::ACCESS_CHAIN, out_pointer, &[to, turn_value]);
                self.builder.effect(op::STORE, &[out, value]);
            }
        }
        let patch = self.stage_variable(storage::INPUT, word, None);
        self.builder
            .decorate(patch, decoration::BUILT_IN, &[builtin::PRIMITIVE_ID]);
        used.push(patch);
        let mut number = self.builder.value(op::LOAD, word, &[patch]);
        if let Some(seen) = self.patch.instance {
            // Known only now: the evaluation shader's input takes the place this one writes.
            self.builder.decorate(seen, decoration::LOCATION, &[instance_place]);
            let in_array = self.builder.type_array(word, MOST_CONTROL_POINTS);
            let from = self.stage_variable(storage::INPUT, in_array, Some(instance_place));
            let to = self.stage_variable(storage::OUTPUT, word, Some(instance_place));
            self.builder.decorate(to, decoration::PATCH, &[]);
            used.extend([from, to]);
            let pointer = self.builder.type_pointer(storage::INPUT, word);
            let at = self.builder.value(op::ACCESS_CHAIN, pointer, &[from, zero]);
            let instance = self.builder.value(op::LOAD, word, &[at]);
            self.builder.effect(op::STORE, &[to, instance]);
            // Each instance may have factors of its own.
            let stride = self.root_value(RootField::TessellationStride);
            let before = self.builder.value(op::INTEGER_MUL, word, &[instance, stride]);
            number = self.builder.value(op::INTEGER_ADD, word, &[number, before]);
        }
        self.write_factors(number, &mut used)?;
        self.builder.terminate(op::RETURN, &[]);
        self.builder.end_function();
        used.extend(self.shared_variables());
        self.builder.entry_point(model::TESSELLATION_CONTROL, function, &used);
        self.builder.execution_mode(function, mode::OUTPUT_VERTICES, &[points]);
        Ok(())
    }

    /// The patch's factors from the buffer the game set, times its scale.
    fn write_factors(&mut self, number: u32, used: &mut Vec<u32>) -> Result<(), String> {
        let float = self.builder.type_f32();
        let long = self.builder.type_int(64, false);
        let (edges, insides, bytes) = match self.patch.quads {
            true => (4, 2, QUAD_FACTOR_BYTES),
            false => (3, 1, TRIANGLE_FACTOR_BYTES),
        };
        let base = self.root_value(RootField::TessellationFactors);
        let scale = self.root_value(RootField::TessellationScale);
        let wide = self.builder.value(op::UNSIGNED_CONVERT, long, &[number]);
        let size = self.builder.constant_u64(bytes);
        let offset = self.builder.value(op::INTEGER_MUL, long, &[wide, size]);
        let start = self.builder.value(op::INTEGER_ADD, long, &[base, offset]);
        for (which, count, size, first) in [
            (builtin::TESS_LEVEL_OUTER, edges, 4, 0),
            (builtin::TESS_LEVEL_INNER, insides, 2, edges),
        ] {
            let array = self.builder.type_array(float, size);
            let levels = self.stage_variable(storage::OUTPUT, array, None);
            self.builder.decorate(levels, decoration::BUILT_IN, &[which]);
            self.builder.decorate(levels, decoration::PATCH, &[]);
            used.push(levels);
            let pointer = self.builder.type_pointer(storage::OUTPUT, float);
            for place in 0..count {
                let at = self.builder.constant_u64(u64::from(first + place) * 2);
                let address = self.builder.value(op::INTEGER_ADD, long, &[start, at]);
                let factor = self.load_number(Place::Physical(address), Number::Half, false)?;
                let factor = self.as_f32(factor);
                let factor = self.builder.value(op::FLOAT_MUL, float, &[factor, scale]);
                // A factor that is not a number draws nothing, as zero does.
                let zero = self.builder.constant_f32(0.0);
                let most = self.builder.constant_f32(64.0);
                let factor = self.builder.glsl(glsl::NUMBER_CLAMP, float, &[factor, zero, most]);
                let index = self.builder.constant_u32(place);
                let to = self.builder.value(op::ACCESS_CHAIN, pointer, &[levels, index]);
                self.builder.effect(op::STORE, &[to, factor]);
            }
        }
        Ok(())
    }
}
