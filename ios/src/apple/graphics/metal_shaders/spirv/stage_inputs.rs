//! What a shader is given besides its resources.
//!
//! Built-in numbers, vertex attributes, the values blended from the vertex shader and the colour
//! already in the picture.
//!
//! Used by `entry`, `subgroups`, `interpolation` and others that read a built-in. Uses
//! `entry_metadata`, `arguments`, `sampling` and `translator`. A value between stages is always 32
//! bits wide there and narrowed on arrival.
//!
//! Main parts, in order: `Inputs`, built-in variables, `bind_input` for each kind of argument, and
//! the colour already in the picture.

use std::collections::HashMap;

use super::arguments::RootField;
use super::entry_metadata::{argument_name, text_after};
use super::opcodes::{builtin, capability, decoration, op, storage};
use super::translator::{Kind, Translator};
use super::types::{lanes_of, Number};
use super::{SpirvNeeds, VaryingNumeric};
use crate::apple::graphics::metal_shaders::air_metadata::Description;
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;
use crate::apple::graphics::metal_shaders::glsl_shapes::identifier;
use crate::apple::graphics::metal_shaders::VertexAttribute;

/// The set whose bindings are the colour attachments a shader reads.
pub(super) const ATTACHMENT_SET: u32 = 2;
const DIM_SUBPASS: u32 = 6;

/// A value blended from the vertex shader that still needs its location.
pub(super) struct PendingVarying {
    pub name: String,
    pub variable: u32,
    pub components: u8,
    pub numeric: VaryingNumeric,
    pub flat: bool,
}

/// What has been declared of a shader's inputs.
#[derive(Default)]
pub(super) struct Inputs {
    builtins: HashMap<(u32, u32), u32>,
    /// Arguments that are asked for values at chosen places: their input variable and its kind.
    pub interpolants: HashMap<usize, (u32, Number, u32)>,
    pub attributes: Vec<VertexAttribute>,
    pub varyings: Vec<PendingVarying>,
    /// Input attachments and tile images, by colour place.
    attachments: HashMap<u32, u32>,
    /// The kind of each colour a tile function's layout names.
    pub tile_kinds: HashMap<u32, VaryingNumeric>,
}

/// The 32-bit kind a type name has between stages.
pub(super) fn numeric_of(type_name: &str) -> VaryingNumeric {
    let name = type_name.trim_start_matches("packed_");
    if ["uint", "ushort", "uchar", "bool"]
        .iter()
        .any(|start| name.starts_with(start))
    {
        VaryingNumeric::Unsigned
    } else if ["int", "short", "char"].iter().any(|start| name.starts_with(start)) {
        VaryingNumeric::Signed
    } else {
        VaryingNumeric::Float
    }
}

impl Translator<'_> {
    /// The type of `count` values of a kind between stages.
    pub(super) fn interface_type(&mut self, numeric: VaryingNumeric, count: u32) -> u32 {
        let scalar = match numeric {
            VaryingNumeric::Float => self.builder.type_f32(),
            VaryingNumeric::Signed => self.builder.type_int(32, true),
            VaryingNumeric::Unsigned => self.builder.type_u32(),
        };
        match count {
            0 | 1 => scalar,
            _ => self.builder.type_vector(scalar, count.min(4)),
        }
    }

    fn built_in_variable(&mut self, which: u32, type_id: u32) -> u32 {
        if let Some(&variable) = self.inputs.builtins.get(&(which, type_id)) {
            return variable;
        }
        let variable = self.builder.global(storage::INPUT, type_id, None);
        self.builder.decorate(variable, decoration::BUILT_IN, &[which]);
        // A fragment shader's whole numbers are never blended.
        if self.kind == Kind::Fragment && !self.builder.is_float(type_id) && !self.builder.is_bool(type_id) {
            self.builder.decorate(variable, decoration::FLAT, &[]);
        }
        self.inputs.builtins.insert((which, type_id), variable);
        variable
    }

    /// The value of a built-in input.
    pub(super) fn builtin_input(&mut self, which: u32, type_id: u32) -> u32 {
        match which {
            builtin::SAMPLE_ID | builtin::SAMPLE_POSITION => {
                self.builder.capability(capability::SAMPLE_RATE_SHADING);
                self.needs.insert(SpirvNeeds::SAMPLE_SHADING);
            }
            builtin::SUBGROUP_SIZE
            | builtin::SUBGROUP_LOCAL_INVOCATION_ID
            | builtin::SUBGROUP_ID
            | builtin::SUBGROUP_COUNT => {
                self.builder.capability(capability::GROUP_NON_UNIFORM);
                self.needs.insert(SpirvNeeds::SUBGROUP_BASIC);
            }
            _ => {}
        }
        let variable = self.built_in_variable(which, type_id);
        self.builder.value(op::LOAD, type_id, &[variable])
    }

    fn word_input(&mut self, which: u32) -> u32 {
        let word = self.builder.type_u32();
        self.builtin_input(which, word)
    }

    fn triple_input(&mut self, which: u32) -> u32 {
        let word = self.builder.type_u32();
        let three = self.builder.type_vector(word, 3);
        self.builtin_input(which, three)
    }

    /// The threads per group as the pipeline was made with.
    pub(super) fn group_size_constant(&mut self) -> u32 {
        if let Some(constant) = self.group_size {
            return constant;
        }
        let word = self.builder.type_u32();
        let three = self.builder.type_vector(word, 3);
        let parts: Vec<u32> = (0..3).map(|number| self.builder.specialization(number, 1)).collect();
        let constant = self.builder.specialization_composite(three, &parts);
        self.builder
            .decorate(constant, decoration::BUILT_IN, &[builtin::WORKGROUP_SIZE]);
        self.group_size = Some(constant);
        constant
    }

    /// The first thread of this group, as a place in the grid the game asked for.
    ///
    /// A grid that is no whole number of groups is dispatched in parts, with smaller groups at its
    /// far edges, so a group's size is not the step between groups: the root table's is.
    pub(super) fn group_start(&mut self) -> u32 {
        let word = self.builder.type_u32();
        let three = self.builder.type_vector(word, 3);
        let group = self.triple_input(builtin::WORKGROUP_ID);
        let asked = self.root_value(RootField::Group);
        self.builder.value(op::INTEGER_MUL, three, &[group, asked])
    }

    /// The thread's place in the grid.
    fn grid_position(&mut self) -> u32 {
        // Object and mesh shaders are drawn in whole groups.
        if self.kind != Kind::Kernel {
            return self.triple_input(builtin::GLOBAL_INVOCATION_ID);
        }
        let word = self.builder.type_u32();
        let three = self.builder.type_vector(word, 3);
        let start = self.group_start();
        let within = self.triple_input(builtin::LOCAL_INVOCATION_ID);
        self.builder.value(op::INTEGER_ADD, three, &[start, within])
    }

    /// The value of a built-in argument as `u32` lanes, or `None` when the key names none.
    fn built_in_argument(&mut self, description: &Description<'_>) -> Result<Option<u32>, String> {
        let word = self.builder.type_u32();
        let has = |key: &str| description.has(key);
        let value = if has("air.vertex_id") {
            self.word_input(builtin::VERTEX_INDEX)
        } else if has("air.instance_id") {
            self.word_input(builtin::INSTANCE_INDEX)
        } else if has("air.base_instance") {
            self.root_value(RootField::FirstInstance)
        } else if has("air.base_vertex") {
            self.root_value(RootField::FirstVertex)
        } else if has("air.amplification_id") {
            if self.options.multiview {
                self.builder.capability(capability::MULTI_VIEW);
                self.needs.insert(SpirvNeeds::MULTIVIEW);
                self.word_input(builtin::VIEW_INDEX)
            } else {
                self.builder.constant_u32(0)
            }
        } else if has("air.amplification_count") {
            self.builder.constant_u32(if self.options.multiview { 2 } else { 1 })
        } else if has("air.sample_id") {
            self.word_input(builtin::SAMPLE_ID)
        } else if has("air.sample_mask_in") {
            let one = self.builder.type_array(word, 1);
            let mask = self.builtin_input(builtin::SAMPLE_MASK, one);
            self.extract(word, mask, 0)
        } else if has("air.primitive_id") {
            if self.kind == Kind::Fragment {
                self.builder.capability(capability::GEOMETRY);
                self.needs.insert(SpirvNeeds::PRIMITIVE_ID);
            }
            self.word_input(builtin::PRIMITIVE_ID)
        } else if has("air.render_target_array_index") && self.kind == Kind::Fragment {
            self.layer_capability(capability::SHADER_LAYER);
            self.word_input(builtin::LAYER)
        } else if has("air.viewport_array_index") && self.kind == Kind::Fragment {
            self.layer_capability(capability::SHADER_VIEWPORT_INDEX);
            self.word_input(builtin::VIEWPORT_INDEX)
        } else if has("air.thread_position_in_grid") {
            self.grid_position()
        } else if has("air.threadgroup_position_in_grid") {
            self.triple_input(builtin::WORKGROUP_ID)
        } else if has("air.thread_position_in_threadgroup") {
            self.triple_input(builtin::LOCAL_INVOCATION_ID)
        } else if has("air.dispatch_threads_per_threadgroup") {
            match self.kind {
                Kind::Kernel => self.root_value(RootField::Group),
                _ => self.group_size_constant(),
            }
        } else if has("air.threads_per_threadgroup") && self.kind == Kind::Kernel {
            // The pipeline is made with the size of the groups it is dispatched for.
            self.group_size_constant()
        } else if has("air.threads_per_threadgroup") {
            // A group at the grid's far edge is smaller.
            let size = self.group_size_constant();
            let group = self.triple_input(builtin::WORKGROUP_ID);
            let grid = self.root_value(RootField::Grid);
            let three = self.builder.type_vector(word, 3);
            let start = self.builder.value(op::INTEGER_MUL, three, &[group, size]);
            let left = self.builder.value(op::INTEGER_SUB, three, &[grid, start]);
            self.builder
                .glsl(super::opcodes::glsl::UNSIGNED_MIN, three, &[size, left])
        } else if has("air.threadgroups_per_grid") {
            match self.kind {
                Kind::Kernel => self.root_value(RootField::Groups),
                _ => self.triple_input(builtin::WORKGROUP_COUNT),
            }
        } else if has("air.threads_per_grid") {
            self.root_value(RootField::Grid)
        } else if has("air.thread_index_in_threadgroup") {
            self.word_input(builtin::LOCAL_INVOCATION_INDEX)
        } else if has("air.thread_index_in_simdgroup") {
            self.lane_number()
        } else if has("air.threads_per_simdgroup") || has("air.thread_execution_width") {
            self.word_input(builtin::SUBGROUP_SIZE)
        } else if has("air.simdgroup_index_in_threadgroup") {
            self.word_input(builtin::SUBGROUP_ID)
        } else if has("air.simdgroups_per_threadgroup") {
            self.word_input(builtin::SUBGROUP_COUNT)
        } else if has("air.thread_index_in_quadgroup") {
            let lane = self.lane_number();
            let three = self.builder.constant_u32(3);
            self.builder.value(op::BITWISE_AND, word, &[lane, three])
        } else if has("air.quadgroup_index_in_threadgroup") || has("air.quadgroups_per_threadgroup") {
            let size = self.word_input(builtin::SUBGROUP_SIZE);
            let four = self.builder.constant_u32(4);
            let one = self.builder.constant_u32(1);
            let quads = self.builder.value(op::UNSIGNED_DIV, word, &[size, four]);
            let quads = self
                .builder
                .glsl(super::opcodes::glsl::UNSIGNED_MAX, word, &[quads, one]);
            if has("air.quadgroups_per_threadgroup") {
                let groups = self.word_input(builtin::SUBGROUP_COUNT);
                self.builder.value(op::INTEGER_MUL, word, &[groups, quads])
            } else {
                let group = self.word_input(builtin::SUBGROUP_ID);
                let before = self.builder.value(op::INTEGER_MUL, word, &[group, quads]);
                let lane = self.lane_number();
                let own = self.builder.value(op::UNSIGNED_DIV, word, &[lane, four]);
                self.builder.value(op::INTEGER_ADD, word, &[before, own])
            }
        } else {
            return Ok(None);
        };
        Ok(Some(value))
    }

    pub(super) fn layer_capability(&mut self, wanted: u32) {
        if self.options.layer_output {
            self.builder.capability(wanted);
            self.needs.insert(SpirvNeeds::LAYER_OUTPUT);
        } else {
            self.builder.capability(capability::GEOMETRY);
            self.needs.insert(SpirvNeeds::PRIMITIVE_ID);
        }
        if wanted == capability::SHADER_VIEWPORT_INDEX {
            self.builder.capability(capability::MULTI_VIEWPORT);
        }
    }

    /// A value made of 32-bit lanes as the type AIR gives the argument.
    pub(super) fn value_of_interface(&mut self, value: u32, type_index: usize) -> Result<u32, String> {
        let (number, lanes) = lanes_of(self.module, type_index).ok_or("an input that is not a number or vector")?;
        if number != Number::Bool {
            return self.value_of_texel(value, type_index);
        }
        let given = self.builder.lanes_of(self.builder.type_of(value));
        let scalar = self.builder.scalar_of(self.builder.type_of(value));
        let boolean = self.builder.type_bool();
        let parts: Vec<u32> = (0..lanes)
            .map(|lane| {
                let one = match given {
                    1 => value,
                    _ => self.extract(scalar, value, lane.min(given - 1)),
                };
                if self.builder.is_bool(scalar) {
                    one
                } else {
                    let zero = self.zero(scalar);
                    self.builder.value(op::INTEGER_NOT_EQUAL, boolean, &[one, zero])
                }
            })
            .collect();
        Ok(match lanes {
            1 => parts[0],
            _ => {
                let type_id = self.lanes_type(number, lanes);
                self.construct(type_id, &parts)
            }
        })
    }

    /// Gives an argument that is no resource its value; `false` when nothing here knows it.
    pub(super) fn bind_input(
        &mut self,
        id: usize,
        type_index: usize,
        description: &Description<'_>,
    ) -> Result<bool, String> {
        let type_name = text_after(description, "air.arg_type_name").unwrap_or_default();
        if description.has("air.vertex_input") {
            let location = description.integer_after("air.location_index").unwrap_or(0);
            let (_, count) = lanes_of(self.module, type_index).ok_or("a vertex attribute of odd type")?;
            let numeric = numeric_of(type_name);
            let interface = self.interface_type(numeric, count);
            let variable = self.builder.global(storage::INPUT, interface, None);
            self.builder.decorate(variable, decoration::LOCATION, &[location]);
            self.inputs.attributes.push(VertexAttribute {
                name: identifier(&format!("in_{}", identifier(argument_name(description)))),
                location,
                components: count as u8,
                is_integer: numeric != VaryingNumeric::Float,
            });
            let loaded = self.builder.value(op::LOAD, interface, &[variable]);
            let value = self.value_of_interface(loaded, type_index)?;
            self.values.insert(id, value);
            return Ok(true);
        }
        if description.has("air.fragment_input") && self.kind == Kind::Fragment {
            self.bind_varying(id, type_index, description)?;
            return Ok(true);
        }
        if description.has("air.position") && self.kind == Kind::Fragment {
            let float = self.builder.type_f32();
            let four = self.builder.type_vector(float, 4);
            let place = self.builtin_input(builtin::FRAG_COORD, four);
            let value = self.value_of_interface(place, type_index)?;
            self.values.insert(id, value);
            return Ok(true);
        }
        if description.has("air.front_facing") {
            let boolean = self.builder.type_bool();
            let facing = self.builtin_input(builtin::FRONT_FACING, boolean);
            self.values.insert(id, facing);
            return Ok(true);
        }
        if description.has("air.point_coord") {
            let float = self.builder.type_f32();
            let two = self.builder.type_vector(float, 2);
            let place = self.builtin_input(builtin::POINT_COORD, two);
            let value = self.value_of_interface(place, type_index)?;
            self.values.insert(id, value);
            return Ok(true);
        }
        if description.has("air.barycentric_coord") {
            if !self.options.barycentric {
                return Err("the chip has no barycentric coordinates in fragment shaders".to_string());
            }
            self.builder.capability(capability::FRAGMENT_BARYCENTRIC);
            self.needs.insert(SpirvNeeds::BARYCENTRIC);
            let float = self.builder.type_f32();
            let three = self.builder.type_vector(float, 3);
            let which = match description.has("air.no_perspective") {
                true => builtin::BARY_COORD_NO_PERSPECTIVE,
                false => builtin::BARY_COORD,
            };
            let weights = self.builtin_input(which, three);
            let value = self.value_of_interface(weights, type_index)?;
            self.values.insert(id, value);
            return Ok(true);
        }
        if self.bind_imageblock(id, type_index, description)? {
            return Ok(true);
        }
        if let Some(place) = description.integer_after("air.render_target") {
            let color = self.attachment_color(place, numeric_of(type_name))?;
            let value = self.value_of_interface(color, type_index)?;
            self.values.insert(id, value);
            return Ok(true);
        }
        if let Some(value) = self.built_in_argument(description)? {
            let value = self.value_of_interface(value, type_index)?;
            self.values.insert(id, value);
            return Ok(true);
        }
        Ok(false)
    }

    fn bind_varying(&mut self, id: usize, type_index: usize, description: &Description<'_>) -> Result<(), String> {
        let type_name = text_after(description, "air.arg_type_name").unwrap_or_default();
        let key = text_after(description, "air.fragment_input").unwrap_or_else(|| argument_name(description));
        let name = identifier(&format!("v_{key}"));
        // An `interpolant<floatN, …>` is asked for its value by `air.interpolate_*`. AIR passes it
        // as a pointer, and may name only the value's own type.
        let pointer = matches!(self.module.type_at(type_index), AirType::Pointer { .. });
        let held = type_name
            .strip_prefix("interpolant<")
            .and_then(|rest| rest.split(',').next());
        let element = held.unwrap_or(type_name);
        let numeric = numeric_of(element);
        let interpolated = held.is_some() || pointer;
        let (number, count) = match interpolated {
            true => {
                let count = element.chars().last().and_then(|last| last.to_digit(10)).unwrap_or(1);
                let number = match element.starts_with("half") {
                    true => Number::Half,
                    false => Number::Float,
                };
                (number, count)
            }
            false => lanes_of(self.module, type_index).ok_or("a varying that is not a number or vector")?,
        };
        let interface = self.interface_type(numeric, count);
        let variable = self.builder.global(storage::INPUT, interface, None);
        let flat = description.has("air.flat") || numeric != VaryingNumeric::Float;
        if flat {
            self.builder.decorate(variable, decoration::FLAT, &[]);
        } else if description.has("air.no_perspective") {
            self.builder.decorate(variable, decoration::NO_PERSPECTIVE, &[]);
        }
        if description.has("air.centroid") && !flat {
            self.builder.decorate(variable, decoration::CENTROID, &[]);
        }
        if description.has("air.sample") && !flat {
            self.builder.capability(capability::SAMPLE_RATE_SHADING);
            self.needs.insert(SpirvNeeds::SAMPLE_SHADING);
            self.builder.decorate(variable, decoration::SAMPLE, &[]);
        }
        if self.options.per_primitive.contains(&name) {
            self.builder.capability(capability::MESH_SHADING);
            self.needs.insert(SpirvNeeds::MESH);
            self.builder.decorate(variable, decoration::PER_PRIMITIVE, &[]);
        }
        self.inputs.varyings.push(PendingVarying {
            name,
            variable,
            components: count as u8,
            numeric,
            flat,
        });
        if interpolated {
            self.inputs.interpolants.insert(id, (variable, number, count));
            let kind = self.value_type_of(type_index)?;
            let token = self.zero(kind);
            self.values.insert(id, token);
            return Ok(());
        }
        let loaded = self.builder.value(op::LOAD, interface, &[variable]);
        let value = self.value_of_interface(loaded, type_index)?;
        self.values.insert(id, value);
        Ok(())
    }

    /// The colour in an attachment at this pixel, which a fragment shader reads as a subpass input.
    pub(super) fn attachment_color(&mut self, place: u32, numeric: VaryingNumeric) -> Result<u32, String> {
        if self.kind != Kind::Fragment {
            return Err("a colour read outside a fragment shader".to_string());
        }
        let texel = self.interface_type(numeric, 1);
        let four = self.interface_type(numeric, 4);
        let multisampled = self.options.samples > 1;
        let image = self
            .builder
            .type_image([texel, DIM_SUBPASS, 0, 0, u32::from(multisampled), 2, 0]);
        let variable = self.attachment_variable(place, image);
        self.builder.capability(capability::INPUT_ATTACHMENT);
        self.builder
            .decorate(variable, decoration::INPUT_ATTACHMENT_INDEX, &[place]);
        self.reads_colors |= 1 << place.min(31);
        let loaded = self.builder.value(op::LOAD, image, &[variable]);
        let word = self.builder.type_int(32, true);
        let two = self.builder.type_vector(word, 2);
        let here = self.builder.constant_null(two);
        let mut operands = vec![loaded, here];
        if multisampled {
            let sample = self.word_input(builtin::SAMPLE_ID);
            operands.extend([0x40, sample]);
        }
        Ok(self.builder.value(op::IMAGE_READ, four, &operands))
    }

    /// The variable of a colour place, of the image type the shader first asked of it.
    pub(super) fn attachment_variable(&mut self, place: u32, image: u32) -> u32 {
        if let Some(&variable) = self.inputs.attachments.get(&place) {
            return variable;
        }
        let variable = self.builder.global(storage::UNIFORM_CONSTANT, image, None);
        self.builder
            .decorate(variable, decoration::DESCRIPTOR_SET, &[ATTACHMENT_SET]);
        self.builder.decorate(variable, decoration::BINDING, &[place]);
        self.inputs.attachments.insert(place, variable);
        variable
    }
}
