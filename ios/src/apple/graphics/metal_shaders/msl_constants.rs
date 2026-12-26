//! Whole-number constants an MSL source names, and the ones a game sets when it asks for a function.
//!
//! Used by `msl_parser.rs`, since attribute indices may name a constant: newer Unity shaders pick
//! their color target with `color(rp_output_remap_0)`, worked out from a function constant.
//! Uses `glsl_shapes`, `msl_types` and `FunctionConstant`.
//!
//! Main parts, in order: `Parser::declare_function_constant`, `Parser::constant_value`, and the
//! number a value's bytes make.

use super::glsl_shapes::Shape;
use super::msl_parser::Parser;
use super::msl_types::{MslAttribute, MslExpression, MslFunctionConstant, MslProgram, MslType};
use super::FunctionConstant;

impl Parser<'_> {
    /// Keeps a `[[function_constant(N)]]` with the value the game gave; tells whether it is one.
    pub(super) fn declare_function_constant(
        &mut self,
        program: &mut MslProgram,
        value_type: &MslType,
        name: &str,
        attributes: &[MslAttribute],
    ) -> bool {
        let index = attributes.iter().find_map(|attribute| match attribute {
            MslAttribute::FunctionConstant(index) => Some(*index),
            _ => None,
        });
        let Some(index) = index else { return false };
        let shape = Shape::parse(&value_type.name);
        let constant = FunctionConstant {
            name: name.to_string(),
            type_name: value_type.name.trim_end_matches("32_t").to_string(),
            index,
        };
        let given = self.given.bytes(&constant).map(<[u8]>::to_vec);
        let number = shape.and_then(|shape| whole_number(&shape, given.as_deref().unwrap_or_default()));
        if let Some(number) = number {
            self.constants.insert(name.to_string(), number);
        }
        program.constants.push(MslFunctionConstant {
            constant,
            value_type: value_type.clone(),
            given,
        });
        true
    }

    /// Evaluates the simple integer constants used for enum values and attribute indices.
    pub(super) fn constant_value(&self, expression: &MslExpression) -> Option<i64> {
        match expression {
            MslExpression::IntLiteral(text) => {
                let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
                match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
                    Some(hex) => i64::from_str_radix(hex, 16).ok(),
                    None => digits.parse().ok(),
                }
            }
            MslExpression::Ident(name) => self.constants.get(name).copied(),
            MslExpression::Binary { operator, left, right } => {
                let (left, right) = (self.constant_value(left)?, self.constant_value(right)?);
                match operator.as_str() {
                    "+" => left.checked_add(right),
                    "-" => left.checked_sub(right),
                    "*" => left.checked_mul(right),
                    "<<" => left.checked_shl(u32::try_from(right).ok()?),
                    ">>" => left.checked_shr(u32::try_from(right).ok()?),
                    "|" => Some(left | right),
                    "&" => Some(left & right),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The number that the bytes of a single whole value make; missing bytes count as zero.
fn whole_number(shape: &Shape, bytes: &[u8]) -> Option<i64> {
    let kind = shape.base().filter(|kind| shape.lanes() == 1 && !kind.is_float())?;
    let size = kind.size() as usize;
    let mut whole = [0u8; 8];
    for (place, byte) in whole.iter_mut().zip(bytes.iter().take(size)) {
        *place = *byte;
    }
    let number = i64::from_le_bytes(whole);
    let unused = 64 - 8 * size as u32;
    let signed = !kind.is_unsigned();
    Some(if signed { (number << unused) >> unused } else { number })
}
