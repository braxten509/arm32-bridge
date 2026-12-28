//! Reading and writing single pixels, asking a texture's size, and atomics on textures.
//!
//! Used by `calls` and `sampling`. Uses `textures`, `atomics` and `translator`. A texture that a
//! shader reads and writes (and a cube it reads, which cannot be fetched) goes through binding 1
//! as a storage image; other reads fetch from the sampled image.
//!
//! Main parts, in order: splitting a call's arguments, `read`, `write`, size questions and
//! `texture_atomic`.

use super::opcodes::{capability, op};
use super::textures::{
    Access, Component, Shape, DIM_BUFFER, DIM_CUBE, DIM_ONE, FORMAT_SIGNED_32, FORMAT_UNKNOWN, FORMAT_UNSIGNED_32,
    FORMAT_UNSIGNED_64,
};
use super::translator::Translator;
use super::types::{lanes_of, CONSTANT_SPACE, THREAD_SPACE};
use super::SpirvNeeds;
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;

const OPERAND_LOD: u32 = 0x2;
const OPERAND_SAMPLE: u32 = 0x40;
/// The access numbers AIR ends a texture call with.
const ACCESS_READ_WRITE: i64 = 3;
const CUBE_FACES: u32 = 6;

/// Where a single pixel is, as a call names it.
struct Pixel {
    coordinate: usize,
    face: Option<usize>,
    layer: Option<usize>,
    sample: Option<usize>,
}

impl Translator<'_> {
    fn pointer_space(&self, value_id: usize) -> Option<u32> {
        match self.module.type_at(self.air_type(value_id).ok()?) {
            AirType::Pointer { address_space, .. } => Some(*address_space),
            _ => None,
        }
    }

    /// The integer coordinate of a pixel: place, then face and layer in one third lane.
    fn pixel_coordinate(&mut self, shape: Shape, pixel: &Pixel, offset: Option<usize>) -> Result<u32, String> {
        let word = self.builder.type_u32();
        let coordinate = self.value(pixel.coordinate)?;
        let lanes = if shape.dimension == DIM_CUBE {
            2
        } else {
            shape.place_lanes()
        };
        let scalar = self.builder.scalar_of(self.builder.type_of(coordinate));
        let mut parts = Vec::with_capacity(3);
        for lane in 0..lanes {
            let one = match self.builder.lanes_of(self.builder.type_of(coordinate)) {
                1 => coordinate,
                _ => self.extract(scalar, coordinate, lane),
            };
            parts.push(self.resized(one, 32));
        }
        if let Some(offset) = offset {
            let value = self.value(offset)?;
            let scalar = self.builder.scalar_of(self.builder.type_of(value));
            let count = self.builder.lanes_of(self.builder.type_of(value));
            for (lane, part) in parts.iter_mut().enumerate() {
                if lane as u32 >= count {
                    break;
                }
                let one = match count {
                    1 => value,
                    _ => self.extract(scalar, value, lane as u32),
                };
                let one = self.resized(one, 32);
                *part = self.builder.value(op::INTEGER_ADD, word, &[*part, one]);
            }
        }
        let face = match pixel.face {
            Some(face) => Some(self.index_value(face)?),
            None => None,
        };
        let layer = match pixel.layer {
            Some(layer) => Some(self.index_value(layer)?),
            None => None,
        };
        match (face, layer) {
            (None, None) => {}
            (Some(face), None) => parts.push(face),
            (None, Some(layer)) => parts.push(layer),
            (Some(face), Some(layer)) => {
                let faces = self.builder.constant_u32(CUBE_FACES);
                let first = self.builder.value(op::INTEGER_MUL, word, &[layer, faces]);
                parts.push(self.builder.value(op::INTEGER_ADD, word, &[first, face]));
            }
        }
        Ok(match parts.len() {
            1 => parts[0],
            count => {
                let type_id = self.builder.type_vector(word, count as u32);
                self.construct(type_id, &parts)
            }
        })
    }

    pub(super) fn read_pixel(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let component = Self::named_component(name);
        let shape = Shape::of_name(name, component);
        let short = || format!("'{name}' has too few arguments");
        let (&texture, mut rest) = arguments.split_first().ok_or_else(short)?;
        if rest
            .first()
            .is_some_and(|&id| self.pointer_space(id) == Some(CONSTANT_SPACE))
        {
            rest = &rest[1..];
        }
        if shape.depth {
            rest = rest.get(1..).ok_or_else(short)?;
        }
        let mut take = || {
            let (&first, more) = rest.split_first()?;
            rest = more;
            Some(first)
        };
        let pixel = Pixel {
            coordinate: take().ok_or_else(short)?,
            face: if shape.dimension == DIM_CUBE { take() } else { None },
            layer: if shape.arrayed { take() } else { None },
            sample: if shape.multisampled { take() } else { None },
        };
        let (&access, middle) = rest.split_last().ok_or_else(short)?;
        let (offset, level) = match middle {
            [offset, level, ..] => (Some(*offset), Some(*level)),
            [level] => (None, Some(*level)),
            [] => (None, None),
        };
        let read_write = self.constant_integer(access) == Some(ACCESS_READ_WRITE)
            || self.textures.access.get(&texture) == Some(&Access::ReadWrite);
        let stored = read_write || shape.dimension == DIM_CUBE;
        let coordinate = self.pixel_coordinate(shape, &pixel, offset)?;
        let texel = self.component_type(component);
        let vector = self.builder.type_vector(texel, 4);
        let sample = match pixel.sample {
            Some(sample) => Some(self.index_value(sample)?),
            None => None,
        };
        let image = self.image(shape, stored, FORMAT_UNKNOWN, texture)?;
        let mut operands = vec![image, coordinate];
        if let Some(sample) = sample {
            operands.extend([OPERAND_SAMPLE, sample]);
        } else if !stored && shape.dimension != DIM_BUFFER {
            let level = match level {
                Some(level) => self.index_value(level)?,
                None => self.builder.constant_u32(0),
            };
            operands.extend([OPERAND_LOD, level]);
        }
        let code = if stored {
            self.builder.capability(capability::STORAGE_IMAGE_READ_WITHOUT_FORMAT);
            self.needs.insert(SpirvNeeds::READ_WITHOUT_FORMAT);
            op::IMAGE_READ
        } else {
            op::IMAGE_FETCH
        };
        let color = self.builder.value(code, vector, &operands);
        let color = match shape.depth {
            true => self.extract(texel, color, 0),
            false => color,
        };
        self.texel_result(result, color)
    }

    /// A shader value as the four 32-bit lanes an image of `component` takes.
    pub(super) fn as_texel(&mut self, value_id: usize, component: Component) -> Result<u32, String> {
        let type_index = self.air_type(value_id)?;
        let (number, lanes) = lanes_of(self.module, type_index).ok_or("a pixel of odd type")?;
        let value = self.value(value_id)?;
        let scalar = self.number_type(number);
        let texel = self.component_type(component);
        let parts: Vec<u32> = (0..4)
            .map(|lane| {
                if lane >= lanes {
                    return self.zero(texel);
                }
                let one = match lanes {
                    1 => value,
                    _ => self.extract(scalar, value, lane),
                };
                if number.is_float() {
                    self.as_f32(one)
                } else if component == Component::Unsigned64 {
                    self.bitcast(texel, one)
                } else {
                    let wide = if component == Component::Signed {
                        self.signed(one, number.bits())
                    } else {
                        one
                    };
                    let word = self.builder.type_u32();
                    let width = self.builder.width_of(self.builder.type_of(wide));
                    let wide = if width == 32 {
                        wide
                    } else if component == Component::Signed {
                        self.builder.value(op::SIGNED_CONVERT, word, &[wide])
                    } else {
                        self.resized(wide, 32)
                    };
                    self.bitcast(texel, wide)
                }
            })
            .collect();
        let vector = self.builder.type_vector(texel, 4);
        Ok(self.construct(vector, &parts))
    }

    pub(super) fn write_pixel(&mut self, name: &str, arguments: &[usize]) -> Result<(), String> {
        let component = Self::named_component(name);
        let shape = Shape::of_name(name, component);
        let short = || format!("'{name}' has too few arguments");
        let mut rest = arguments.iter().copied();
        let mut take = || rest.next().ok_or_else(short);
        let texture = take()?;
        let pixel = Pixel {
            coordinate: take()?,
            face: if shape.dimension == DIM_CUBE {
                Some(take()?)
            } else {
                None
            },
            layer: if shape.arrayed { Some(take()?) } else { None },
            sample: None,
        };
        let color = take()?;
        let coordinate = self.pixel_coordinate(shape, &pixel, None)?;
        let texel = self.as_texel(color, component)?;
        let image = self.image(shape, true, FORMAT_UNKNOWN, texture)?;
        self.builder.capability(capability::STORAGE_IMAGE_WRITE_WITHOUT_FORMAT);
        self.needs.insert(SpirvNeeds::WRITE_WITHOUT_FORMAT);
        self.writes_images = true;
        self.builder.effect(op::IMAGE_WRITE, &[image, coordinate, texel]);
        Ok(())
    }

    /// The size of one level of a texture: width, height or depth, then layers, as `u32`s.
    pub(super) fn size_of_texture(&mut self, shape: Shape, texture: usize, level: usize) -> Result<u32, String> {
        let level = if level == 0 {
            self.builder.constant_u32(0)
        } else {
            self.index_value(level)?
        };
        self.size_at(shape, texture, level)
    }

    pub(super) fn size_at(&mut self, shape: Shape, texture: usize, level: u32) -> Result<u32, String> {
        self.builder.capability(capability::IMAGE_QUERY);
        let word = self.builder.type_u32();
        let lanes = match shape.dimension {
            DIM_ONE | DIM_BUFFER => 1,
            DIM_CUBE => 2,
            _ => shape.place_lanes(),
        } + u32::from(shape.arrayed);
        let type_id = match lanes {
            1 => word,
            _ => self.builder.type_vector(word, lanes),
        };
        let written = matches!(
            self.textures.access.get(&texture),
            Some(Access::Write | Access::ReadWrite)
        );
        let image = self.image(shape, written, FORMAT_UNKNOWN, texture)?;
        Ok(if written || shape.multisampled || shape.dimension == DIM_BUFFER {
            self.builder.value(op::IMAGE_QUERY_SIZE, type_id, &[image])
        } else {
            self.builder.value(op::IMAGE_QUERY_SIZE_LOD, type_id, &[image, level])
        })
    }

    /// `air.get_width_*`, `..height`, `..depth`, `..array_size`, `..num_mip_levels` and `..num_samples`.
    pub(super) fn texture_question(
        &mut self,
        result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let (Some(result), Some(&texture)) = (result, arguments.first()) else {
            return Ok(());
        };
        let shape = Shape::of_name(name, Component::Float);
        let word = self.builder.type_u32();
        let answer = if name.starts_with("get_num_mip_levels") || name.starts_with("get_num_samples") {
            self.builder.capability(capability::IMAGE_QUERY);
            let written = matches!(
                self.textures.access.get(&texture),
                Some(Access::Write | Access::ReadWrite)
            );
            if name.starts_with("get_num_samples") {
                let image = self.image(shape, written, FORMAT_UNKNOWN, texture)?;
                self.builder.value(op::IMAGE_QUERY_SAMPLES, word, &[image])
            } else if written {
                self.builder.constant_u32(1)
            } else {
                let image = self.image(shape, false, FORMAT_UNKNOWN, texture)?;
                self.builder.value(op::IMAGE_QUERY_LEVELS, word, &[image])
            }
        } else {
            let level = match arguments.get(1) {
                Some(&level) => self.index_value(level)?,
                None => self.builder.constant_u32(0),
            };
            let size = self.size_at(shape, texture, level)?;
            let lane = if name.starts_with("get_width") {
                0
            } else if name.starts_with("get_height") {
                1
            } else if name.starts_with("get_depth") {
                2
            } else {
                self.builder.lanes_of(self.builder.type_of(size)) - 1
            };
            match self.builder.lanes_of(self.builder.type_of(size)) {
                1 => size,
                lanes => self.extract(word, size, lane.min(lanes - 1)),
            }
        };
        let kind = self.air_type(result)?;
        let value = self.value_of_texel(answer, kind)?;
        self.define(result, value);
        Ok(())
    }

    /// `air.atomic_<operation>_explicit_texture_<shape>.<sign>.v4<type>`.
    pub(super) fn texture_atomic(
        &mut self,
        result: Option<usize>,
        name: &str,
        arguments: &[usize],
    ) -> Result<(), String> {
        let head = name.split('.').next().unwrap_or(name);
        let operation = head
            .strip_prefix("atomic_")
            .and_then(|rest| rest.split("_explicit").next())
            .ok_or_else(|| format!("'{name}' is not supported"))?;
        let component = match Self::named_component(name) {
            _ if name.ends_with("i64") => Component::Unsigned64,
            found => found,
        };
        let shape = Shape::of_name(head, component);
        let short = || format!("'{name}' has too few arguments");
        let mut rest = arguments.iter().copied();
        let mut take = || rest.next().ok_or_else(short);
        let texture = take()?;
        let pixel = Pixel {
            coordinate: take()?,
            face: if shape.dimension == DIM_CUBE {
                Some(take()?)
            } else {
                None
            },
            layer: if shape.arrayed { Some(take()?) } else { None },
            sample: None,
        };
        // The values are what has four lanes, or the thread memory a comparison expects.
        let values: Vec<usize> = rest
            .filter(|&id| {
                self.pointer_space(id) == Some(THREAD_SPACE)
                    || self
                        .air_type(id)
                        .ok()
                        .and_then(|type_index| lanes_of(self.module, type_index))
                        .is_some_and(|(_, lanes)| lanes == 4)
            })
            .collect();
        let format = match component {
            Component::Signed => FORMAT_SIGNED_32,
            Component::Unsigned64 => FORMAT_UNSIGNED_64,
            _ => FORMAT_UNSIGNED_32,
        };
        if component == Component::Unsigned64 {
            self.builder.capability(capability::INT64_ATOMICS);
            self.needs.insert(SpirvNeeds::INT64_ATOMICS);
        }
        let coordinate = self.pixel_coordinate(shape, &pixel, None)?;
        let (pointer, _) = self.image_pointer(shape, true, format, texture)?;
        let texel = self.component_type(component);
        let texel_pointer_type = self.builder.type_pointer(super::opcodes::storage::IMAGE, texel);
        let zero = self.builder.constant_u32(0);
        let target = self.builder.value(
            op::IMAGE_TEXEL_POINTER,
            texel_pointer_type,
            &[pointer, coordinate, zero],
        );
        if operation != "load" {
            self.writes_images = true;
        }
        let scope = self.builder.constant_u32(super::memory::SCOPE_DEVICE);
        let relaxed = self.builder.constant_u32(0);
        let lane = |translator: &mut Self, value_id: usize| -> Result<u32, String> {
            let four = translator.as_texel(value_id, component)?;
            Ok(translator.extract(texel, four, 0))
        };
        let answer = match operation {
            "compare_exchange_weak" => {
                let [expected, wanted] = values[..] else {
                    return Err(short());
                };
                // The expected value lies in thread memory; what was there is written over it.
                let kind = self.air_type(wanted)?;
                let held = self.load(expected, kind, false)?;
                let (number, _) = lanes_of(self.module, kind).ok_or_else(short)?;
                let scalar = self.number_type(number);
                let first = self.extract(scalar, held, 0);
                let first = self.lane_bits(first, number);
                let first = self.bitcast(texel, first);
                let desired = lane(self, wanted)?;
                let old = self.builder.value(
                    op::ATOMIC_COMPARE_EXCHANGE,
                    texel,
                    &[target, scope, relaxed, relaxed, desired, first],
                );
                let boolean = self.builder.type_bool();
                let same = self.builder.value(op::INTEGER_EQUAL, boolean, &[old, first]);
                let zeros = self.builder.type_vector(texel, 4);
                let nothing = self.zero(texel);
                let old_vector = self.construct(zeros, &[old, nothing, nothing, nothing]);
                let written = self.value_of_texel(old_vector, kind)?;
                self.store(expected, kind, written, false)?;
                if let Some(result) = result {
                    self.define(result, same);
                }
                return Ok(());
            }
            "load" => self.builder.value(op::ATOMIC_LOAD, texel, &[target, scope, relaxed]),
            "store" => {
                let value = lane(self, *values.first().ok_or_else(short)?)?;
                self.builder.effect(op::ATOMIC_STORE, &[target, scope, relaxed, value]);
                return Ok(());
            }
            _ => {
                let code = atomic_code(operation, component == Component::Signed)
                    .ok_or_else(|| format!("texture operation '{name}' is not supported"))?;
                let value = lane(self, *values.first().ok_or_else(short)?)?;
                self.builder.value(code, texel, &[target, scope, relaxed, value])
            }
        };
        let Some(result) = result else {
            return Ok(());
        };
        let kind = self.air_type(result)?;
        let value = match lanes_of(self.module, kind) {
            Some((_, 4)) => {
                let vector = self.builder.type_vector(texel, 4);
                let nothing = self.zero(texel);
                let four = self.construct(vector, &[answer, nothing, nothing, nothing]);
                self.value_of_texel(four, kind)?
            }
            _ => self.value_of_texel(answer, kind)?,
        };
        self.define(result, value);
        Ok(())
    }
}

/// The instruction of a read-modify-write atomic by AIR's name for it.
pub(super) fn atomic_code(operation: &str, signed: bool) -> Option<u16> {
    Some(match operation {
        "exchange" | "xchg" => op::ATOMIC_EXCHANGE,
        "fetch_add" | "add" => op::ATOMIC_INTEGER_ADD,
        "fetch_sub" | "sub" => op::ATOMIC_INTEGER_SUB,
        "fetch_and" | "and" => op::ATOMIC_AND,
        "fetch_or" | "or" => op::ATOMIC_OR,
        "fetch_xor" | "xor" => op::ATOMIC_XOR,
        "fetch_min" | "min" if signed => op::ATOMIC_SIGNED_MIN,
        "fetch_min" | "min" => op::ATOMIC_UNSIGNED_MIN,
        "fetch_max" | "max" if signed => op::ATOMIC_SIGNED_MAX,
        "fetch_max" | "max" => op::ATOMIC_UNSIGNED_MAX,
        _ => return None,
    })
}
