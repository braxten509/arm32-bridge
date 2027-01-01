//! The arguments that are resources, found through the root table, and what reflection says of them.
//!
//! Used by `entry`, `textures`, `memory`, `stage_inputs` and others that read the root table.
//! Uses `root_table`, `entry_metadata`, `pointers`, `textures` and `reflection`. A buffer is its
//! 64-bit address; a texture or sampler is its place in the big set, plus one so that zero is nil.
//!
//! Main parts, in order: `RootField` and the root table's block, `bind_resource` with each kind of
//! resource, and the reflection of each.

use super::described_buffers::describe_buffer;
use super::entry_metadata::{argument_name, text_after};
use super::memory::Place;
use super::opcodes::{decoration, op, storage};
use super::root_table as root;
use super::textures::access_of;
use super::translator::Translator;
use super::types::{Number, GROUP_SPACE, THREAD_SPACE};
use super::ResourceBinding;
use crate::apple::graphics::metal_shaders::air_metadata::{parse_texture, Description};
use crate::apple::graphics::metal_shaders::air_values::Emitter;
use crate::apple::graphics::metal_shaders::argument_layouts::{read_layout, ArgumentLayout};
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;
use crate::apple::graphics::metal_shaders::glsl_shapes::{identifier, Shape};
use crate::apple::graphics::metal_shaders::reflection::{
    reflect_buffer, reflect_sampler, reflect_texture, ReflectedArgument,
};
use crate::apple::graphics::metal_shaders::{ResourceKind, SamplerChoice, ShaderStage};

/// The set and binding of the root table.
const ROOT_SET: u32 = 0;
const ROOT_BINDING: u32 = 0;
/// Longest array of resources one argument can be.
const MOST_IN_ARRAY: u32 = 128;

/// A part of the root table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RootField {
    Buffers,
    FirstVertex,
    FirstInstance,
    Textures,
    Samplers,
    Grid,
    Group,
    Groups,
    TargetLayer,
    TargetViewport,
    SampleCount,
    SamplePositions,
    FixedSamplers,
    TessellationFactors,
    TessellationScale,
    TessellationStride,
    ImageblockAddress,
    ImageblockRow,
    ImageblockStride,
}

/// The members every table has, then those of a patch's table, then those of tile memory.
const COMMON_MEMBERS: usize = 13;
const PATCH_MEMBERS: usize = 16;

/// The order of the block's members, which `RootField` numbers.
const MEMBERS: [(RootField, u32); 19] = [
    (RootField::Buffers, root::BUFFERS_AT),
    (RootField::FirstVertex, root::FIRST_VERTEX_AT),
    (RootField::FirstInstance, root::FIRST_INSTANCE_AT),
    (RootField::Textures, root::TEXTURES_AT),
    (RootField::Samplers, root::SAMPLERS_AT),
    (RootField::Grid, root::GRID_AT),
    (RootField::Group, root::GROUP_AT),
    (RootField::Groups, root::GROUPS_AT),
    (RootField::TargetLayer, root::TARGET_LAYER_AT),
    (RootField::TargetViewport, root::TARGET_VIEWPORT_AT),
    (RootField::SampleCount, root::SAMPLE_COUNT_AT),
    (RootField::SamplePositions, root::SAMPLE_POSITIONS_AT),
    (RootField::FixedSamplers, root::FIXED_SAMPLERS_AT),
    (RootField::TessellationFactors, root::TESSELLATION_FACTORS_AT),
    (RootField::TessellationScale, root::TESSELLATION_SCALE_AT),
    (RootField::TessellationStride, root::TESSELLATION_INSTANCE_STRIDE_AT),
    (RootField::ImageblockAddress, root::IMAGEBLOCK_AT),
    (RootField::ImageblockRow, root::IMAGEBLOCK_ROW_AT),
    (RootField::ImageblockStride, root::IMAGEBLOCK_STRIDE_AT),
];

/// What the arguments of the entry point came to.
#[derive(Default)]
pub(super) struct Arguments {
    /// The root table's variable, once something reads it.
    root: Option<u32>,
    pub reflected: Vec<ReflectedArgument>,
    pub bindings: Vec<ResourceBinding>,
    pub layouts: Vec<(u32, ArgumentLayout)>,
    pub shared_buffers: Vec<u32>,
}

impl Translator<'_> {
    fn member_type(&mut self, field: RootField) -> u32 {
        let word = self.builder.type_u32();
        let array = |translator: &mut Self, element: u32, count: u32, stride: u32| {
            let length = translator.builder.constant_u32(count);
            let array = translator.builder.unique_array(element, length);
            translator.builder.decorate(array, decoration::ARRAY_STRIDE, &[stride]);
            array
        };
        match field {
            RootField::Buffers => {
                let long = self.builder.type_int(64, false);
                array(self, long, root::BUFFER_SLOTS, 8)
            }
            RootField::Textures => array(self, word, root::TEXTURE_SLOTS, 4),
            RootField::Samplers => array(self, word, root::SAMPLER_SLOTS, 4),
            RootField::FixedSamplers => array(self, word, root::FIXED_SAMPLER_SLOTS, 4),
            RootField::SamplePositions => {
                let float = self.builder.type_f32();
                let pair = self.builder.type_vector(float, 2);
                array(self, pair, root::SAMPLE_POSITION_SLOTS, 8)
            }
            RootField::Grid | RootField::Group | RootField::Groups => self.builder.type_vector(word, 3),
            RootField::FirstVertex => self.builder.type_int(32, true),
            RootField::TessellationFactors | RootField::ImageblockAddress => self.builder.type_int(64, false),
            RootField::TessellationScale => self.builder.type_f32(),
            _ => word,
        }
    }

    fn root_variable(&mut self) -> u32 {
        if let Some(variable) = self.arguments.root {
            return variable;
        }
        let declared = self.declared_members();
        let members: Vec<u32> = declared.iter().map(|&(field, _)| self.member_type(field)).collect();
        let block = self.builder.unique_struct(&members);
        self.builder.decorate(block, decoration::BLOCK, &[]);
        for (number, &(_, offset)) in declared.iter().enumerate() {
            self.builder
                .member_decorate(block, number as u32, decoration::OFFSET, &[offset]);
        }
        let variable = self.builder.global(storage::UNIFORM, block, None);
        self.builder.decorate(variable, decoration::DESCRIPTOR_SET, &[ROOT_SET]);
        self.builder.decorate(variable, decoration::BINDING, &[ROOT_BINDING]);
        self.arguments.root = Some(variable);
        variable
    }

    /// The members this shader's table is long enough to have.
    fn declared_members(&self) -> Vec<(RootField, u32)> {
        let mut declared = MEMBERS[..COMMON_MEMBERS].to_vec();
        if self.kind == super::translator::Kind::PostTessellation {
            declared.extend(&MEMBERS[COMMON_MEMBERS..PATCH_MEMBERS]);
        }
        let mut functions = self.module.functions.iter();
        if functions.any(|function| function.name == "air.imageblock_data") {
            declared.extend(&MEMBERS[PATCH_MEMBERS..]);
        }
        declared
    }

    /// Which member of the block holds `field`.
    fn member_number(&self, field: RootField) -> usize {
        let declared = self.declared_members();
        declared.iter().position(|&(known, _)| known == field).unwrap_or(0)
    }

    fn load_root(&mut self, field: RootField, index: Option<u32>) -> u32 {
        let variable = self.root_variable();
        let number = self.member_number(field);
        let number = self.builder.constant_u32(number as u32);
        let mut kind = self.member_type_known(field);
        let mut operands = vec![variable, number];
        if let Some(index) = index {
            let (_, shape) = self.builder.shape_of(kind);
            kind = shape.first().copied().unwrap_or(kind);
            operands.push(index);
        }
        let pointer = self.builder.type_pointer(storage::UNIFORM, kind);
        let pointer = self.builder.value(op::ACCESS_CHAIN, pointer, &operands);
        self.builder.value(op::LOAD, kind, &[pointer])
    }

    /// The type of a member as the block was declared with it.
    fn member_type_known(&mut self, field: RootField) -> u32 {
        let variable = self.root_variable();
        let number = self.member_number(field);
        let (_, pointer) = self.builder.shape_of(self.builder.type_of(variable));
        let block = pointer.get(1).copied().unwrap_or(0);
        let (_, members) = self.builder.shape_of(block);
        members.get(number).copied().unwrap_or(0)
    }

    /// A member of the root table that is one value.
    pub(super) fn root_value(&mut self, field: RootField) -> u32 {
        self.load_root(field, None)
    }

    /// One element of a member of the root table that is an array.
    pub(super) fn root_element(&mut self, field: RootField, index: u32) -> u32 {
        self.load_root(field, Some(index))
    }

    /// The handle of the texture or sampler the root table has at `slot`.
    fn root_handle(&mut self, field: RootField, slot: u32) -> u32 {
        let index = self.builder.constant_u32(slot);
        let place = self.root_element(field, index);
        let long = self.builder.type_int(64, false);
        let wide = self.builder.value(op::UNSIGNED_CONVERT, long, &[place]);
        let one = self.builder.constant_u64(1);
        self.builder.value(op::INTEGER_ADD, long, &[wide, one])
    }

    fn buffer_address(&mut self, slot: u32) -> Result<u32, String> {
        if slot >= root::BUFFER_SLOTS {
            return Err(format!("buffer {slot} is out of range"));
        }
        let index = self.builder.constant_u32(slot);
        Ok(self.root_element(RootField::Buffers, index))
    }

    /// Gives a resource argument its value; `false` when the argument is something else.
    pub(super) fn bind_resource(
        &mut self,
        id: usize,
        type_index: usize,
        description: &Description<'_>,
    ) -> Result<bool, String> {
        const BUFFERS: [&str; 4] = [
            "air.buffer",
            "air.indirect_buffer",
            "air.indirect_constant",
            "air.indirect_argument",
        ];
        const TABLES: [&str; 4] = [
            "air.instance_acceleration_structure",
            "air.primitive_acceleration_structure",
            "air.intersection_function_table",
            "air.visible_function_table",
        ];
        let Some(slot) = description.integer_after("air.location_index") else {
            return Ok(false);
        };
        let count = description
            .position_of("air.location_index")
            .and_then(|at| description.integer_at(at + 2))
            .unwrap_or(1)
            .clamp(1, i64::from(MOST_IN_ARRAY)) as u32;
        let is_texture = description.has("air.texture");
        let is_sampler = description.has("air.sampler");
        let is_buffer = BUFFERS.iter().any(|&kind| description.has(kind));
        let is_table = TABLES.iter().any(|&kind| description.has(kind));
        if !(is_texture || is_sampler || is_buffer || is_table) || description.has("air.vertex_input") {
            return Ok(false);
        }
        let space = match self.module.type_at(type_index) {
            AirType::Pointer { address_space, .. } => Some(*address_space),
            _ => None,
        };
        // Arrays of resources are passed as a pointer into thread memory that lists them.
        if space == Some(THREAD_SPACE) && (is_texture || is_sampler || is_buffer) {
            self.bind_array(id, slot, count, is_texture, is_sampler, description)?;
        } else if is_texture {
            self.reflect_one_texture(slot, 1, description)?;
            if slot >= root::TEXTURE_SLOTS {
                return Err(format!("texture {slot} is out of range"));
            }
            let value = self.root_handle(RootField::Textures, slot);
            self.values.insert(id, value);
        } else if is_sampler {
            self.reflect_one_sampler(slot, 1, description);
            if slot >= root::SAMPLER_SLOTS {
                return Err(format!("sampler {slot} is out of range"));
            }
            let value = self.root_handle(RootField::Samplers, slot);
            self.values.insert(id, value);
        } else if space == Some(GROUP_SPACE) {
            let region = if let Some(bytes) = description.integer_after("air.buffer_size") {
                // Fixed-size threadgroup references carry their byte size in `air.buffer_size`.
                let words = bytes.div_ceil(4).max(1);
                self.add_region(GROUP_SPACE, words)?
            } else {
                // Runtime-sized threadgroup pointers are sized per dispatch via specialization constants.
                let length = self.builder.specialization(3 + slot, 1);
                if !self.arguments.shared_buffers.contains(&slot) {
                    self.arguments.shared_buffers.push(slot);
                }
                self.add_region_of_length(GROUP_SPACE, length)?
            };
            self.pointers.set_origin(id, region);
            let value = self
                .builder
                .constant_u32(u32::from(region) << super::pointers::OFFSET_BITS);
            self.values.insert(id, value);
            self.reflect_one_buffer(slot, type_index, true, description);
        } else {
            let mut value = self.buffer_address(slot)?;
            let wanted = self.value_type_of(type_index)?;
            if self.builder.type_of(value) != wanted {
                value = match self.builder.shape_of(wanted).0 {
                    op::TYPE_INT => self.resized(value, self.builder.width_of(wanted)),
                    _ => return Err("a buffer argument of odd type".to_string()),
                };
            }
            self.values.insert(id, value);
            if is_buffer {
                self.reflect_one_buffer(slot, type_index, false, description);
            }
        }
        Ok(true)
    }

    /// An array argument: a local list of the root table's handles or addresses.
    fn bind_array(
        &mut self,
        id: usize,
        slot: u32,
        count: u32,
        is_texture: bool,
        is_sampler: bool,
        description: &Description<'_>,
    ) -> Result<(), String> {
        let region = self.add_region(THREAD_SPACE, count * 2)?;
        let variable = self
            .pointers
            .regions
            .get(usize::from(region))
            .map(|region| region.variable)
            .ok_or("a region that is not there")?;
        let (field, slots) = match (is_texture, is_sampler) {
            (true, _) => (RootField::Textures, root::TEXTURE_SLOTS),
            (_, true) => (RootField::Samplers, root::SAMPLER_SLOTS),
            _ => (RootField::Buffers, root::BUFFER_SLOTS),
        };
        if slot.saturating_add(count) > slots {
            return Err("an array of resources goes past the last place".to_string());
        }
        for element in 0..count {
            let value = if is_texture || is_sampler {
                self.root_handle(field, slot + element)
            } else {
                self.buffer_address(slot + element)?
            };
            let offset = self.builder.constant_u32(element * 8);
            let place = Place::Words {
                variable,
                offset,
                class: storage::PRIVATE,
            };
            self.store_number(place, Number::Whole(64), value, false)?;
        }
        self.pointers.set_origin(id, region);
        let address = self
            .builder
            .constant_u32(u32::from(region) << super::pointers::OFFSET_BITS);
        self.values.insert(id, address);
        if is_texture {
            let type_name = element_of(text_after(description, "air.arg_type_name").unwrap_or_default());
            self.textures.array_access.insert(id, access_of(type_name));
            self.reflect_one_texture(slot, count, description)?;
        } else if is_sampler {
            self.reflect_one_sampler(slot, count, description);
        }
        Ok(())
    }

    fn reflect_one_texture(&mut self, slot: u32, count: u32, description: &Description<'_>) -> Result<(), String> {
        let type_name = text_after(description, "air.arg_type_name").unwrap_or_default();
        let name = identifier(argument_name(description));
        // An array is reflected as its element, `count` times.
        let Ok(shape) = parse_texture(element_of(type_name)) else {
            return Ok(());
        };
        self.arguments
            .reflected
            .push(reflect_texture(name.clone(), slot, &shape, count as usize));
        for place in slot..slot + count {
            self.add_binding(name.clone(), shape.kind.clone(), place, SamplerChoice::Unsampled);
        }
        Ok(())
    }

    fn reflect_one_sampler(&mut self, slot: u32, count: u32, description: &Description<'_>) {
        let name = identifier(argument_name(description));
        self.arguments
            .reflected
            .push(reflect_sampler(name.clone(), slot, count as usize));
        for place in slot..slot + count {
            self.add_binding(name.clone(), ResourceKind::Sampler, place, SamplerChoice::Slot(place));
        }
    }

    fn add_binding(&mut self, name: String, kind: ResourceKind, metal_index: u32, sampler: SamplerChoice) {
        let gl_binding = self.arguments.bindings.len() as u32;
        self.arguments.bindings.push(ResourceBinding {
            name,
            kind,
            metal_index,
            gl_binding,
            byte_size: None,
            sampler,
            compares: false,
        });
    }

    fn reflect_one_buffer(&mut self, slot: u32, type_index: usize, shared: bool, description: &Description<'_>) {
        let name = argument_name(description).to_string();
        let writable = description.has("air.read_write") || description.has("air.write_only");
        // Older libraries say what a pointer points at, which reflection lists member by member.
        let shape: Option<Shape> = match self.module.type_at(type_index) {
            AirType::Pointer {
                pointee: Some(pointee), ..
            } => {
                let stage = match self.kind {
                    super::translator::Kind::Vertex | super::translator::Kind::PostTessellation => ShaderStage::Vertex,
                    super::translator::Kind::Fragment => ShaderStage::Fragment,
                    _ => ShaderStage::Compute,
                };
                Emitter::new(self.module, self.function, stage, self.constants)
                    .shape(*pointee)
                    .ok()
            }
            _ => None,
        };
        let mut reflected = reflect_buffer(
            name.clone(),
            slot,
            shared,
            writable,
            shape.as_ref(),
            description.integer_after("air.arg_type_size"),
            description.integer_after("air.arg_type_align_size"),
        );
        describe_buffer(self.module, description, &mut reflected);
        self.arguments.reflected.push(reflected);
        if let Some(layout) = read_layout(description) {
            self.arguments.layouts.push((slot, layout));
        }
        if !shared {
            self.add_binding(name, ResourceKind::Buffer, slot, SamplerChoice::Unsampled);
        }
    }
}

/// The element of an `array<…, n>` type name, or the name itself.
fn element_of(type_name: &str) -> &str {
    type_name
        .strip_prefix("array<")
        .and_then(|rest| rest.rsplit_once(','))
        .map_or(type_name, |(element, _)| element.trim())
}
