//! A shader's parameters: what each is bound to, and how Apple's compiler describes it.
//!
//! Used by `assemble`. Uses `value`, `statements`, `describe` and `outputs`. A `[[stage_in]]` struct
//! is taken apart into one AIR parameter for each member and put together again in the body.
//!
//! Main parts, in order: `entry`, resources, the stage's inputs, then built-in values.

use super::super::msl_types::{AddressSpace, MslAttribute, MslFunction, MslParameter};
use super::super::ShaderStage;
use super::describe::link_name;
use super::resolve::space_number;
use super::types::{Access, Type, DEVICE, THREAD, THREADGROUP};
use super::value::{Lowerer, Operand, Place, ReturnTarget, Value};

/// The next free slot of each kind of resource, for parameters that name none.
#[derive(Default)]
struct Slots {
    used: Vec<(u8, u32)>,
}

const BUFFER: u8 = 0;
const TEXTURE: u8 = 1;
const SAMPLER: u8 = 2;
const SHARED: u8 = 3;

impl Slots {
    /// The written slots a parameter takes, noted before any slot is chosen for another.
    fn reserve(&mut self, class: u8, start: u32, count: u32) {
        self.used
            .extend((start..start.saturating_add(count.min(256))).map(|slot| (class, slot)));
    }

    fn take(&mut self, class: u8, named: Option<u32>, count: u32) -> u32 {
        let start = named.unwrap_or_else(|| {
            let mut start = 0;
            while (start..start + count).any(|slot| self.used.contains(&(class, slot))) {
                start += 1;
            }
            start
        });
        self.reserve(class, start, count);
        start
    }
}

fn named_slot(attributes: &[MslAttribute]) -> Option<u32> {
    attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::Buffer(slot) | MslAttribute::Texture(slot) | MslAttribute::Sampler(slot) => Some(*slot),
        _ => None,
    })
}

pub(super) fn detail<'a>(attributes: &'a [MslAttribute], wanted: &str) -> Option<&'a str> {
    attributes.iter().find_map(|attribute| match attribute {
        MslAttribute::Detail(name, argument) if *name == wanted => Some(argument.as_str()),
        _ => None,
    })
}

/// The name a built-in value has in Apple's descriptions.
fn built_in_key(attribute: &MslAttribute) -> Option<&str> {
    use MslAttribute as A;
    Some(match attribute {
        A::VertexId => "air.vertex_id",
        A::InstanceId => "air.instance_id",
        A::BaseVertex => "air.base_vertex",
        A::BaseInstance => "air.base_instance",
        A::FrontFacing => "air.front_facing",
        A::PointCoord => "air.point_coord",
        A::SampleId => "air.sample_id",
        A::SampleMask => "air.sample_mask_in",
        A::PrimitiveId => "air.primitive_id",
        A::RenderTargetArrayIndex => "air.render_target_array_index",
        A::ViewportArrayIndex => "air.viewport_array_index",
        A::ThreadsPerGrid => "air.threads_per_grid",
        A::GridOrigin => "air.stage_in_grid_origin",
        A::GridSize => "air.stage_in_grid_size",
        A::ThreadgroupsPerGrid => "air.threadgroups_per_grid",
        A::ThreadPositionInGrid => "air.thread_position_in_grid",
        A::ThreadgroupPositionInGrid => "air.threadgroup_position_in_grid",
        A::ThreadPositionInThreadgroup => "air.thread_position_in_threadgroup",
        A::ThreadsPerThreadgroup => "air.threads_per_threadgroup",
        A::DispatchThreadsPerThreadgroup => "air.dispatch_threads_per_threadgroup",
        A::ThreadIndexInThreadgroup => "air.thread_index_in_threadgroup",
        A::ThreadIndexInSimdgroup => "air.thread_index_in_simdgroup",
        A::ThreadsPerSimdgroup => "air.threads_per_simdgroup",
        A::SimdgroupIndexInThreadgroup => "air.simdgroup_index_in_threadgroup",
        A::SimdgroupsPerThreadgroup => "air.simdgroups_per_threadgroup",
        A::ThreadExecutionWidth => "air.thread_execution_width",
        A::ThreadIndexInQuadgroup => "air.thread_index_in_quadgroup",
        A::QuadgroupIndexInThreadgroup => "air.quadgroup_index_in_threadgroup",
        A::QuadgroupsPerThreadgroup => "air.quadgroups_per_threadgroup",
        A::Other(name) => match name.as_str() {
            "barycentric_coord" => "air.barycentric_coord",
            "amplification_id" => "air.amplification_id",
            "amplification_count" => "air.amplification_count",
            _ => return None,
        },
        _ => return None,
    })
}

impl Lowerer<'_> {
    /// Whether what a `function_constant` marks is there.
    pub(super) fn present(&mut self, attributes: &[MslAttribute]) -> bool {
        match detail(attributes, "function_constant") {
            Some(written) => {
                let names = Default::default();
                self.types
                    .number_from_text(written, &names)
                    .is_none_or(|value| value != 0)
            }
            None => true,
        }
    }

    /// Writes the entry function's body; gives the descriptions of its results and parameters,
    /// and the type it returns.
    pub(super) fn entry(&mut self, function: &MslFunction) -> Result<(Vec<usize>, Vec<usize>, usize), String> {
        let stage = function.stage.ok_or("not a shader")?;
        let mut slots = Slots::default();
        // Slots that are named are taken before any is chosen.
        for parameter in &function.parameters {
            self.reserve_written(parameter, &mut slots)?;
        }
        let mut described = Vec::new();
        for parameter in &function.parameters {
            self.parameter(stage, parameter, &mut slots, &mut described)?;
        }
        let names = self.names.clone();
        let result = self.types.resolve(&function.return_type, AddressSpace::None, &names)?;
        let place = match result {
            Type::Void => None,
            ref kind => Some(self.variable(kind)),
        };
        let after = self.body.new_block();
        self.returns.push(ReturnTarget {
            block: after,
            place: place.clone(),
        });
        self.statements(&function.body)?;
        self.returns.pop();
        self.body.jump(after);
        self.body.switch_to(after);
        let (outputs, returned) = self.outputs(stage, function, place)?;
        Ok((outputs, described, returned))
    }

    /// Takes the slots a parameter writes: all of them, for an array of textures or samplers.
    fn reserve_written(&mut self, parameter: &MslParameter, slots: &mut Slots) -> Result<(), String> {
        for attribute in &parameter.attributes {
            let (class, start) = match attribute {
                MslAttribute::Buffer(slot) => (BUFFER, *slot),
                MslAttribute::Texture(slot) => (TEXTURE, *slot),
                MslAttribute::Sampler(slot) => (SAMPLER, *slot),
                MslAttribute::Threadgroup(slot) => (SHARED, *slot),
                MslAttribute::Detail("threadgroup", text) => match text.parse() {
                    Ok(slot) => (SHARED, slot),
                    Err(_) => continue,
                },
                _ => continue,
            };
            let names = self.names.clone();
            let count = match self.parameter_type(parameter, &names)? {
                Type::Array(element, count) if element.holds_resources() => count.min(256) as u32,
                _ => 1,
            };
            slots.reserve(class, start, count);
        }
        Ok(())
    }

    /// A new AIR parameter and its description, numbered as the parameter is.
    fn air_parameter(&mut self, type_index: usize, words: &[usize], described: &mut Vec<usize>) -> usize {
        let number = self.builder.said_int(self.body.parameter_types.len() as u64);
        let id = self.body.parameter(type_index);
        let mut items = vec![number];
        items.extend_from_slice(words);
        described.push(self.builder.tuple(&items));
        id
    }

    fn parameter(
        &mut self,
        stage: ShaderStage,
        parameter: &MslParameter,
        slots: &mut Slots,
        described: &mut Vec<usize>,
    ) -> Result<(), String> {
        let names = self.names.clone();
        let kind = self.parameter_type(parameter, &names)?;
        let attributes = &parameter.attributes;
        let name = parameter.name.as_str();
        if !self.present(attributes) {
            // The shader still names it, where the same constant keeps it from being used.
            let kind = kind.loaded();
            if matches!(
                kind,
                Type::Texture(_) | Type::Sampler | Type::Pointer(..) | Type::Opaque(..)
            ) {
                let zero = self.zero_value(&kind);
                self.declare(name, Operand::Value(zero));
            } else {
                let room = self.variable(&kind);
                self.declare(name, Operand::Place(room));
            }
            return Ok(());
        }
        if attributes.contains(&MslAttribute::StageIn) {
            return self.stage_input(stage, name, &kind, described);
        }
        let element = match &kind {
            Type::Array(element, count) => Some((element.as_ref().clone(), *count)),
            _ => None,
        };
        let held = element.as_ref().map_or(&kind, |(element, _)| element);
        let count = element.as_ref().map_or(1, |(_, count)| (*count).min(1 << 12) as u32);
        match held {
            Type::Texture(_) | Type::Sampler => {
                let class = if matches!(held, Type::Sampler) {
                    SAMPLER
                } else {
                    TEXTURE
                };
                let slot = slots.take(class, named_slot(attributes), count);
                let words = self.resource_words(held, slot, count, kind.metal_name(), name);
                match element {
                    None => {
                        let type_index = self.builder.value_type(held);
                        let id = self.air_parameter(type_index, &words, described);
                        self.declare(name, Operand::Value(Value::new(id, kind.clone())));
                    }
                    Some(_) => {
                        // An array of them is a list the shader reads through a pointer.
                        let type_index = self.builder.pointer_type(THREAD);
                        let id = self.air_parameter(type_index, &words, described);
                        self.declare(name, Operand::Place(Place::new(id, kind.clone(), THREAD)));
                    }
                }
                return Ok(());
            }
            Type::Opaque(type_name, _) => {
                let key = match type_name.split('<').next().unwrap_or_default() {
                    "visible_function_table" => "air.visible_function_table",
                    "intersection_function_table" => "air.intersection_function_table",
                    "acceleration_structure" | "instance_acceleration_structure" => {
                        "air.instance_acceleration_structure"
                    }
                    "primitive_acceleration_structure" => "air.primitive_acceleration_structure",
                    other => return Err(format!("a shader that takes a '{other}' is not supported")),
                };
                let slot = slots.take(BUFFER, named_slot(attributes), count);
                let mut words = vec![self.builder.text(key)];
                words.extend(self.location_words(slot, count));
                words.extend(self.name_words(&kind.metal_name(), name));
                let type_index = self.builder.value_type(&kind);
                let id = self.air_parameter(type_index, &words, described);
                self.declare(name, Operand::Value(Value::new(id, kind.clone())));
                return Ok(());
            }
            _ => {}
        }
        if parameter.parameter_type.is_reference
            || matches!(kind, Type::Pointer(..))
            || (parameter.address_space == AddressSpace::Threadgroup && matches!(kind, Type::Array(..)))
        {
            return self.buffer_parameter(parameter, &kind, slots, described);
        }
        self.built_in(stage, parameter, &kind, described)
    }

    fn buffer_parameter(
        &mut self,
        parameter: &MslParameter,
        kind: &Type,
        slots: &mut Slots,
        described: &mut Vec<usize>,
    ) -> Result<(), String> {
        let name = parameter.name.as_str();
        let (pointee, space, reference) = match kind {
            Type::Pointer(to, space) if !parameter.parameter_type.is_reference => (to.as_ref().clone(), *space, false),
            other => (other.clone(), space_number(parameter.address_space), true),
        };
        let shared = space == THREADGROUP;
        if !shared && !matches!(space, DEVICE | super::types::CONSTANT) {
            return Err(format!("parameter '{name}' is bound to nothing"));
        }
        let named = match shared {
            true => parameter.attributes.iter().find_map(|attribute| match attribute {
                MslAttribute::Threadgroup(slot) => Some(*slot),
                MslAttribute::Detail("threadgroup", text) => text.parse().ok(),
                _ => None,
            }),
            false => named_slot(&parameter.attributes),
        };
        let slot = slots.take(if shared { SHARED } else { BUFFER }, named, 1);
        // An array behind a reference is described by one element.
        let described_type = match &pointee {
            Type::Array(element, _) => element.as_ref().clone(),
            other => other.clone(),
        };
        let holds = !shared && described_type.holds_resources();
        let mut words = vec![self.builder.text(match holds {
            true => "air.indirect_buffer",
            false => "air.buffer",
        })];
        if reference {
            words.push(self.builder.text("air.buffer_size"));
            words.push(self.builder.said_int(pointee.size()));
        }
        words.extend(self.location_words(slot, 1));
        let writes = space != super::types::CONSTANT && (!parameter.is_const || pointee == Type::Void);
        let access = if writes { "air.read_write" } else { "air.read" };
        words.push(self.builder.text(access));
        words.push(self.builder.text("air.address_space"));
        words.push(self.builder.said_int(u64::from(space)));
        words.extend(self.pointee_words(&described_type, holds)?);
        words.extend(self.name_words(&described_type.metal_name(), name));
        let type_index = self.builder.pointer_type(space);
        let id = self.air_parameter(type_index, &words, described);
        let operand = match reference {
            true => Operand::Place(Place::new(id, pointee, space)),
            false => Operand::Value(Value::new(id, Type::pointer(pointee, space))),
        };
        self.declare(name, operand);
        Ok(())
    }

    fn built_in(
        &mut self,
        stage: ShaderStage,
        parameter: &MslParameter,
        kind: &Type,
        described: &mut Vec<usize>,
    ) -> Result<(), String> {
        let name = parameter.name.as_str();
        let attributes = &parameter.attributes;
        let type_name = kind.metal_name();
        let color = attributes.iter().find_map(|attribute| match attribute {
            MslAttribute::Color(place) => Some(*place),
            _ => None,
        });
        let words = if let Some(place) = color {
            let key = self.builder.text("air.render_target");
            let place = self.builder.said_int(u64::from(place));
            vec![key, place]
        } else if attributes.contains(&MslAttribute::Position) {
            ["air.position", "air.center", "air.no_perspective"]
                .iter()
                .map(|word| self.builder.text(word))
                .collect()
        } else if stage == ShaderStage::Fragment
            && attributes
                .iter()
                .any(|attribute| matches!(attribute, MslAttribute::User(_)))
        {
            let value_type = kind.loaded();
            let mut words = vec![
                self.builder.text("air.fragment_input"),
                self.builder.text(&link_name(name, &value_type, attributes)),
            ];
            let flat = attributes.contains(&MslAttribute::Flat)
                || value_type.numbers().is_some_and(|numbers| !numbers.0.is_float());
            if flat {
                words.push(self.builder.text("air.flat"));
            } else {
                let sampling = detail(attributes, "sampling");
                let (place, straight) = self.interpolation(attributes, sampling);
                words.push(self.builder.text(place));
                words.push(self.builder.text(if straight {
                    "air.no_perspective"
                } else {
                    "air.perspective"
                }));
            }
            words
        } else {
            let key = attributes
                .iter()
                .find_map(built_in_key)
                .ok_or_else(|| format!("parameter '{name}' has no meaning the translator knows"))?
                .to_string();
            let mut words = vec![self.builder.text(&key)];
            if key == "air.barycentric_coord" {
                let flat = attributes.contains(&MslAttribute::Straight);
                words.push(self.builder.text("air.center"));
                let how = if flat { "air.no_perspective" } else { "air.perspective" };
                words.push(self.builder.text(how));
            }
            words
        };
        let mut words = words;
        words.extend(self.name_words(&type_name, name));
        let type_index = self.builder.value_type(&kind.loaded());
        let id = self.air_parameter(type_index, &words, described);
        let room = self.variable(kind);
        self.store_place(&room, &Value::new(id, kind.loaded()))?;
        self.declare(name, Operand::Place(room));
        Ok(())
    }

    /// The `[[stage_in]]` struct, one parameter for each of its members.
    fn stage_input(
        &mut self,
        stage: ShaderStage,
        name: &str,
        kind: &Type,
        described: &mut Vec<usize>,
    ) -> Result<(), String> {
        let Type::Struct(fields) = kind else {
            return Err("'[[stage_in]]' on what is no struct".to_string());
        };
        let fields = fields.clone();
        let room = self.variable(kind);
        for (number, field) in fields.fields.iter().enumerate() {
            if !self.present(&field.attributes) {
                continue;
            }
            let value_type = field.value_type.loaded();
            let type_name = value_type.metal_name();
            let mut words = Vec::new();
            if stage != ShaderStage::Fragment {
                let location = field.attributes.iter().find_map(|attribute| match attribute {
                    MslAttribute::Attribute(location) => Some(*location),
                    _ => None,
                });
                let location = location.ok_or_else(|| format!("'{}' has no '[[attribute]]'", field.name))?;
                words.push(self.builder.text(match stage {
                    ShaderStage::Compute => "air.stage_in",
                    _ => "air.vertex_input",
                }));
                words.extend(self.location_words(location, 1));
            } else if field.attributes.contains(&MslAttribute::Position) {
                for word in ["air.position", "air.center", "air.no_perspective"] {
                    words.push(self.builder.text(word));
                }
            } else if let Some(key) = field.attributes.iter().find_map(built_in_key) {
                words.push(self.builder.text(key));
            } else {
                words.push(self.builder.text("air.fragment_input"));
                let key = link_name(&field.name, &value_type, &field.attributes);
                words.push(self.builder.text(&key));
                let flat = field.attributes.contains(&MslAttribute::Flat)
                    || value_type.numbers().is_some_and(|numbers| !numbers.0.is_float());
                if flat {
                    words.push(self.builder.text("air.flat"));
                } else {
                    let sampling = detail(&field.attributes, "sampling");
                    let (place, straight) = self.interpolation(&field.attributes, sampling);
                    words.push(self.builder.text(place));
                    let how = if straight {
                        "air.no_perspective"
                    } else {
                        "air.perspective"
                    };
                    words.push(self.builder.text(how));
                }
            }
            words.extend(self.name_words(&type_name, &field.name));
            let type_index = self.builder.value_type(&value_type);
            let id = self.air_parameter(type_index, &words, described);
            let member = self.member_place(&room, number)?;
            self.store_place(&member, &Value::new(id, value_type))?;
        }
        self.declare(name, Operand::Place(room));
        Ok(())
    }

    fn interpolation(&self, attributes: &[MslAttribute], sampling: Option<&str>) -> (&'static str, bool) {
        let has = |word: &str| {
            attributes
                .iter()
                .any(|attribute| matches!(attribute, MslAttribute::Other(name) if name == word))
        };
        let straight = attributes.contains(&MslAttribute::Straight);
        let place = if has("centroid_perspective") || sampling == Some("centroid_no_perspective") {
            "air.centroid"
        } else if has("sample_perspective") || sampling == Some("sample_no_perspective") {
            "air.sample"
        } else {
            "air.center"
        };
        (place, straight)
    }

    pub(super) fn location_words(&mut self, slot: u32, count: u32) -> [usize; 3] {
        let key = self.builder.text("air.location_index");
        let slot = self.builder.said_int(u64::from(slot));
        let count = self.builder.said_int(u64::from(count));
        [key, slot, count]
    }

    pub(super) fn name_words(&mut self, type_name: &str, name: &str) -> [usize; 4] {
        [
            self.builder.text("air.arg_type_name"),
            self.builder.text(type_name),
            self.builder.text("air.arg_name"),
            self.builder.text(name),
        ]
    }

    /// The words that describe a texture or sampler.
    pub(super) fn resource_words(
        &mut self,
        held: &Type,
        slot: u32,
        count: u32,
        type_name: String,
        name: &str,
    ) -> Vec<usize> {
        let mut words = vec![self.builder.text(match held {
            Type::Sampler => "air.sampler",
            _ => "air.texture",
        })];
        words.extend(self.location_words(slot, count));
        if let Type::Texture(texture) = held {
            let access = match texture.access {
                Access::Sample => "air.sample",
                Access::Read => "air.read",
                Access::Write => "air.write",
                Access::ReadWrite => "air.read_write",
            };
            words.push(self.builder.text(access));
        }
        words.extend(self.name_words(&type_name, name));
        words
    }
}
