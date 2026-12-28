//! Textures and samplers: their SPIR-V types, the big descriptor set and the handles that name them.
//!
//! Used by `sampling`, `texture_access`, `arguments` and `pointers`. A handle is the 64-bit
//! number a texture or sampler pointer holds: its place in set 1 plus one, 0 for nil. Uses
//! `module_builder` and `bitcode_model`.
//!
//! Main parts, in order: `Shape` of an image, `Textures` state, fixed samplers, descriptor
//! arrays and loading an image or sampler from its handle.

use std::collections::{HashMap, HashSet};

use super::opcodes::{capability, decoration, op, storage};
use super::root_table::PLAIN_SAMPLERS_FROM;
use super::translator::Translator;
use super::SpirvNeeds;
use crate::apple::graphics::metal_shaders::bitcode_model::{AirConstant, AirGlobalValue, AirInstruction, AirModule};
use crate::apple::graphics::metal_shaders::{SamplerChoice, FIXED_SAMPLER_COUNTS_PIXELS};

pub(super) const BIG_SET: u32 = 1;
const SAMPLED_BINDING: u32 = 0;
const STORAGE_BINDING: u32 = 1;
const SAMPLER_BINDING: u32 = 2;
const UNIFORM_TEXEL_BINDING: u32 = 3;
const STORAGE_TEXEL_BINDING: u32 = 4;

pub(super) const DIM_ONE: u32 = 0;
pub(super) const DIM_TWO: u32 = 1;
pub(super) const DIM_THREE: u32 = 2;
pub(super) const DIM_CUBE: u32 = 3;
pub(super) const DIM_BUFFER: u32 = 5;

pub(super) const FORMAT_UNKNOWN: u32 = 0;
pub(super) const FORMAT_SIGNED_32: u32 = 24;
pub(super) const FORMAT_UNSIGNED_32: u32 = 33;
pub(super) const FORMAT_UNSIGNED_64: u32 = 40;

/// What the numbers of a texture's pixels are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Component {
    Float,
    Signed,
    Unsigned,
    Unsigned64,
}

/// What an image type is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    pub dimension: u32,
    pub depth: bool,
    pub arrayed: bool,
    pub multisampled: bool,
    pub component: Component,
}

impl Shape {
    /// The shape a builtin's name says, as in `sample_compare_depth_2d_array_grad`.
    pub fn of_name(name: &str, component: Component) -> Self {
        let dimension = if name.contains("texture_buffer") {
            DIM_BUFFER
        } else if name.contains("_cube") {
            DIM_CUBE
        } else if name.contains("_3d") {
            DIM_THREE
        } else if name.contains("_1d") {
            DIM_ONE
        } else {
            DIM_TWO
        };
        Self {
            dimension,
            depth: name.contains("depth_"),
            arrayed: name.contains("_array"),
            multisampled: name.split(['_', '.']).any(|part| part == "ms"),
            component,
        }
    }

    /// Lanes of a coordinate inside one layer.
    pub fn place_lanes(&self) -> u32 {
        match self.dimension {
            DIM_ONE | DIM_BUFFER => 1,
            DIM_THREE | DIM_CUBE => 3,
            _ => 2,
        }
    }
}

/// How a shader may use a texture, as its declaration says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    Sample,
    Read,
    Write,
    ReadWrite,
}

/// The access a Metal type name asks for.
pub(super) fn access_of(type_name: &str) -> Access {
    if type_name.contains("read_write") {
        Access::ReadWrite
    } else if type_name.contains("::write") || type_name.ends_with("write>") {
        Access::Write
    } else if type_name.contains("sample") {
        Access::Sample
    } else {
        Access::Read
    }
}

/// What the translator knows of the textures and samplers of one module.
#[derive(Default)]
pub(super) struct Textures {
    /// Declared access by AIR value id of a handle.
    pub access: HashMap<usize, Access>,
    /// Handles that are the same for every thread, as the arguments are.
    pub uniform: HashSet<usize>,
    /// Globals that are samplers written in the shader, by value id: their number.
    pub fixed_sampler_of: HashMap<usize, u32>,
    pub fixed_samplers: Vec<u64>,
    /// Arguments that are arrays of textures, and the addresses inside them: their access.
    pub array_access: HashMap<usize, Access>,
    /// Descriptor arrays by binding and element type.
    arrays: HashMap<(u32, u32), u32>,
}

/// Where a written sampler says how it compares depths, and what it says when it compares none.
const COMPARE_SHIFT: u32 = 16;
const COMPARE_NONE: u64 = 8;

/// The global a constant pointer leads to.
fn global_behind(module: &AirModule, find: impl Fn(usize) -> Option<AirConstant>, value: usize) -> Option<usize> {
    let mut current = value;
    for _ in 0..16 {
        if let Some(AirGlobalValue::Global(_)) = module.global_values.get(current) {
            return Some(current);
        }
        current = match find(current)? {
            AirConstant::Cast { operand, .. } => operand,
            AirConstant::GetElementPtr { base, .. } => base,
            _ => return None,
        };
    }
    None
}

impl Translator<'_> {
    /// Finds the samplers written in the shader: those the metadata lists and those sampled with.
    pub(super) fn find_fixed_samplers(&mut self) {
        let module = self.module;
        let mut found = Vec::new();
        for &node in module.named_metadata.get("air.sampler_states").into_iter().flatten() {
            let Some(items) = module.metadata_tuple(node) else {
                continue;
            };
            for item in items.iter().flatten() {
                if let Some(value) = module.metadata_value(*item) {
                    found.extend(global_behind(module, |id| module.constant(id).cloned(), value));
                }
            }
        }
        for function in &module.functions {
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                let AirInstruction::Call {
                    callee_name, arguments, ..
                } = instruction
                else {
                    continue;
                };
                let samples = ["air.sample_", "air.gather_", "air.calculate_"]
                    .iter()
                    .any(|prefix| callee_name.starts_with(prefix));
                let Some(&argument) = arguments.get(1).filter(|_| samples) else {
                    continue;
                };
                let find = |id| {
                    function
                        .local_constants
                        .get(&id)
                        .or_else(|| module.constant(id))
                        .cloned()
                };
                found.extend(global_behind(module, find, argument));
            }
        }
        for global in found {
            if self.textures.fixed_sampler_of.contains_key(&global) {
                continue;
            }
            let Some(AirGlobalValue::Global(index)) = module.global_values.get(global) else {
                continue;
            };
            let bits = module.globals[*index]
                .initializer
                .and_then(|initializer| module.constant(initializer))
                .and_then(|packed| packed.sampler_settings(|id| module.constant(id)));
            let Some(bits) = bits else {
                continue;
            };
            let number = self.fixed_sampler_number(bits);
            self.textures.fixed_sampler_of.insert(global, number);
        }
    }

    /// The place of a written sampler among those the module asks the pipeline to make.
    fn fixed_sampler_number(&mut self, bits: u64) -> u32 {
        let known = self.textures.fixed_samplers.iter().position(|&known| known == bits);
        known.unwrap_or_else(|| {
            self.textures.fixed_samplers.push(bits);
            self.textures.fixed_samplers.len() - 1
        }) as u32
    }

    /// The handle a lookup takes its sampler from. Metal lets a sampler that compares depths also
    /// read them as they are, which Vulkan does not, so a lookup that compares nothing gets the
    /// same sampler without the comparison.
    fn lookup_sampler(&mut self, sampler: usize, compares: bool) -> Result<u32, String> {
        if let SamplerChoice::Fixed(bits) = self.sampler_choice(sampler) {
            let function = bits >> COMPARE_SHIFT & 0xF;
            if !compares && (1..COMPARE_NONE).contains(&function) {
                let plain = bits & !(0xF << COMPARE_SHIFT) | COMPARE_NONE << COMPARE_SHIFT;
                let number = self.fixed_sampler_number(plain);
                return Ok(self.fixed_sampler_handle(number));
            }
        }
        self.value(sampler)
    }

    /// The handle of the sampler written in the shader with this number.
    pub(super) fn fixed_sampler_handle(&mut self, number: u32) -> u32 {
        let index = self.builder.constant_u32(number);
        let place = self.root_element(super::arguments::RootField::FixedSamplers, index);
        self.handle_of_place(place)
    }

    /// The handle for a place number from the root table.
    pub(super) fn handle_of_place(&mut self, place: u32) -> u32 {
        let long = self.builder.type_int(64, false);
        let wide = self.builder.value(op::UNSIGNED_CONVERT, long, &[place]);
        let one = self.builder.constant_u64(1);
        self.builder.value(op::INTEGER_ADD, long, &[wide, one])
    }

    /// The choice of sampler behind a value, when the shader fixes it.
    pub(super) fn sampler_choice(&self, value_id: usize) -> SamplerChoice {
        let find = |id| self.find_constant(id).cloned();
        match global_behind(self.module, find, value_id).and_then(|global| self.textures.fixed_sampler_of.get(&global))
        {
            Some(&number) => SamplerChoice::Fixed(self.textures.fixed_samplers[number as usize]),
            None => SamplerChoice::Unsampled,
        }
    }

    /// Whether a sampler written in the shader counts in pixels.
    pub(super) fn counts_pixels(&self, value_id: usize) -> bool {
        matches!(self.sampler_choice(value_id), SamplerChoice::Fixed(bits) if bits & FIXED_SAMPLER_COUNTS_PIXELS != 0)
    }

    /// Carries what is known of a handle over to a value made from it.
    pub(super) fn keep_texture(&mut self, from: usize, to: usize) {
        if let Some(&access) = self.textures.access.get(&from) {
            self.textures.access.insert(to, access);
        }
        if let Some(&access) = self.textures.array_access.get(&from) {
            self.textures.array_access.insert(to, access);
        }
        if self.textures.uniform.contains(&from) {
            self.textures.uniform.insert(to);
        }
    }

    /// The access of the textures an array argument lists, when `pointer` points into one.
    fn held_access(&self, pointer: usize) -> Option<Access> {
        self.textures.array_access.get(&pointer).copied()
    }

    /// Records the access of a handle loaded from an array of textures.
    pub(super) fn note_loaded(&mut self, result: usize, pointer: usize) {
        if let Some(access) = self.held_access(pointer) {
            self.textures.access.insert(result, access);
        }
    }

    /// The type a component's pixels are sampled as.
    pub(super) fn component_type(&mut self, component: Component) -> u32 {
        match component {
            Component::Float => self.builder.type_f32(),
            Component::Signed => self.builder.type_int(32, true),
            Component::Unsigned => self.builder.type_u32(),
            Component::Unsigned64 => self.builder.type_int(64, false),
        }
    }

    pub(super) fn image_type(&mut self, shape: Shape, stored: bool, format: u32) -> u32 {
        let wanted = match (shape.dimension, stored) {
            (DIM_ONE, false) => Some(capability::SAMPLED_ONE_DIMENSION),
            (DIM_ONE, true) => Some(capability::IMAGE_ONE_DIMENSION),
            (DIM_BUFFER, false) => Some(capability::SAMPLED_BUFFER),
            (DIM_BUFFER, true) => Some(capability::IMAGE_BUFFER),
            (DIM_CUBE, false) if shape.arrayed => Some(capability::SAMPLED_CUBE_ARRAY),
            (DIM_CUBE, true) if shape.arrayed => Some(capability::IMAGE_CUBE_ARRAY),
            _ => None,
        };
        if let Some(wanted) = wanted {
            self.builder.capability(wanted);
        }
        if shape.dimension == DIM_CUBE && shape.arrayed {
            self.needs.insert(SpirvNeeds::CUBE_ARRAY);
        }
        if stored && shape.multisampled {
            self.builder.capability(capability::STORAGE_IMAGE_MULTISAMPLE);
            if shape.arrayed {
                self.builder.capability(capability::IMAGE_MS_ARRAY);
            }
        }
        if shape.component == Component::Unsigned64 {
            self.builder.capability(capability::INT64_IMAGE);
            self.needs.insert(SpirvNeeds::INT64_IMAGES);
        }
        let sampled = self.component_type(shape.component);
        let operands = [
            sampled,
            shape.dimension,
            u32::from(shape.depth && !stored),
            u32::from(shape.arrayed),
            u32::from(shape.multisampled),
            if stored { 2 } else { 1 },
            format,
        ];
        self.builder.type_image(operands)
    }

    /// The runtime array of one binding of the big set holding this element type.
    fn descriptor_array(&mut self, binding: u32, element: u32) -> u32 {
        if let Some(&known) = self.textures.arrays.get(&(binding, element)) {
            return known;
        }
        self.builder.capability(capability::RUNTIME_DESCRIPTOR_ARRAY);
        let array = self.builder.type_runtime_array(element);
        let variable = self.builder.global(storage::UNIFORM_CONSTANT, array, None);
        self.builder.decorate(variable, decoration::DESCRIPTOR_SET, &[BIG_SET]);
        self.builder.decorate(variable, decoration::BINDING, &[binding]);
        self.textures.arrays.insert((binding, element), variable);
        variable
    }

    /// The place number of a handle; nil reads place 0.
    fn place_of_handle(&mut self, handle: u32) -> u32 {
        let word = self.builder.type_u32();
        let boolean = self.builder.type_bool();
        let low = self.resized(handle, 32);
        let zero = self.builder.constant_u32(0);
        let one = self.builder.constant_u32(1);
        let empty = self.builder.value(op::INTEGER_EQUAL, boolean, &[low, zero]);
        let below = self.builder.value(op::INTEGER_SUB, word, &[low, one]);
        self.builder.value(op::SELECT, word, &[empty, zero, below])
    }

    /// A pointer into a descriptor array at the handle's place.
    fn descriptor(&mut self, binding: u32, element: u32, handle: u32, uniform: bool) -> u32 {
        let variable = self.descriptor_array(binding, element);
        let index = self.place_of_handle(handle);
        let pointer_type = self.builder.type_pointer(storage::UNIFORM_CONSTANT, element);
        let pointer = self.builder.value(op::ACCESS_CHAIN, pointer_type, &[variable, index]);
        if !uniform {
            self.not_uniform(binding, &[index, pointer]);
        }
        pointer
    }

    fn not_uniform(&mut self, binding: u32, ids: &[u32]) {
        let wanted = match binding {
            SAMPLED_BINDING | SAMPLER_BINDING => capability::SAMPLED_IMAGE_ARRAY_NON_UNIFORM,
            STORAGE_BINDING => {
                self.needs.insert(SpirvNeeds::NON_UNIFORM_STORAGE);
                capability::STORAGE_IMAGE_ARRAY_NON_UNIFORM
            }
            UNIFORM_TEXEL_BINDING => capability::UNIFORM_TEXEL_ARRAY_NON_UNIFORM,
            _ => capability::STORAGE_TEXEL_ARRAY_NON_UNIFORM,
        };
        self.builder.capability(capability::SHADER_NON_UNIFORM);
        self.builder.capability(wanted);
        for &id in ids {
            self.builder.decorate(id, decoration::NON_UNIFORM, &[]);
        }
    }

    /// The pointer to the image a handle names, for loading it or making a texel pointer.
    pub(super) fn image_pointer(
        &mut self,
        shape: Shape,
        stored: bool,
        format: u32,
        handle_id: usize,
    ) -> Result<(u32, u32), String> {
        let handle = self.value(handle_id)?;
        let image = self.image_type(shape, stored, format);
        let binding = match (shape.dimension == DIM_BUFFER, stored) {
            (false, false) => SAMPLED_BINDING,
            (false, true) => STORAGE_BINDING,
            (true, false) => UNIFORM_TEXEL_BINDING,
            (true, true) => STORAGE_TEXEL_BINDING,
        };
        let uniform = self.textures.uniform.contains(&handle_id);
        Ok((self.descriptor(binding, image, handle, uniform), image))
    }

    /// The image a handle names, loaded.
    pub(super) fn image(&mut self, shape: Shape, stored: bool, format: u32, handle_id: usize) -> Result<u32, String> {
        let (pointer, image) = self.image_pointer(shape, stored, format, handle_id)?;
        let loaded = self.builder.value(op::LOAD, image, &[pointer]);
        if !self.textures.uniform.contains(&handle_id) {
            self.builder.decorate(loaded, decoration::NON_UNIFORM, &[]);
        }
        Ok(loaded)
    }

    /// The pointer to the sampler a handle names: as made for a lookup that compares, and else the
    /// one that never does.
    fn sampler_pointer(&mut self, kind: u32, handle: u32, uniform: bool, compares: bool) -> u32 {
        let variable = self.descriptor_array(SAMPLER_BINDING, kind);
        let mut index = self.place_of_handle(handle);
        if !compares {
            let word = self.builder.type_u32();
            let further = self.builder.constant_u32(PLAIN_SAMPLERS_FROM);
            index = self.builder.value(op::INTEGER_ADD, word, &[index, further]);
        }
        let pointer_type = self.builder.type_pointer(storage::UNIFORM_CONSTANT, kind);
        let pointer = self.builder.value(op::ACCESS_CHAIN, pointer_type, &[variable, index]);
        if !uniform {
            self.not_uniform(SAMPLER_BINDING, &[index, pointer]);
        }
        pointer
    }

    /// The image of a handle joined with the sampler of another, for a lookup that compares or not.
    pub(super) fn sampled_image(
        &mut self,
        shape: Shape,
        texture: usize,
        sampler: usize,
        compares: bool,
    ) -> Result<(u32, u32), String> {
        let image = self.image(shape, false, FORMAT_UNKNOWN, texture)?;
        let image_type = self.builder.type_of(image);
        let kind = self.builder.type_sampler();
        let handle = self.lookup_sampler(sampler, compares)?;
        let constant = self.sampler_choice(sampler) != SamplerChoice::Unsampled;
        let uniform = constant || self.textures.uniform.contains(&sampler);
        let pointer = self.sampler_pointer(kind, handle, uniform, compares);
        let loaded = self.builder.value(op::LOAD, kind, &[pointer]);
        if !uniform {
            self.builder.decorate(loaded, decoration::NON_UNIFORM, &[]);
        }
        let combined_type = self.builder.type_sampled_image(image_type);
        let combined = self.builder.value(op::SAMPLED_IMAGE, combined_type, &[image, loaded]);
        if !uniform || !self.textures.uniform.contains(&texture) {
            self.builder.decorate(combined, decoration::NON_UNIFORM, &[]);
        }
        Ok((combined, image))
    }
}
