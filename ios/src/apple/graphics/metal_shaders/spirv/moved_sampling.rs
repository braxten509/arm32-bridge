//! Lookups with a run-time offset, and the levels a shader works out for itself.
//!
//! Vulkan itself takes an offset chosen as the shader runs for gathers only.
//!
//! Used by `sampling`. Uses `sampling`'s `Lookup`, `textures` and `texture_access`.
//!
//! An offset counts texels of the level that is read, so the coordinate is moved by that level's
//! size. A lookup that blends two levels therefore samples each on its own, at a level given
//! outright, and blends them here. Whole-number textures blend nothing and read the nearest level.
//!
//! Main parts, in order: `sample_moved`, the level a lookup reads, then one level's sample.

use super::opcodes::{capability, glsl, op};
use super::sampling::{Lookup, OPERAND_LOD};
use super::textures::{Component, DIM_CUBE};
use super::translator::{Kind, Translator};

/// A lookup to be made with its offset in the coordinate.
pub(super) struct Moved {
    pub coordinate: u32,
    /// Texels, one signed number for each axis.
    pub offset: u32,
    pub reference: Option<u32>,
    pub component: Component,
    /// Whether the shader names the level itself rather than adding to the chosen one.
    pub given_level: bool,
}

impl Translator<'_> {
    /// The colour, or the compared number, of a lookup whose offset moves its coordinate.
    pub(super) fn sample_moved(&mut self, lookup: &Lookup, moved: &Moved) -> Result<u32, String> {
        let level = self.level_read(lookup, moved)?;
        let float = self.builder.type_f32();
        if moved.component != Component::Float {
            let half = self.builder.constant_f32(0.5);
            let raised = self.builder.value(op::FLOAT_ADD, float, &[level, half]);
            let nearest = self.builder.glsl(glsl::FLOOR, float, &[raised]);
            return self.sample_at_level(lookup, moved, nearest);
        }
        let below = self.builder.glsl(glsl::FLOOR, float, &[level]);
        let above = self.builder.glsl(glsl::CEIL, float, &[level]);
        let weight = self.builder.value(op::FLOAT_SUB, float, &[level, below]);
        let first = self.sample_at_level(lookup, moved, below)?;
        let second = self.sample_at_level(lookup, moved, above)?;
        let kind = self.builder.type_of(first);
        let weight = match self.builder.lanes_of(kind) {
            1 => weight,
            lanes => self.construct(kind, &vec![weight; lanes as usize]),
        };
        Ok(self.builder.glsl(glsl::FLOAT_MIX, kind, &[first, second, weight]))
    }

    /// The level the lookup reads, held to those the texture has; it may lie between two.
    fn level_read(&mut self, lookup: &Lookup, moved: &Moved) -> Result<u32, String> {
        let float = self.builder.type_f32();
        let zero = self.builder.constant_f32(0.0);
        let mut level = if let Some((across, down)) = lookup.gradients {
            self.gradient_level(lookup, across, down, moved.coordinate)?
        } else if moved.given_level {
            let given = self.given_float(lookup.level, f32::MIN)?;
            given.ok_or("a level is missing")?
        } else if self.kind == Kind::Fragment {
            let chosen = self.chosen_level(lookup, moved.coordinate, 0)?;
            match self.given_float(lookup.level, 0.0)? {
                Some(bias) => self.builder.value(op::FLOAT_ADD, float, &[chosen, bias]),
                None => chosen,
            }
        } else {
            zero
        };
        if let Some(least) = self.given_float(lookup.least, 0.0)? {
            level = self.builder.glsl(glsl::NUMBER_MAX, float, &[level, least]);
        }
        self.builder.capability(capability::IMAGE_QUERY);
        let word = self.builder.type_u32();
        let image = self.image(lookup.shape, false, super::textures::FORMAT_UNKNOWN, lookup.texture)?;
        let levels = self.builder.value(op::IMAGE_QUERY_LEVELS, word, &[image]);
        let one = self.builder.constant_u32(1);
        let last = self.builder.value(op::INTEGER_SUB, word, &[levels, one]);
        let last = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[last]);
        Ok(self.builder.glsl(glsl::NUMBER_CLAMP, float, &[level, zero, last]))
    }

    /// The level the chip would choose here: rounded as the sampler rounds it (`which` 0), or
    /// as worked out before that (`which` 1).
    pub(super) fn chosen_level(&mut self, lookup: &Lookup, coordinate: u32, which: u32) -> Result<u32, String> {
        self.builder.capability(capability::IMAGE_QUERY);
        let float = self.builder.type_f32();
        let pair = self.builder.type_vector(float, 2);
        // The question takes the place without the array layer.
        let lanes = lookup.shape.place_lanes();
        let place = if lookup.layer.is_none() {
            coordinate
        } else if lanes == 1 {
            self.extract(float, coordinate, 0)
        } else {
            let parts: Vec<u32> = (0..lanes).map(|lane| self.extract(float, coordinate, lane)).collect();
            let kind = self.builder.type_vector(float, lanes);
            self.construct(kind, &parts)
        };
        let (image, _) = self.sampled_image(lookup.shape, lookup.texture, lookup.sampler, false)?;
        let both = self.builder.value(op::IMAGE_QUERY_LOD, pair, &[image, place]);
        Ok(self.extract(float, both, which))
    }

    /// The level that gradients given by the shader ask for.
    pub(super) fn gradient_level(
        &mut self,
        lookup: &Lookup,
        across: usize,
        down: usize,
        coordinate: u32,
    ) -> Result<u32, String> {
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let lanes = lookup.shape.place_lanes();
        let size = self.size_of_texture(lookup.shape, lookup.texture, 0)?;
        let mut longest = self.builder.constant_f32(0.0);
        for gradient in [across, down] {
            let gradient = self.value(gradient)?;
            let scalar = self.builder.scalar_of(self.builder.type_of(gradient));
            let mut squares = self.builder.constant_f32(0.0);
            for lane in 0..lanes {
                let one = match self.builder.lanes_of(self.builder.type_of(gradient)) {
                    1 => gradient,
                    _ => self.extract(scalar, gradient, lane),
                };
                let one = self.as_f32(one);
                let extent = match self.builder.lanes_of(self.builder.type_of(size)) {
                    1 => size,
                    // A cube's sides are all as wide as its first.
                    _ if lookup.shape.dimension == DIM_CUBE => self.extract(word, size, 0),
                    _ => self.extract(word, size, lane),
                };
                let extent = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[extent]);
                let texels = self.builder.value(op::FLOAT_MUL, float, &[one, extent]);
                let square = self.builder.value(op::FLOAT_MUL, float, &[texels, texels]);
                squares = self.builder.value(op::FLOAT_ADD, float, &[squares, square]);
            }
            longest = self.builder.glsl(glsl::NUMBER_MAX, float, &[longest, squares]);
        }
        // Half the logarithm of the square is the logarithm of the length.
        let logarithm = self.builder.glsl(glsl::LOG2, float, &[longest]);
        let half = self.builder.constant_f32(0.5);
        let level = self.builder.value(op::FLOAT_MUL, float, &[logarithm, half]);
        if lookup.shape.dimension != DIM_CUBE {
            return Ok(level);
        }
        // A step along the direction moves a face's texels by half the face's width over the
        // direction's largest number.
        let mut largest = self.builder.constant_f32(0.0);
        for lane in 0..lanes {
            let one = self.extract(float, coordinate, lane);
            let size = self.builder.glsl(glsl::FLOAT_ABS, float, &[one]);
            largest = self.builder.glsl(glsl::NUMBER_MAX, float, &[largest, size]);
        }
        let two = self.builder.constant_f32(2.0);
        let across_face = self.builder.value(op::FLOAT_MUL, float, &[largest, two]);
        let shrink = self.builder.glsl(glsl::LOG2, float, &[across_face]);
        Ok(self.builder.value(op::FLOAT_SUB, float, &[level, shrink]))
    }

    /// One sample of a whole level, the coordinate moved by the offset in that level's texels.
    fn sample_at_level(&mut self, lookup: &Lookup, moved: &Moved, level: u32) -> Result<u32, String> {
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let number = self.builder.value(op::CONVERT_FLOAT_TO_UNSIGNED, word, &[level]);
        let size = self.size_at(lookup.shape, lookup.texture, number)?;
        let lanes = lookup.shape.place_lanes();
        let kind = self.builder.type_of(moved.coordinate);
        let total = self.builder.lanes_of(kind);
        let mut parts = Vec::with_capacity(total as usize);
        for lane in 0..total {
            let mut part = match total {
                1 => moved.coordinate,
                _ => self.extract(float, moved.coordinate, lane),
            };
            if lane < lanes {
                let scalar = self.builder.scalar_of(self.builder.type_of(moved.offset));
                let texels = match self.builder.lanes_of(self.builder.type_of(moved.offset)) {
                    1 => moved.offset,
                    _ => self.extract(scalar, moved.offset, lane),
                };
                let texels = self.builder.value(op::CONVERT_SIGNED_TO_FLOAT, float, &[texels]);
                let extent = match self.builder.lanes_of(self.builder.type_of(size)) {
                    1 => size,
                    _ => self.extract(word, size, lane),
                };
                let extent = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[extent]);
                let step = self.builder.value(op::FLOAT_DIV, float, &[texels, extent]);
                part = self.builder.value(op::FLOAT_ADD, float, &[part, step]);
            }
            parts.push(part);
        }
        let coordinate = match total {
            1 => parts[0],
            _ => self.construct(kind, &parts),
        };
        let compares = moved.reference.is_some();
        let (image, _) = self.sampled_image(lookup.shape, lookup.texture, lookup.sampler, compares)?;
        let texel = self.component_type(moved.component);
        let (code, result) = match moved.reference {
            Some(_) => (op::IMAGE_SAMPLE_DREF_EXPLICIT_LOD, float),
            None => (op::IMAGE_SAMPLE_EXPLICIT_LOD, self.builder.type_vector(texel, 4)),
        };
        let mut operands = vec![image, coordinate];
        operands.extend(moved.reference);
        operands.extend([OPERAND_LOD, level]);
        let color = self.builder.value(code, result, &operands);
        Ok(match (moved.reference.is_none(), lookup.shape.depth) {
            (true, true) => self.extract(float, color, 0),
            _ => color,
        })
    }
}
