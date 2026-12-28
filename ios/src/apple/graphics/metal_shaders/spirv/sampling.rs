//! `air.sample_*`, `air.gather_*` and `air.calculate_*_lod_*`: texture lookups with a sampler.
//!
//! Used by `calls`. Uses `textures`, `operators`, `moved_sampling` and `translator`. AIR passes the arguments in the
//! order Metal's overloads have them: texture, sampler, a depth texture's channel, coordinate,
//! array layer, reference value, gradients, offset (with a flag), level or bias, and least level.
//!
//! Main parts, in order: reading the arguments, `sample`, `gather`, `level_query`, and the
//! results in the shape AIR wants them.

use super::moved_sampling::Moved;
use super::opcodes::{capability, glsl, op};
use super::textures::{Component, Shape, DIM_CUBE};
use super::translator::Translator;
use super::types::{lanes_of, Number};
use super::{Kind, SpirvNeeds};
use crate::apple::graphics::metal_shaders::bitcode_model::{AirConstant, AirType};

const OPERAND_BIAS: u32 = 0x1;
pub(super) const OPERAND_LOD: u32 = 0x2;
const OPERAND_GRADIENT: u32 = 0x4;
const OPERAND_CONSTANT_OFFSET: u32 = 0x8;
const OPERAND_OFFSET: u32 = 0x10;
const OPERAND_MIN_LOD: u32 = 0x80;

/// The arguments of a lookup, by their AIR value ids.
pub(super) struct Lookup {
    pub shape: Shape,
    pub texture: usize,
    pub sampler: usize,
    coordinate: usize,
    pub layer: Option<usize>,
    reference: Option<usize>,
    pub gradients: Option<(usize, usize)>,
    offset: Option<usize>,
    /// Whether the level is given itself rather than added to the chosen one.
    explicit: Option<usize>,
    pub level: Option<usize>,
    pub least: Option<usize>,
    /// For a gather: which channel.
    channel: Option<usize>,
}

/// What becomes of a lookup's offset.
enum Offset {
    Unused,
    /// The image operand it is, and its value.
    Operand(u32, u32),
    /// Chosen as the shader runs where only the coordinate can take it.
    Moving(u32),
}

/// Whether a part of a builtin's name is a whole-number type, as `i32` or `v4i16`.
fn names_whole_numbers(part: &str) -> bool {
    let lane = match part.strip_prefix('v') {
        Some(rest) => rest.trim_start_matches(|letter: char| letter.is_ascii_digit()),
        None => part,
    };
    let bits = lane.strip_prefix('i');
    bits.is_some_and(|bits| !bits.is_empty() && bits.bytes().all(|byte| byte.is_ascii_digit()))
}

fn read_lookup(name: &str, shape: Shape, arguments: &[usize]) -> Result<Lookup, String> {
    let mut rest = arguments.iter().copied();
    let mut next = || rest.next().ok_or_else(|| format!("'{name}' has too few arguments"));
    let (gathers, compares) = (name.starts_with("gather_"), name.contains("_compare"));
    let mut lookup = Lookup {
        shape,
        texture: next()?,
        sampler: next()?,
        coordinate: 0,
        layer: None,
        reference: None,
        gradients: None,
        offset: None,
        explicit: None,
        level: None,
        least: None,
        channel: None,
    };
    if shape.depth {
        next()?;
    }
    lookup.coordinate = next()?;
    if shape.arrayed {
        lookup.layer = Some(next()?);
    }
    if compares {
        lookup.reference = Some(next()?);
    }
    if name.contains("_grad") {
        lookup.gradients = Some((next()?, next()?));
        lookup.least = Some(next()?);
    }
    if shape.dimension != DIM_CUBE {
        next()?;
        lookup.offset = Some(next()?);
    }
    if gathers {
        if !shape.depth {
            lookup.channel = Some(next()?);
        }
    } else if lookup.gradients.is_none() {
        lookup.explicit = Some(next()?);
        lookup.level = Some(next()?);
        lookup.least = Some(next()?);
    }
    Ok(lookup)
}

impl Translator<'_> {
    /// The component a builtin's name ends with, as in `.v4f32` or `.u.v4i32`.
    pub(super) fn named_component(name: &str) -> Component {
        let mut parts = name.split('.').skip(1);
        match parts.clone().find(|part| *part == "u" || *part == "s") {
            Some("u") => Component::Unsigned,
            Some(_) => Component::Signed,
            None => {
                if parts.any(names_whole_numbers) {
                    Component::Signed
                } else {
                    Component::Float
                }
            }
        }
    }

    /// The coordinate with its layer, and counted in the way the sampler wants.
    fn lookup_coordinate(&mut self, lookup: &Lookup) -> Result<u32, String> {
        let float = self.builder.type_f32();
        let coordinate = self.value(lookup.coordinate)?;
        let lanes = lookup.shape.place_lanes();
        let mut parts = Vec::with_capacity(4);
        let scalar = self.builder.scalar_of(self.builder.type_of(coordinate));
        for lane in 0..lanes {
            let one = match lanes {
                1 => coordinate,
                _ => self.extract(scalar, coordinate, lane),
            };
            parts.push(self.as_f32(one));
        }
        if self.counts_pixels(lookup.sampler) {
            let size = self.size_of_texture(lookup.shape, lookup.texture, 0)?;
            for (lane, part) in parts.iter_mut().enumerate() {
                let extent = match lanes {
                    1 if !lookup.shape.arrayed => size,
                    _ => {
                        let word = self.builder.type_u32();
                        self.extract(word, size, lane as u32)
                    }
                };
                let extent = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[extent]);
                *part = self.builder.value(op::FLOAT_DIV, float, &[*part, extent]);
            }
        }
        if let Some(layer) = lookup.layer {
            let layer = self.index_value(layer)?;
            parts.push(self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[layer]));
        }
        Ok(match parts.len() {
            1 => parts[0],
            count => {
                let type_id = self.builder.type_vector(float, count as u32);
                self.construct(type_id, &parts)
            }
        })
    }

    /// The offset in pixels, as an image operand where Vulkan takes it as one.
    fn offset_of(&mut self, lookup: &Lookup, gathers: bool) -> Result<Offset, String> {
        let Some(offset) = lookup.offset else {
            return Ok(Offset::Unused);
        };
        if let Some(known) = self.known_offset(offset) {
            return Ok(match known.iter().all(|&lane| lane == 0) {
                true => Offset::Unused,
                false => Offset::Operand(OPERAND_CONSTANT_OFFSET, self.signed_constants(&known)),
            });
        }
        let value = self.value(offset)?;
        Ok(if gathers {
            self.builder.capability(capability::IMAGE_GATHER_EXTENDED);
            Offset::Operand(OPERAND_OFFSET, self.as_signed(value))
        } else {
            Offset::Moving(value)
        })
    }

    /// The lanes of an offset the shader writes out, as the bits they have.
    fn known_offset(&self, value_id: usize) -> Option<Vec<u32>> {
        Some(match self.find_constant(value_id)? {
            AirConstant::Zero { .. } => vec![0],
            AirConstant::Integer { value, .. } => vec![*value as u32],
            AirConstant::Data { values, .. } => values.iter().map(|&value| value as u32).collect(),
            AirConstant::Aggregate { elements, .. } => elements
                .iter()
                .map(|&element| self.constant_integer(element).map(|value| value as u32))
                .collect::<Option<_>>()?,
            _ => return None,
        })
    }

    /// Offsets are read as signed numbers, so the module has to say that they are.
    fn signed_constants(&mut self, lanes: &[u32]) -> u32 {
        let signed = self.builder.type_int(32, true);
        let parts: Vec<u32> = lanes
            .iter()
            .map(|&bits| self.builder.constant_number(signed, u64::from(bits)))
            .collect();
        match parts.len() {
            1 => parts[0],
            count => {
                let type_id = self.builder.type_vector(signed, count as u32);
                self.builder.constant_composite(type_id, &parts)
            }
        }
    }

    /// An offset chosen as the shader runs, as signed numbers of the same size.
    fn as_signed(&mut self, value: u32) -> u32 {
        let kind = self.builder.type_of(value);
        let scalar = self.builder.scalar_of(kind);
        let signed = self.builder.type_int(self.builder.width_of(scalar), true);
        let type_id = match self.builder.lanes_of(kind) {
            1 => signed,
            lanes => self.builder.type_vector(signed, lanes),
        };
        self.bitcast(type_id, value)
    }

    /// A float argument, when it is not the constant `unused`.
    pub(super) fn given_float(&mut self, value_id: Option<usize>, unused: f32) -> Result<Option<u32>, String> {
        let Some(value_id) = value_id else {
            return Ok(None);
        };
        let value = self.value(value_id)?;
        let value = self.as_f32(value);
        Ok(match self.builder.constant_of(value) {
            Some(bits) if bits == unused.to_bits() => None,
            _ => Some(value),
        })
    }

    pub(super) fn sample(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let component = Self::named_component(name);
        let shape = Shape::of_name(name, component);
        let lookup = read_lookup(name, shape, arguments)?;
        let coordinate = self.lookup_coordinate(&lookup)?;
        let offset = self.offset_of(&lookup, false)?;
        let reference = match lookup.reference {
            Some(value_id) => {
                let value = self.value(value_id)?;
                Some(self.as_f32(value))
            }
            None => None,
        };
        let float = self.builder.type_f32();
        let mut mask = 0;
        let mut operands: Vec<u32> = Vec::new();
        let explicit = match lookup.explicit {
            Some(flag) => Some(
                self.constant_integer(flag)
                    .ok_or("a level mode chosen as the shader runs")?
                    != 0,
            ),
            None => None,
        };
        if let Offset::Moving(offset) = offset {
            let moved = Moved {
                coordinate,
                offset,
                reference,
                component,
                given_level: explicit == Some(true),
            };
            let color = self.sample_moved(&lookup, &moved)?;
            return self.texel_result(result, color);
        }
        let implicit_allowed = self.kind == Kind::Fragment;
        let mut uses_implicit = false;
        let least = self.given_float(lookup.least, 0.0)?;
        // A chip that takes no least level gets a level worked out here, which is then held to it.
        let worked_out = least.is_some() && !self.options.min_lod;
        if let (Some((across, down)), true) = (lookup.gradients, worked_out) {
            mask |= OPERAND_LOD;
            operands.push(self.gradient_level(&lookup, across, down, coordinate)?);
        } else if let Some((across, down)) = lookup.gradients {
            let (across, down) = (self.value(across)?, self.value(down)?);
            let (across, down) = (self.as_f32(across), self.as_f32(down));
            mask |= OPERAND_GRADIENT;
            operands.extend([across, down]);
        } else if explicit == Some(true) {
            let level = self.given_float(lookup.level, f32::MIN)?;
            mask |= OPERAND_LOD;
            operands.push(level.ok_or("a level is missing")?);
        } else if implicit_allowed && worked_out {
            // The second number is the level before the sampler holds it to any limit.
            let mut level = self.chosen_level(&lookup, coordinate, 1)?;
            if let Some(bias) = self.given_float(lookup.level, 0.0)? {
                level = self.builder.value(op::FLOAT_ADD, float, &[level, bias]);
            }
            mask |= OPERAND_LOD;
            operands.push(level);
        } else if implicit_allowed {
            uses_implicit = true;
            if let Some(bias) = self.given_float(lookup.level, 0.0)? {
                mask |= OPERAND_BIAS;
                operands.push(bias);
            }
        } else {
            // Only a fragment shader chooses a level of its own.
            mask |= OPERAND_LOD;
            operands.push(self.builder.constant_f32(0.0));
        }
        if let Offset::Operand(bit, value) = offset {
            mask |= bit;
            operands.push(value);
        }
        if let Some(least) = least {
            if uses_implicit || mask & OPERAND_GRADIENT != 0 {
                self.builder.capability(capability::MIN_LOD);
                self.needs.insert(SpirvNeeds::MIN_LOD);
                mask |= OPERAND_MIN_LOD;
                operands.push(least);
            } else if mask & OPERAND_LOD != 0 {
                // A given level, which comes first, is held at the least one here.
                operands[0] = self.builder.glsl(glsl::NUMBER_MAX, float, &[operands[0], least]);
            }
        }
        let (image, _) = self.sampled_image(shape, lookup.texture, lookup.sampler, reference.is_some())?;
        let code = match (reference.is_some(), uses_implicit) {
            (false, true) => op::IMAGE_SAMPLE_IMPLICIT_LOD,
            (false, false) => op::IMAGE_SAMPLE_EXPLICIT_LOD,
            (true, true) => op::IMAGE_SAMPLE_DREF_IMPLICIT_LOD,
            (true, false) => op::IMAGE_SAMPLE_DREF_EXPLICIT_LOD,
        };
        let mut instruction = vec![image, coordinate];
        instruction.extend(reference);
        if mask != 0 {
            instruction.push(mask);
            instruction.extend(operands);
        }
        let texel = self.component_type(component);
        let result_type = match reference {
            Some(_) => float,
            None => self.builder.type_vector(texel, 4),
        };
        let color = self.builder.value(code, result_type, &instruction);
        let color = match (reference.is_none(), shape.depth) {
            (true, true) => self.extract(float, color, 0),
            _ => color,
        };
        self.texel_result(result, color)
    }

    pub(super) fn gather(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let component = Self::named_component(name);
        let shape = Shape::of_name(name, component);
        let lookup = read_lookup(name, shape, arguments)?;
        let coordinate = self.lookup_coordinate(&lookup)?;
        let offset = self.offset_of(&lookup, true)?;
        let compares = lookup.reference.is_some();
        let (image, _) = self.sampled_image(shape, lookup.texture, lookup.sampler, compares)?;
        let texel = self.component_type(component);
        let vector = self.builder.type_vector(texel, 4);
        let (code, third) = match lookup.reference {
            Some(value_id) => {
                let value = self.value(value_id)?;
                (op::IMAGE_DREF_GATHER, self.as_f32(value))
            }
            None => {
                let channel = match lookup.channel {
                    Some(value_id) => self.index_value(value_id)?,
                    None => self.builder.constant_u32(0),
                };
                (op::IMAGE_GATHER, channel)
            }
        };
        let mut instruction = vec![image, coordinate, third];
        if let Offset::Operand(bit, value) = offset {
            instruction.extend([bit, value]);
        }
        let color = self.builder.value(code, vector, &instruction);
        self.texel_result(result, color)
    }

    /// `air.calculate_clamped_lod_*` and `air.calculate_unclamped_lod_*`.
    pub(super) fn level_query(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let [texture, sampler, coordinate, ..] = arguments else {
            return Err(format!("'{name}' has too few arguments"));
        };
        let Some(result) = result else {
            return Ok(());
        };
        let float = self.builder.type_f32();
        let level = if self.kind == Kind::Fragment {
            let shape = Shape::of_name(name, Component::Float);
            self.builder.capability(capability::IMAGE_QUERY);
            let value = self.value(*coordinate)?;
            let value = self.as_f32(value);
            let (image, _) = self.sampled_image(shape, *texture, *sampler, false)?;
            let pair = self.builder.type_vector(float, 2);
            let both = self.builder.value(op::IMAGE_QUERY_LOD, pair, &[image, value]);
            let lane = u32::from(name.contains("unclamped"));
            self.extract(float, both, lane)
        } else {
            self.builder.constant_f32(0.0)
        };
        let kind = self.air_type(result)?;
        let (number, _) = lanes_of(self.module, kind).ok_or("a level that is no number")?;
        let value = self.float_resize(level, Number::Float, number);
        self.define(result, value);
        Ok(())
    }

    /// Converts a sampled or read texel to the type AIR gives it, which may come with a flag
    /// that says whether the memory was there.
    pub(super) fn texel_result(&mut self, result: Option<usize>, texel: u32) -> Result<(), String> {
        let Some(result) = result else {
            return Ok(());
        };
        let module = self.module;
        let type_index = self.air_type(result)?;
        let (color_type, flagged) = match module.type_at(type_index) {
            AirType::Struct { fields, .. } => (*fields.first().ok_or("an empty result")?, true),
            _ => (type_index, false),
        };
        let color = self.value_of_texel(texel, color_type)?;
        let value = if flagged {
            let type_id = self.value_type_of(type_index)?;
            let AirType::Struct { fields, .. } = module.type_at(type_index) else {
                return Err("an empty result".to_string());
            };
            let mut parts = vec![color];
            for &field in fields.iter().skip(1) {
                let kind = self.value_type_of(field)?;
                parts.push(self.zero(kind));
            }
            self.construct(type_id, &parts)
        } else {
            color
        };
        self.define(result, value);
        Ok(())
    }

    /// A texel of 32-bit lanes as a value of the given AIR type, lane for lane.
    pub(super) fn value_of_texel(&mut self, texel: u32, type_index: usize) -> Result<u32, String> {
        let (number, lanes) = lanes_of(self.module, type_index).ok_or("a texel of odd type")?;
        let given = self.builder.lanes_of(self.builder.type_of(texel));
        let scalar = self.builder.scalar_of(self.builder.type_of(texel));
        let parts: Vec<u32> = (0..lanes)
            .map(|lane| {
                let one = match given {
                    1 => texel,
                    _ => self.extract(scalar, texel, lane.min(given - 1)),
                };
                if number.is_float() {
                    self.float_resize(one, Number::Float, number)
                } else if number.bits() > 32 {
                    let kind = self.number_type(number);
                    self.bitcast(kind, one)
                } else {
                    let word = self.builder.type_u32();
                    let bits = self.bitcast(word, one);
                    let kind = self.number_type(number);
                    let width = self.builder.width_of(kind);
                    let moved = self.resized(bits, width);
                    self.cut(moved, number.bits())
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
}
