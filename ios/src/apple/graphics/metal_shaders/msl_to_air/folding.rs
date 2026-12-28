//! Whole numbers known before a shader runs, worked out with their C types.
//!
//! Used by `resolve` for lengths and template arguments, and by the writers for branches and cases.
//! Uses `resolve` and `types`. A number keeps its width and sign through every operator and cast,
//! and floats are left to the shader, so that what is decided here is what running would decide.
//!
//! Main parts, in order: `Constant`, the numbers of an expression, names, then the operators.

use super::super::msl_parser::expression_from_text;
use super::super::msl_templates::type_from_text;
use super::super::msl_types::{AddressSpace, MslExpression, MslType};
use super::resolve::{Bindings, Bound, Resolver, DEEPEST};
use super::types::{Scalar, Type};

/// A whole number or truth value of a known type. The value lies in the type's range.
#[derive(Clone, Copy)]
pub(super) struct Constant {
    pub(super) scalar: Scalar,
    pub(super) value: i128,
}

impl Constant {
    /// A number as a type holds it: cut to the width, then read with the type's sign.
    pub(super) fn new(scalar: Scalar, value: i128) -> Self {
        let value = match scalar {
            Scalar::Bool => i128::from(value != 0),
            _ => {
                let unused = 128 - scalar.bits();
                match scalar.is_signed() {
                    true => (value << unused) >> unused,
                    false => ((value as u128) << unused >> unused) as i128,
                }
            }
        };
        Self { scalar, value }
    }

    fn truth(value: bool) -> Self {
        Self::new(Scalar::Bool, i128::from(value))
    }

    fn converted(self, scalar: Scalar) -> Self {
        Self::new(scalar, self.value)
    }
}

/// The whole-number or truth type a type is, if it is one.
fn whole_type(kind: &Type) -> Option<Scalar> {
    match kind {
        Type::Scalar(scalar) if !scalar.is_float() => Some(*scalar),
        _ => None,
    }
}

impl Resolver<'_> {
    pub(super) fn number_from_text(&mut self, text: &str, names: &Bindings) -> Option<i64> {
        let text = text.trim();
        if let Some(number) = integer_from_text(text) {
            return Some(number.0);
        }
        let read = expression_from_text(text)?;
        self.number(&read, names, 0)
    }

    /// The value of an expression made of numbers, constants and template names, as its bits.
    pub(super) fn number(&mut self, expression: &MslExpression, names: &Bindings, depth: usize) -> Option<i64> {
        Some(self.constant_of(expression, names, depth)?.value as i64)
    }

    /// The same, with the type C gives the expression.
    fn constant_of(&mut self, expression: &MslExpression, names: &Bindings, depth: usize) -> Option<Constant> {
        use MslExpression as E;
        if depth > DEEPEST {
            return None;
        }
        Some(match expression {
            E::IntLiteral(text) => {
                let (value, scalar) = integer_from_text(text)?;
                Constant::new(scalar, i128::from(value))
            }
            E::BoolLiteral(value) => Constant::truth(*value),
            E::Ident(name) => self.named_constant(name, names, depth)?,
            E::Unary { operator, operand, .. } => {
                let value = self.constant_of(operand, names, depth + 1)?;
                let raised = value.converted(value.scalar.promoted());
                match operator.as_str() {
                    "-" => Constant::new(raised.scalar, raised.value.wrapping_neg()),
                    "+" => raised,
                    "!" => Constant::truth(value.value == 0),
                    "~" => Constant::new(raised.scalar, !raised.value),
                    _ => return None,
                }
            }
            E::Binary { operator, left, right } => {
                let left = self.constant_of(left, names, depth + 1)?;
                // What decides `&&` or `||` alone need not have a second half that can be had.
                match operator.as_str() {
                    "&&" if left.value == 0 => return Some(Constant::truth(false)),
                    "||" if left.value != 0 => return Some(Constant::truth(true)),
                    _ => {}
                }
                let right = self.constant_of(right, names, depth + 1)?;
                combined(operator, left, right)?
            }
            E::Ternary {
                condition,
                then_expression,
                else_expression,
            } => {
                let condition = self.constant_of(condition, names, depth + 1)?;
                let (chosen, other) = match condition.value {
                    0 => (else_expression, then_expression),
                    _ => (then_expression, else_expression),
                };
                let chosen = self.constant_of(chosen, names, depth + 1)?;
                // Both sides give the answer its type, as far as the other one can be worked out.
                match self.constant_of(other, names, depth + 1) {
                    Some(other) if other.scalar != chosen.scalar => {
                        chosen.converted(chosen.scalar.meeting(other.scalar))
                    }
                    _ => chosen,
                }
            }
            E::Cast {
                target_type,
                expression,
            } if !target_type.is_reference && !target_type.is_pointer => {
                let scalar = self.whole_type_of(target_type, names)?;
                self.constant_of(expression, names, depth + 1)?.converted(scalar)
            }
            E::Call { callee, arguments, .. } if callee == "sizeof" || callee == "alignof" => {
                let [E::Ident(wanted)] = arguments.as_slice() else {
                    return None;
                };
                let written = type_from_text(wanted);
                let kind = self.resolve(&written, AddressSpace::None, names).ok()?;
                let number = if callee == "sizeof" { kind.size() } else { kind.align() };
                Constant::new(Scalar::Ulong, i128::from(number))
            }
            E::Call { callee, arguments, .. } if callee == "is_function_constant_defined" => {
                let [E::Ident(wanted)] = arguments.as_slice() else {
                    return None;
                };
                let mut constants = self.program.constants.iter();
                let found = constants.find(|item| item.constant.name == *wanted)?;
                Constant::truth(found.given.is_some())
            }
            _ => return None,
        })
    }

    fn whole_type_of(&mut self, written: &MslType, names: &Bindings) -> Option<Scalar> {
        whole_type(&self.resolve(written, AddressSpace::None, names).ok()?)
    }

    /// A template's number, a function constant, or a whole-number constant of the program.
    fn named_constant(&mut self, name: &str, names: &Bindings, depth: usize) -> Option<Constant> {
        match names.get(name) {
            Some(&Bound::Number(number)) => {
                let scalar = match i32::try_from(number) {
                    Ok(_) => Scalar::Int,
                    Err(_) => Scalar::Long,
                };
                return Some(Constant::new(scalar, i128::from(number)));
            }
            Some(Bound::Type(_)) => return None,
            None => {}
        }
        let program = self.program;
        if let Some(constant) = program.constants.iter().find(|item| item.constant.name == name) {
            let scalar = self.whole_type_of(&constant.value_type, &Bindings::new())?;
            let bytes = constant.given.as_deref().unwrap_or_default();
            let mut whole = [0u8; 8];
            let length = bytes.len().min(scalar.bytes() as usize);
            whole[..length].copy_from_slice(&bytes[..length]);
            return Some(Constant::new(scalar, i128::from(u64::from_le_bytes(whole))));
        }
        if let Some(&known) = self.folded.get(name) {
            return Some(known);
        }
        if self.folding.iter().any(|item| item == name) {
            return None;
        }
        let global = program.globals.iter().rev().find(|item| item.name == name)?;
        let value = global.initializer.as_ref()?;
        // A program's constant sees the program's names only; an `auto` one takes its value's type.
        let empty = Bindings::new();
        let written = match global.value_type.name.as_str() {
            "auto" => None,
            _ => Some(self.whole_type_of(&global.value_type, &empty)?),
        };
        self.folding.push(name.to_string());
        let value = self.constant_of(value, &empty, depth + 1);
        self.folding.pop();
        let value = value?;
        let value = value.converted(written.unwrap_or(value.scalar));
        self.folded.insert(name.to_string(), value);
        Some(value)
    }
}

/// A binary operator on two numbers, raised to the type C works it in.
fn combined(operator: &str, left: Constant, right: Constant) -> Option<Constant> {
    if matches!(operator, "&&" | "||") {
        let (left, right) = (left.value != 0, right.value != 0);
        return Some(Constant::truth(match operator {
            "&&" => left && right,
            _ => left || right,
        }));
    }
    let shift = matches!(operator, "<<" | ">>");
    let scalar = match shift {
        true => left.scalar.promoted(),
        false => left.scalar.meeting(right.scalar),
    };
    let one = left.converted(scalar).value;
    let two = match shift {
        true => right.value,
        false => right.converted(scalar).value,
    };
    let answer = |value: i128| Some(Constant::new(scalar, value));
    let places = u32::try_from(two).ok().filter(|&places| places < scalar.bits());
    match operator {
        "+" => answer(one.wrapping_add(two)),
        "-" => answer(one.wrapping_sub(two)),
        "*" => answer(one.wrapping_mul(two)),
        "/" => answer(one.checked_div(two)?),
        "%" => answer(one.checked_rem(two)?),
        "<<" => answer(one.wrapping_shl(places?)),
        ">>" => answer(one >> places?),
        "&" => answer(one & two),
        "|" => answer(one | two),
        "^" => answer(one ^ two),
        "==" => Some(Constant::truth(one == two)),
        "!=" => Some(Constant::truth(one != two)),
        "<" => Some(Constant::truth(one < two)),
        "<=" => Some(Constant::truth(one <= two)),
        ">" => Some(Constant::truth(one > two)),
        ">=" => Some(Constant::truth(one >= two)),
        _ => None,
    }
}

/// A whole number literal's value, and its kind by its suffix and size.
pub(super) fn integer_from_text(text: &str) -> Option<(i64, Scalar)> {
    let text = text.trim().replace('\'', "");
    let digits = text.trim_end_matches(['u', 'U', 'l', 'L', 'z', 'Z']);
    let suffix = text[digits.len()..].to_ascii_lowercase();
    let (negative, digits) = match digits.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, digits),
    };
    let (digits, radix) = match digits.get(..2) {
        Some("0x" | "0X") => (&digits[2..], 16),
        Some("0b" | "0B") => (&digits[2..], 2),
        _ if digits.len() > 1 && digits.starts_with('0') => (&digits[1..], 8),
        _ => (digits, 10),
    };
    let value = u64::from_str_radix(digits, radix).ok()?;
    let unsigned = suffix.contains('u');
    let long = suffix.contains('l') || suffix.contains('z') || value > u64::from(u32::MAX);
    let kind = match (long, unsigned) {
        (true, true) => Scalar::Ulong,
        (true, false) => Scalar::Long,
        (false, true) => Scalar::Uint,
        (false, false) if value <= i32::MAX as u64 => Scalar::Int,
        (false, false) => Scalar::Uint,
    };
    let value = value as i64;
    Some((if negative { value.wrapping_neg() } else { value }, kind))
}
