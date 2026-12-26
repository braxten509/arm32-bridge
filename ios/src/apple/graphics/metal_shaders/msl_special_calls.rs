//! Calls of Metal functions that do more than give back a value.
//!
//! These are atomics, and those that fill in a second answer. Used by `msl_expressions.rs`. Uses
//! `msl_scope`, `msl_types`, `glsl_shapes` and `air_math`.
//!
//! Main parts, in order: `atomic`, the memory word it works on, and `special_call`.

use super::air_math::split_number;
use super::glsl_shapes::{Scalar, Shape};
use super::msl_scope::{convert, Term, Translator};
use super::msl_types::MslExpression;
use super::ShaderStage;

impl Translator<'_> {
    /// `atomic_fetch_add_explicit(address, value, order)` and its like, on whole numbers.
    pub(super) fn atomic(&mut self, name: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        if self.stage != ShaderStage::Compute {
            return Err("atomics outside a compute shader are not supported".to_string());
        }
        let unsupported = || format!("'{name}' is not supported");
        let address = arguments.first().ok_or_else(unsupported)?;
        let (word, held, shape) = self.atomic_word(address)?;
        let operation = name.trim_start_matches("atomic_").trim_end_matches("_explicit");
        let answer = self.temporary();
        let result = Shape::Scalar(held);
        if operation == "load" {
            self.pending.push(format!("{} = {word};", result.declare(&answer)));
            return convert(answer, &result, &shape).map(|text| Term::value(text, shape));
        }
        if operation.starts_with("compare_exchange") {
            let [_, expected, wanted, ..] = arguments else {
                return Err(unsupported());
            };
            let Term::Value {
                text: expected,
                shape: expected_shape,
                assignable: true,
            } = self.expression(expected)?
            else {
                return Err(unsupported());
            };
            let known = convert(expected.clone(), &expected_shape, &result)?;
            let wanted = self.value_as(wanted, &shape)?;
            let wanted = convert(wanted, &shape, &result)?;
            let declared = result.declare(&answer);
            self.pending
                .push(format!("{declared} = atomicCompSwap({word}, {known}, {wanted});"));
            let same = self.temporary();
            self.pending.push(format!("bool {same} = {answer} == {known};"));
            let found = convert(answer, &result, &expected_shape)?;
            self.pending.push(format!("{expected} = {found};"));
            return Ok(Term::value(same, Shape::Scalar(Scalar::Bool)));
        }
        let given = arguments.get(1).ok_or_else(unsupported)?;
        let given = self.value_as(given, &shape)?;
        let mut given = convert(given, &shape, &result)?;
        let is_signed = shape.base() == Some(Scalar::Int);
        let function = match operation.trim_start_matches("fetch_") {
            "add" => "atomicAdd",
            "sub" => {
                // Whole numbers wrap around, so adding the negative takes away.
                given = format!("(~({given}) + {})", if held == Scalar::Uint { "1u" } else { "1" });
                "atomicAdd"
            }
            "min" | "max" if is_signed && held == Scalar::Uint => return Err(unsupported()),
            "min" => "atomicMin",
            "max" => "atomicMax",
            "and" => "atomicAnd",
            "or" => "atomicOr",
            "xor" => "atomicXor",
            "exchange" | "store" => "atomicExchange",
            _ => return Err(unsupported()),
        };
        let declared = result.declare(&answer);
        self.pending.push(format!("{declared} = {function}({word}, {given});"));
        convert(answer, &result, &shape).map(|text| Term::value(text, shape))
    }

    /// The memory an atomic works on, the kind it is kept as, and the kind the shader sees.
    fn atomic_word(&mut self, address: &MslExpression) -> Result<(String, Scalar, Shape), String> {
        let whole = |shape: &Shape| matches!(shape, Shape::Scalar(Scalar::Int | Scalar::Uint));
        match self.expression(address)? {
            Term::Place { buffer, offset, shape }
            | Term::Pointer {
                buffer,
                offset,
                element: shape,
            } if whole(&shape) => {
                if !self.buffers[buffer].writable {
                    return Err("writing to a read-only buffer".to_string());
                }
                self.touch(buffer, &offset, &shape);
                Ok((self.buffers[buffer].words.word(&offset), Scalar::Uint, shape))
            }
            Term::Value {
                text,
                shape,
                assignable: true,
            } if whole(&shape) => {
                let held = shape.base().unwrap_or(Scalar::Uint);
                Ok((text, held, shape))
            }
            _ => Err("this kind of atomic is not supported".to_string()),
        }
    }

    /// The functions with a second answer (`modf`, `sincos`, `frexp`), and SPIRV-Cross's own cast.
    pub(super) fn special_call(&mut self, name: &str, arguments: &[MslExpression]) -> Result<Option<Term>, String> {
        match (name, arguments) {
            ("spvDepthCast", [texture]) => {
                let Term::Texture { name, mut texture } = self.expression(texture)? else {
                    return Err("'spvDepthCast' needs a texture".to_string());
                };
                texture.depth = true;
                Ok(Some(Term::Texture { name, texture }))
            }
            ("modf" | "sincos" | "frexp", [value, second]) => {
                let (value, shape) = self.value_of(value)?;
                let Term::Value {
                    text: target,
                    shape: target_shape,
                    assignable: true,
                } = self.expression(second)?
                else {
                    return Err(format!("'{name}' needs a local variable"));
                };
                let held = self.temporary();
                self.pending.push(format!("{} = {value};", shape.declare(&held)));
                let (first, second) = split_number(name, &shape, &held).ok_or("this split is not supported")?;
                self.pending
                    .push(format!("{target} = {}({second});", target_shape.glsl()));
                Ok(Some(Term::value(format!("({first})"), shape)))
            }
            _ => Ok(None),
        }
    }
}
