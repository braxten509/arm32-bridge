//! Object and mesh functions, as `VK_EXT_mesh_shader`'s task and mesh shaders.
//!
//! Used by `entry`, `calls` and `stage_outputs`. Uses `entry_metadata`, `stage_outputs`, `memory`
//! and `translator`. Metal may set counts and corners in any order, while SPIR-V wants the counts
//! first: everything is kept in private variables and written out where the function returns.
//!
//! Main parts, in order: what is kept, `write_object`, `write_mesh`, the builtins AIR calls, and
//! the end of each.

use std::collections::HashMap;

use super::entry_metadata::{read_entry, text_after, EntryMetadata};
use super::opcodes::{builtin, capability, decoration, mode, model, op, storage};
use super::pointers::OFFSET_BITS;
use super::stage_inputs::numeric_of;
use super::translator::Translator;
use super::types::lanes_of;
use super::{SpirvGeometry, SpirvNeeds, VaryingNumeric};
use crate::apple::graphics::metal_shaders::air_metadata::Description;
use crate::apple::graphics::metal_shaders::glsl_shapes::identifier;

/// AIR's address space for the data an object function hands to mesh functions.
pub(super) const PAYLOAD_SPACE: u32 = 6;
/// Most corners and primitives one mesh can declare.
const MOST_VERTICES: i64 = 256;
const MOST_PRIMITIVES: i64 = 512;

/// One per-corner or per-primitive output: the array kept while the function runs.
#[derive(Clone, Copy)]
struct Stream {
    kept: u32,
    shown: u32,
    element: u32,
    length: u32,
    numeric: VaryingNumeric,
    components: u32,
}

/// Which stream a setter writes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Position,
    PointSize,
    VertexData(i64),
    PrimitiveData(i64),
    Layer,
    Viewport,
    Culled,
    PrimitiveId,
}

/// What a mesh function keeps.
#[derive(Default)]
pub(super) struct Mesh {
    streams: HashMap<Slot, Stream>,
    /// The corners of every primitive, `corners` to each.
    indices: u32,
    shown_indices: u32,
    corners: u32,
    count: u32,
    vertices: u32,
    primitives: u32,
}

/// How the entry function ends, when not by a plain return.
#[derive(Default)]
pub(super) enum Ending {
    #[default]
    Return,
    /// A task shader starts its mesh shaders: the counts' variable and the payload's.
    Tasks {
        counts: u32,
        payload: Option<u32>,
    },
    Mesh(Box<Mesh>),
}

impl Translator<'_> {
    /// An argument of an object or mesh function that is no resource and no built-in number.
    pub(super) fn bind_stage_argument(
        &mut self,
        id: usize,
        type_index: usize,
        description: &Description<'_>,
    ) -> Result<bool, String> {
        if description.has("air.payload") {
            let bytes = description
                .integer_after("air.arg_type_size")
                .ok_or("a payload without a size")?;
            let region = self.add_region(PAYLOAD_SPACE, bytes.div_ceil(4))?;
            self.pointers.set_origin(id, region);
            let address = self.builder.constant_u32(u32::from(region) << OFFSET_BITS);
            self.values.insert(id, address);
            let variable = self
                .pointers
                .regions
                .get(usize::from(region))
                .map(|region| region.variable);
            if let Ending::Tasks { payload, .. } = &mut self.ending {
                *payload = variable;
            }
            return Ok(true);
        }
        if description.has("air.mesh_grid_properties") || description.has("air.mesh") {
            let kind = self.value_type_of(type_index)?;
            let token = self.zero(kind);
            self.values.insert(id, token);
            return Ok(true);
        }
        Ok(false)
    }

    fn begin_mesh_kind(&mut self) {
        self.builder.capability(capability::MESH_SHADING);
        self.needs.insert(SpirvNeeds::MESH);
    }

    pub(super) fn write_object(&mut self) -> Result<(), String> {
        self.begin_mesh_kind();
        let main = self.main;
        let word = self.builder.type_u32();
        let three = self.builder.type_vector(word, 3);
        let none = self.builder.constant_null(three);
        let counts = self.builder.global(storage::PRIVATE, three, Some(none));
        self.ending = Ending::Tasks { counts, payload: None };
        let metadata = read_entry(self.module, self.function, self.kind)?;
        self.bind_arguments(&metadata)?;
        self.group_size_constant();
        self.write_body()?;
        self.builder.end_function();
        let globals = self.builder.globals().to_vec();
        self.builder.entry_point(model::TASK, main, &globals);
        self.geometry = Some(SpirvGeometry::Object);
        Ok(())
    }

    pub(super) fn write_mesh(&mut self) -> Result<(), String> {
        self.begin_mesh_kind();
        let main = self.main;
        let metadata = read_entry(self.module, self.function, self.kind)?;
        let mesh = self.declare_mesh(main, &metadata)?;
        self.ending = Ending::Mesh(Box::new(mesh));
        self.bind_arguments(&metadata)?;
        self.group_size_constant();
        self.write_body()?;
        self.builder.end_function();
        let globals = self.builder.globals().to_vec();
        self.builder.entry_point(model::MESH, main, &globals);
        self.geometry = Some(SpirvGeometry::Mesh);
        Ok(())
    }

    /// The output arrays the mesh argument's description asks for.
    fn declare_mesh(&mut self, main: u32, metadata: &EntryMetadata<'_>) -> Result<Mesh, String> {
        let module = self.module;
        let info = metadata
            .inputs
            .iter()
            .flatten()
            .find_map(|&items| {
                let description = Description { module, items };
                let at = description.position_of("air.mesh")?;
                let node = description.node_at(at + 1)?;
                module.metadata_tuple(node)
            })
            .ok_or("a mesh function without a mesh argument")?;
        let info = Description { module, items: info };
        let vertices = info.integer_at(3).unwrap_or(0).clamp(1, MOST_VERTICES) as u32;
        let primitives = info.integer_at(4).unwrap_or(0).clamp(1, MOST_PRIMITIVES) as u32;
        let (corners, topology, indices_name) = match info.string_at(5) {
            Some("air.point") => (1, mode::OUTPUT_POINTS, builtin::PRIMITIVE_POINT_INDICES),
            Some("air.line") => (2, mode::OUTPUT_LINES, builtin::PRIMITIVE_LINE_INDICES),
            _ => (3, mode::OUTPUT_TRIANGLES, builtin::PRIMITIVE_TRIANGLE_INDICES),
        };
        self.builder.execution_mode(main, mode::OUTPUT_VERTICES, &[vertices]);
        self.builder
            .execution_mode(main, mode::OUTPUT_PRIMITIVES, &[primitives]);
        self.builder.execution_mode(main, topology, &[]);
        let word = self.builder.type_u32();
        let index_count = primitives * corners;
        let kept_type = self.builder.type_array(word, index_count);
        let none = self.builder.constant_null(kept_type);
        let indices = self.builder.global(storage::PRIVATE, kept_type, Some(none));
        let corner_type = match corners {
            1 => word,
            _ => self.builder.type_vector(word, corners),
        };
        let shown_type = self.builder.type_array(corner_type, primitives);
        let shown_indices = self.builder.global(storage::OUTPUT, shown_type, None);
        self.builder
            .decorate(shown_indices, decoration::BUILT_IN, &[indices_name]);
        let zero = self.builder.constant_u32(0);
        let count = self.builder.global(storage::PRIVATE, word, Some(zero));
        let mut mesh = Mesh {
            streams: HashMap::new(),
            indices,
            shown_indices,
            corners,
            count,
            vertices,
            primitives,
        };
        for (list, per_primitive) in [(1, false), (2, true)] {
            let listed = info
                .node_at(list)
                .and_then(|node| module.metadata_tuple(node))
                .unwrap_or_default();
            for &node in listed.iter().flatten() {
                let items = module.metadata_tuple(node).unwrap_or_default();
                let description = Description { module, items };
                let length = if per_primitive { primitives } else { vertices };
                self.declare_stream(&mut mesh, &description, per_primitive, length)?;
            }
        }
        Ok(mesh)
    }

    fn declare_stream(
        &mut self,
        mesh: &mut Mesh,
        description: &Description<'_>,
        per_primitive: bool,
        length: u32,
    ) -> Result<(), String> {
        let type_name = text_after(description, "air.arg_type_name").unwrap_or_default();
        let numeric = numeric_of(type_name);
        let components = type_name.chars().last().and_then(|last| last.to_digit(10)).unwrap_or(1);
        let index = description.integer_at(1).unwrap_or(0);
        let key = |role: &str| {
            let at = description.position_of(role)?;
            description.string_at(at + 2)
        };
        let (slot, numeric, components, built_in, user) = if description.has("air.position") {
            (Slot::Position, VaryingNumeric::Float, 4, Some(builtin::POSITION), None)
        } else if description.has("air.point_size") {
            (
                Slot::PointSize,
                VaryingNumeric::Float,
                1,
                Some(builtin::POINT_SIZE),
                None,
            )
        } else if description.has("air.render_target_array_index") {
            (Slot::Layer, VaryingNumeric::Unsigned, 1, Some(builtin::LAYER), None)
        } else if description.has("air.viewport_array_index") {
            (
                Slot::Viewport,
                VaryingNumeric::Unsigned,
                1,
                Some(builtin::VIEWPORT_INDEX),
                None,
            )
        } else if description.has("air.primitive_culled") {
            (
                Slot::Culled,
                VaryingNumeric::Unsigned,
                0,
                Some(builtin::CULL_PRIMITIVE),
                None,
            )
        } else if description.has("air.primitive_id") {
            (
                Slot::PrimitiveId,
                VaryingNumeric::Unsigned,
                1,
                Some(builtin::PRIMITIVE_ID),
                None,
            )
        } else if description.has("air.mesh_vertex_data") {
            (
                Slot::VertexData(index),
                numeric,
                components,
                None,
                key("air.mesh_vertex_data"),
            )
        } else if description.has("air.mesh_primitive_data") {
            (
                Slot::PrimitiveData(index),
                numeric,
                components,
                None,
                key("air.mesh_primitive_data"),
            )
        } else {
            return Err(format!("a mesh output of type '{type_name}' is not supported"));
        };
        // Components zero stands for a yes-or-no value.
        let element = match components {
            0 => self.builder.type_bool(),
            _ => self.interface_type(numeric, components),
        };
        let array = self.builder.type_array(element, length);
        let none = self.builder.constant_null(array);
        let kept = self.builder.global(storage::PRIVATE, array, Some(none));
        let shown = self.builder.global(storage::OUTPUT, array, None);
        if let Some(which) = built_in {
            self.builder.decorate(shown, decoration::BUILT_IN, &[which]);
        }
        if per_primitive {
            self.builder.decorate(shown, decoration::PER_PRIMITIVE, &[]);
        }
        if matches!(slot, Slot::Layer | Slot::Viewport) {
            let wanted = if slot == Slot::Layer {
                capability::SHADER_LAYER
            } else {
                capability::SHADER_VIEWPORT_INDEX
            };
            self.layer_capability(wanted);
        }
        if built_in.is_none() {
            let name = user.unwrap_or_else(|| super::entry_metadata::argument_name(description));
            let flat = per_primitive || description.has("air.flat") || numeric != VaryingNumeric::Float;
            self.add_varying(identifier(&format!("v_{name}")), shown, components as u8, numeric, flat);
        }
        mesh.streams.insert(
            slot,
            Stream {
                kept,
                shown,
                element,
                length,
                numeric,
                components,
            },
        );
        Ok(())
    }

    /// The setters AIR calls on a mesh and on the grid of mesh groups.
    pub(super) fn mesh_builtin(
        &mut self,
        _result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let head = name.split('.').next().unwrap_or(name);
        let argument = |index: usize| -> Result<usize, String> {
            arguments
                .get(index)
                .copied()
                .ok_or_else(|| format!("'air.{name}' has too few arguments"))
        };
        if head.starts_with("set_threadgroups_per_grid") {
            let value = self.value(argument(1)?)?;
            let Ending::Tasks { counts, .. } = self.ending else {
                return Err("mesh groups are started outside an object function".to_string());
            };
            self.builder.effect(op::STORE, &[counts, value]);
            return Ok(());
        }
        let Ending::Mesh(mesh) = &self.ending else {
            return Err(format!("'air.{name}' outside a mesh function"));
        };
        let (indices, count) = (mesh.indices, mesh.count);
        let (index_count, primitives) = (mesh.primitives * mesh.corners, mesh.primitives);
        match head {
            "set_primitive_count_mesh" => {
                let value = self.index_value(argument(1)?)?;
                let limit = self.builder.constant_u32(primitives);
                let word = self.builder.type_u32();
                let held = self
                    .builder
                    .glsl(super::opcodes::glsl::UNSIGNED_MIN, word, &[value, limit]);
                self.builder.effect(op::STORE, &[count, held]);
                Ok(())
            }
            "set_index_mesh" => {
                let place = self.index_value(argument(1)?)?;
                let value = self.index_value(argument(2)?)?;
                self.store_element(indices, index_count, place, value);
                Ok(())
            }
            _ => {
                let (slot, at, value) = match head {
                    "set_position_mesh" => (Slot::Position, 1, 2),
                    "set_point_size_mesh" => (Slot::PointSize, 1, 2),
                    "set_render_target_array_index_mesh" => (Slot::Layer, 1, 2),
                    "set_viewport_array_index_mesh" => (Slot::Viewport, 1, 2),
                    "set_primitive_culled_mesh" => (Slot::Culled, 1, 2),
                    "set_primitive_id_mesh" => (Slot::PrimitiveId, 1, 2),
                    "set_vertex_data_mesh" | "set_primitive_data_mesh" => {
                        let index = self
                            .constant_integer(argument(1)?)
                            .ok_or("a mesh output chosen as it runs")?;
                        let slot = match head {
                            "set_vertex_data_mesh" => Slot::VertexData(index),
                            _ => Slot::PrimitiveData(index),
                        };
                        (slot, 2, 3)
                    }
                    _ => return Err(format!("'air.{name}' is not supported")),
                };
                self.set_stream(slot, argument(at)?, argument(value)?)
            }
        }
    }

    /// `array[place] = value`, when `place` is inside the array.
    fn store_element(&mut self, variable: u32, length: u32, place: u32, value: u32) {
        let element = self.builder.type_of(value);
        let pointer = self.builder.type_pointer(storage::PRIVATE, element);
        let limit = self.builder.constant_u32(length - 1);
        let word = self.builder.type_u32();
        let held = self
            .builder
            .glsl(super::opcodes::glsl::UNSIGNED_MIN, word, &[place, limit]);
        let to = self.builder.value(op::ACCESS_CHAIN, pointer, &[variable, held]);
        self.builder.effect(op::STORE, &[to, value]);
    }

    fn set_stream(&mut self, slot: Slot, place: usize, value: usize) -> Result<(), String> {
        let Ending::Mesh(mesh) = &self.ending else {
            return Ok(());
        };
        // A value the mesh type does not declare goes nowhere.
        let Some(&stream) = mesh.streams.get(&slot) else {
            return Ok(());
        };
        let place = self.index_value(place)?;
        let type_index = self.air_type(value)?;
        let (number, lanes) = lanes_of(self.module, type_index).ok_or("a mesh output of odd type")?;
        let value = self.value(value)?;
        let value = match stream.components {
            0 => value,
            count => self.as_interface(value, number, lanes, stream.numeric, count),
        };
        debug_assert_eq!(self.builder.type_of(value), stream.element);
        self.store_element(stream.kept, stream.length, place, value);
        Ok(())
    }

    /// Ends the block the way this kind of entry point ends; `false` for a plain return.
    pub(super) fn end_stage(&mut self) -> Result<bool, String> {
        match std::mem::take(&mut self.ending) {
            Ending::Return => Ok(false),
            Ending::Tasks { counts, payload } => {
                let word = self.builder.type_u32();
                let three = self.builder.type_vector(word, 3);
                let all = self.builder.value(op::LOAD, three, &[counts]);
                let mut operands: Vec<u32> = (0..3).map(|lane| self.extract(word, all, lane)).collect();
                operands.extend(payload);
                self.builder.terminate(op::EMIT_MESH_TASKS, &operands);
                self.ending = Ending::Tasks { counts, payload };
                Ok(true)
            }
            Ending::Mesh(mesh) => {
                self.show_mesh(&mesh)?;
                self.builder.terminate(op::RETURN, &[]);
                self.ending = Ending::Mesh(mesh);
                Ok(true)
            }
        }
    }

    /// Says how much the mesh holds and copies what was kept into the outputs.
    fn show_mesh(&mut self, mesh: &Mesh) -> Result<(), String> {
        let word = self.builder.type_u32();
        let boolean = self.builder.type_bool();
        let count = self.builder.value(op::LOAD, word, &[mesh.count]);
        let zero = self.builder.constant_u32(0);
        let vertices = self.builder.constant_u32(mesh.vertices);
        let empty = self.builder.value(op::INTEGER_EQUAL, boolean, &[count, zero]);
        let vertex_count = self.builder.value(op::SELECT, word, &[empty, zero, vertices]);
        self.builder.effect(op::SET_MESH_OUTPUTS, &[vertex_count, count]);
        let mut streams: Vec<Stream> = mesh.streams.values().copied().collect();
        streams.sort_by_key(|stream| stream.kept);
        for stream in streams {
            let whole = self.builder.type_array(stream.element, stream.length);
            let value = self.builder.value(op::LOAD, whole, &[stream.kept]);
            self.builder.effect(op::STORE, &[stream.shown, value]);
        }
        let corner_type = match mesh.corners {
            1 => word,
            corners => self.builder.type_vector(word, corners),
        };
        let kept_type = self.builder.type_array(word, mesh.primitives * mesh.corners);
        let kept = self.builder.value(op::LOAD, kept_type, &[mesh.indices]);
        let shown: Vec<u32> = (0..mesh.primitives)
            .map(|primitive| {
                let corners: Vec<u32> = (0..mesh.corners)
                    .map(|corner| self.extract(word, kept, primitive * mesh.corners + corner))
                    .collect();
                match corners.len() {
                    1 => corners[0],
                    _ => self.construct(corner_type, &corners),
                }
            })
            .collect();
        let shown_type = self.builder.type_array(corner_type, mesh.primitives);
        let value = self.construct(shown_type, &shown);
        self.builder.effect(op::STORE, &[mesh.shown_indices, value]);
        Ok(())
    }
}
