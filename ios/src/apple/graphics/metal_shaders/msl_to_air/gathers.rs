//! The gathers SPIRV-Cross writes helpers for: four offsets at once, and swizzled channels.
//!
//! Used by `calls`. Uses `textures`' gathers and `operators`. The helpers take variable argument
//! lists, so they are written out here from what they do, not from their text.
//!
//! Main parts, in order: a gather with four offsets, then a swizzled gather.

use std::collections::HashMap;

use super::super::msl_types::MslExpression;
use super::types::{Scalar, Type};
use super::value::{Lowerer, Operand, Value};

impl Lowerer<'_> {
    /// A gather with an offset of its own for each of the four texels: four gathers, of which
    /// each gives the texel at the offset itself.
    pub(super) fn gather_offsets(&mut self, written: &[MslExpression], compares: bool) -> Result<Operand, String> {
        let [texture, sampler, offsets, rest @ ..] = written else {
            return Err("too little to gather with".to_string());
        };
        // Without a comparison the channel, when given, comes before the coordinates.
        let channel = match rest.first() {
            Some(first) if !compares && self.is_channel(first) => Some(first),
            _ => None,
        };
        // The helpers name what they are given several times; it is worked out once.
        self.scopes.push(HashMap::new());
        let texture = &self.once(texture)?;
        let sampler = &self.once(sampler)?;
        let offsets = &self.once(offsets)?;
        let places = self.all_once(&rest[usize::from(channel.is_some())..])?;
        let method = if compares { "gather_compare" } else { "gather" };
        let mut parts = Vec::with_capacity(4);
        let mut scalar = Scalar::Float;
        for at in 0..4 {
            let offset = MslExpression::Index {
                receiver: Box::new(offsets.clone()),
                index: Box::new(MslExpression::IntLiteral(at.to_string())),
            };
            let mut arguments = vec![sampler.clone()];
            arguments.extend(places.iter().cloned());
            arguments.push(offset);
            arguments.extend(channel.cloned());
            let gathered = self.method(texture, method, &arguments)?;
            let gathered = self.read(gathered)?;
            scalar = gathered.kind.numbers().map_or(scalar, |numbers| numbers.0);
            parts.push(self.lane(&gathered, 3)?.id);
        }
        self.scopes.pop();
        Ok(Operand::Value(self.gather_lanes(scalar, &parts)))
    }

    /// A gather whose channel a swizzle picked while the shader runs may replace: by zero, one or
    /// another channel. The swizzle holds one byte for each channel, zero meaning none.
    pub(super) fn gather_swizzled(&mut self, written: &[MslExpression], compares: bool) -> Result<Operand, String> {
        let [texture, sampler, swizzle, rest @ ..] = written else {
            return Err("too little to gather with".to_string());
        };
        let unsigned = Type::Scalar(Scalar::Uint);
        self.scopes.push(HashMap::new());
        let texture = &self.once(texture)?;
        let sampler = &self.once(sampler)?;
        let swizzle = self.value_of(swizzle)?;
        let swizzle = self.convert(swizzle, &unsigned)?;
        let mut arguments = vec![sampler.clone()];
        let (channel, code, gathered) = if compares {
            arguments.extend(self.all_once(rest)?);
            let gathered = self.gathered(texture, "gather_compare", &arguments)?;
            let mask = self.int_constant(Scalar::Uint, 0xff);
            let code = self.operate("&", swizzle, mask)?;
            (self.int_constant(Scalar::Uint, 0), code, vec![gathered])
        } else {
            let [channel, places @ ..] = rest else {
                return Err("a gather without a channel".to_string());
            };
            let channel = self.value_of(channel)?;
            let channel = self.convert(channel, &unsigned)?;
            arguments.extend(self.all_once(places)?);
            let mut gathered = Vec::with_capacity(4);
            for letter in ["x", "y", "z", "w"] {
                let mut arguments = arguments.clone();
                arguments.push(MslExpression::Ident(format!("component::{letter}")));
                gathered.push(self.gathered(texture, "gather", &arguments)?);
            }
            let eight = self.int_constant(Scalar::Uint, 8);
            let shift = self.operate("*", channel.clone(), eight)?;
            let moved = self.operate(">>", swizzle, shift)?;
            let mask = self.int_constant(Scalar::Uint, 0xff);
            (channel, self.operate("&", moved, mask)?, gathered)
        };
        let kind = gathered[0].kind.clone();
        let Some((scalar, _)) = kind.numbers() else {
            return Err("a gather of what is no vector".to_string());
        };
        // The channel asked for, then what the swizzle says instead.
        let mut result = gathered[0].clone();
        for (at, other) in gathered.iter().enumerate().skip(1) {
            result = self.picked(&channel, at, other, result)?;
        }
        let zero = self.zero_value(&kind);
        let one = self.every_lane(scalar, 4, 1)?;
        if compares {
            // Codes 1, 4, 5 and 6 read nothing from a depth texture, and 2 reads one.
            for number in [1, 4, 5, 6] {
                result = self.picked(&code, number, &zero, result)?;
            }
        } else {
            result = self.picked(&code, 1, &zero, result)?;
            for (at, other) in gathered.iter().enumerate() {
                result = self.picked(&code, at + 3, other, result)?;
            }
        }
        self.scopes.pop();
        Ok(Operand::Value(self.picked(&code, 2, &one, result)?))
    }

    /// A name for an argument's value, so that writing it again does not run it again.
    fn once(&mut self, written: &MslExpression) -> Result<MslExpression, String> {
        if matches!(written, MslExpression::InitializerList(_)) {
            return Ok(written.clone());
        }
        let operand = self.expression(written, None)?;
        // No shader can write this name itself.
        let name = format!("#{}", self.scopes.last().map_or(0, HashMap::len));
        self.declare(&name, operand);
        Ok(MslExpression::Ident(name))
    }

    fn all_once(&mut self, written: &[MslExpression]) -> Result<Vec<MslExpression>, String> {
        written.iter().map(|item| self.once(item)).collect()
    }

    fn gathered(
        &mut self,
        texture: &MslExpression,
        method: &str,
        arguments: &[MslExpression],
    ) -> Result<Value, String> {
        let gathered = self.method(texture, method, arguments)?;
        self.read(gathered)
    }

    /// `other` when `chosen` is `number`, else `result`.
    fn picked(&mut self, chosen: &Value, number: usize, other: &Value, result: Value) -> Result<Value, String> {
        let number = self.int_constant(Scalar::Uint, number as i64);
        let same = self.compare_values("==", chosen.clone(), number)?;
        let type_index = self.builder.value_type(&result.kind);
        let id = self.body.select(type_index, same.id, other.id, result.id);
        Ok(Value::new(id, result.kind))
    }
}
