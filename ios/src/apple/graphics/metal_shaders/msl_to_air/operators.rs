//! Arithmetic, comparisons and the unary operators on numbers, vectors, matrices and pointers.
//!
//! Used by `expressions` and the standard library. Uses `value` and `convert`. A matrix is worked
//! column by column, as Apple's compiler writes it.
//!
//! Main parts, in order: LLVM's codes, `operate`, matrices, pointers, comparisons and signs.

use super::convert::Known;
use super::types::{Scalar, Type};
use super::value::{Lowerer, Value};

/// LLVM's codes for casts.
pub(super) const TRUNCATE: u64 = 0;
pub(super) const ZERO_EXTEND: u64 = 1;
pub(super) const SIGN_EXTEND: u64 = 2;
pub(super) const POINTER_TO_NUMBER: u64 = 9;
pub(super) const NUMBER_TO_POINTER: u64 = 10;
pub(super) const BITCAST: u64 = 11;

/// LLVM's codes for comparisons of whole numbers; floats have their own below them.
pub(super) const EQUAL: u64 = 32;
pub(super) const NOT_EQUAL: u64 = 33;
pub(super) const FLOAT_NOT_EQUAL: u64 = 14;

/// The code of a binary operation, by whether its numbers are floats and signed.
fn binary_code(symbol: &str, scalar: Scalar) -> Option<u64> {
    let (float, signed) = (scalar.is_float(), scalar.is_signed());
    Some(match symbol {
        "+" => 0,
        "-" => 1,
        "*" => 2,
        "/" if float || signed => 4,
        "/" => 3,
        "%" if float => 6,
        "%" if signed => 6,
        "%" => 5,
        "<<" if !float => 7,
        ">>" if !float && signed => 9,
        ">>" if !float => 8,
        "&" if !float => 10,
        "|" if !float => 11,
        "^" if !float => 12,
        _ => return None,
    })
}

fn compare_code(symbol: &str, scalar: Scalar) -> Option<u64> {
    if scalar.is_float() {
        return Some(match symbol {
            "==" => 1,
            "!=" => FLOAT_NOT_EQUAL,
            ">" => 2,
            ">=" => 3,
            "<" => 4,
            "<=" => 5,
            _ => return None,
        });
    }
    let signed = scalar.is_signed();
    Some(match symbol {
        "==" => EQUAL,
        "!=" => NOT_EQUAL,
        ">" if signed => 38,
        ">=" if signed => 39,
        "<" if signed => 40,
        "<=" if signed => 41,
        ">" => 34,
        ">=" => 35,
        "<" => 36,
        "<=" => 37,
        _ => return None,
    })
}

/// The answer of an operator on two numbers, where it can be had without running the shader.
fn folded(symbol: &str, scalar: Scalar, one: Known, two: Known) -> Option<Known> {
    Some(match (one, two) {
        (Known::Float(one), Known::Float(two)) => {
            let (one, two) = (one as f32, two as f32);
            Known::Float(f64::from(match symbol {
                "+" => one + two,
                "-" => one - two,
                "*" => one * two,
                "/" => one / two,
                _ => return None,
            }))
        }
        // Both are read with the type's sign already, so one rule serves signed and unsigned.
        (Known::Whole(one), Known::Whole(two)) => {
            let places = u32::try_from(two).ok().filter(|&places| places < scalar.bits());
            Known::Whole(match symbol {
                "+" => one.wrapping_add(two),
                "-" => one.wrapping_sub(two),
                "*" => one.wrapping_mul(two),
                "/" => one.checked_div(two)?,
                "%" => one.checked_rem(two)?,
                "<<" => one.wrapping_shl(places?),
                ">>" => one >> places?,
                "|" => one | two,
                "&" => one & two,
                "^" => one ^ two,
                _ => return None,
            })
        }
        _ => return None,
    })
}

impl Lowerer<'_> {
    /// The kind two operands of an operator are brought to.
    pub(super) fn meeting_type(&mut self, left: &Type, right: &Type) -> Result<Type, String> {
        if left == right && !matches!(left, Type::Packed(..)) {
            return Ok(left.clone());
        }
        match (left.numbers(), right.numbers()) {
            (Some((one, count)), Some((two, other))) => {
                // A vector's kind of number wins over a scalar's.
                let scalar = match (count, other) {
                    (1, 1) => one.meeting(two),
                    (1, _) => two,
                    _ => one,
                };
                Ok(Type::vector(scalar, count.max(other)))
            }
            _ if matches!(left, Type::Pointer(..)) => Ok(left.clone()),
            _ if matches!(right, Type::Pointer(..)) => Ok(right.clone()),
            _ if left.loaded() == right.loaded() => Ok(left.loaded()),
            _ => Err(format!(
                "'{}' and '{}' do not go together",
                left.metal_name(),
                right.metal_name()
            )),
        }
    }

    pub(super) fn operate(&mut self, symbol: &str, left: Value, right: Value) -> Result<Value, String> {
        if matches!(left.kind, Type::Matrix(..)) || matches!(right.kind, Type::Matrix(..)) {
            return self.matrix_operation(symbol, left, right);
        }
        if matches!(left.kind, Type::Pointer(..)) || matches!(right.kind, Type::Pointer(..)) {
            return self.pointer_operation(symbol, left, right);
        }
        let (Some((one, count)), Some((two, other))) = (left.kind.numbers(), right.kind.numbers()) else {
            return Err(format!(
                "'{symbol}' on '{}' and '{}'",
                left.kind.metal_name(),
                right.kind.metal_name()
            ));
        };
        let lanes = count.max(other);
        let scalar = match (symbol, count, other) {
            ("<<" | ">>", 1, 1) => one.promoted(),
            ("<<" | ">>", 1, _) => two,
            ("<<" | ">>", ..) => one,
            ("&" | "|" | "^", _, _) if one == Scalar::Bool && two == Scalar::Bool => Scalar::Bool,
            (_, 1, 1) => one.meeting(two),
            (_, 1, _) => two,
            _ => one,
        };
        let kind = Type::vector(scalar, lanes);
        let left = self.convert(left, &kind)?;
        let right = self.convert(right, &kind)?;
        let code = binary_code(symbol, scalar).ok_or_else(|| format!("'{symbol}' on '{}'", kind.metal_name()))?;
        if let (Some(one), Some(two)) = (self.known(&left), self.known(&right)) {
            if let Some(number) = folded(symbol, scalar, one, two) {
                return Ok(self.known_constant(scalar, number));
            }
        }
        let type_index = self.builder.value_type(&kind);
        let id = self.body.binary(type_index, code, left.id, right.id);
        Ok(Value::new(id, kind))
    }

    fn matrix_operation(&mut self, symbol: &str, left: Value, right: Value) -> Result<Value, String> {
        match (left.kind.clone(), right.kind.clone(), symbol) {
            (Type::Matrix(scalar, columns, rows), Type::Vector(_, length), "*") if length == columns => {
                let vector = self.convert(right, &Type::Vector(scalar, columns))?;
                self.matrix_by_vector(&left, &vector, scalar, columns, rows)
            }
            (Type::Vector(_, length), Type::Matrix(scalar, columns, rows), "*") if length == rows => {
                let vector = self.convert(left, &Type::Vector(scalar, rows))?;
                let parts = (0..columns)
                    .map(|column| {
                        let column = self.column(&right, column)?;
                        Ok(self.dot(&vector, &column)?.id)
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.gather_lanes(scalar, &parts))
            }
            (Type::Matrix(scalar, inner, rows), Type::Matrix(_, columns, length), "*") if length == inner => {
                let parts = (0..columns)
                    .map(|column| {
                        let column = self.column(&right, column)?;
                        self.matrix_by_vector(&left, &column, scalar, inner, rows)
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.matrix(scalar, &parts, rows))
            }
            (Type::Matrix(scalar, columns, rows), Type::Matrix(..), "+" | "-") if left.kind == right.kind => {
                let parts = (0..columns)
                    .map(|column| {
                        let (one, two) = (self.column(&left, column)?, self.column(&right, column)?);
                        self.operate(symbol, one, two)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.matrix(scalar, &parts, rows))
            }
            (Type::Matrix(scalar, columns, rows), _, "*" | "/") if right.kind.numbers().is_some_and(|n| n.1 == 1) => {
                let number = self.convert(right, &Type::Scalar(scalar))?;
                let number = self.splat(&number, rows)?;
                let parts = (0..columns)
                    .map(|column| {
                        let column = self.column(&left, column)?;
                        self.operate(symbol, column, number.clone())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.matrix(scalar, &parts, rows))
            }
            (_, Type::Matrix(scalar, columns, rows), "*")
                if left.kind.numbers().is_some_and(|numbers| numbers.1 == 1) =>
            {
                let number = self.convert(left, &Type::Scalar(scalar))?;
                let number = self.splat(&number, rows)?;
                let parts = (0..columns)
                    .map(|column| {
                        let column = self.column(&right, column)?;
                        self.operate("*", column, number.clone())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.matrix(scalar, &parts, rows))
            }
            (one, two, _) => Err(format!(
                "'{symbol}' on '{}' and '{}'",
                one.metal_name(),
                two.metal_name()
            )),
        }
    }

    /// The columns each scaled by the vector's lane and added up.
    fn matrix_by_vector(
        &mut self,
        matrix: &Value,
        vector: &Value,
        scalar: Scalar,
        columns: u32,
        rows: u32,
    ) -> Result<Value, String> {
        let mut total: Option<Value> = None;
        for column in 0..columns {
            let number = self.lane(vector, column)?;
            let number = self.splat(&number, rows)?;
            let part = self.column(matrix, column)?;
            total = Some(match total {
                None => self.operate("*", part, number)?,
                Some(sum) => {
                    let kind = Type::vector(scalar, rows);
                    let name = format!("air.fast_fma.v{rows}{}", scalar.builtin_name());
                    self.builtin(&name, &kind, &[&part, &number, &sum])
                }
            });
        }
        total.ok_or_else(|| "a matrix without columns".to_string())
    }

    /// A call of an `air.*` builtin that gives a value of `kind`.
    pub(super) fn builtin(&mut self, name: &str, kind: &Type, arguments: &[&Value]) -> Value {
        let type_index = self.builder.value_type(kind);
        let arguments = arguments.iter().map(|value| value.id).collect();
        let id = self.body.call(Some(type_index), name, arguments).unwrap_or_default();
        Value::new(id, kind.loaded())
    }

    pub(super) fn dot(&mut self, one: &Value, two: &Value) -> Result<Value, String> {
        let Some((scalar, count)) = one.kind.numbers() else {
            return Err("'dot' of what is no vector".to_string());
        };
        if !scalar.is_float() {
            let product = self.operate("*", one.clone(), two.clone())?;
            let mut total = self.lane(&product, 0)?;
            for lane in 1..count {
                let next = self.lane(&product, lane)?;
                total = self.operate("+", total, next)?;
            }
            return Ok(total);
        }
        if count == 1 {
            return self.operate("*", one.clone(), two.clone());
        }
        let name = format!("air.dot.v{count}{}", scalar.builtin_name());
        Ok(self.builtin(&name, &Type::Scalar(scalar), &[one, two]))
    }

    fn pointer_operation(&mut self, symbol: &str, left: Value, right: Value) -> Result<Value, String> {
        match (&left.kind, &right.kind, symbol) {
            (Type::Pointer(to, _), Type::Pointer(..), "-") => {
                let size = to.size().max(1);
                let long = Type::Scalar(Scalar::Long);
                let one = self.convert(left.clone(), &long)?;
                let two = self.convert(right, &long)?;
                let bytes = self.operate("-", one, two)?;
                let size = self.int_constant(Scalar::Long, size as i64);
                self.operate("/", bytes, size)
            }
            (Type::Pointer(..), _, "+" | "-") => self.moved_pointer(&left, right, symbol == "-"),
            (_, Type::Pointer(..), "+") => self.moved_pointer(&right, left, false),
            _ => Err(format!("'{symbol}' on a pointer")),
        }
    }

    fn moved_pointer(&mut self, pointer: &Value, by: Value, backwards: bool) -> Result<Value, String> {
        let wide = match by.kind.numbers() {
            Some((scalar, 1)) if scalar.is_signed() => Scalar::Long,
            Some((_, 1)) => Scalar::Ulong,
            _ => return Err("a pointer moved by what is no number".to_string()),
        };
        let mut steps = self.convert(by, &Type::Scalar(wide))?;
        if backwards {
            steps = self.signed_value("-", steps)?;
        }
        let place = self.pointed(pointer, steps.id)?;
        Ok(Value::new(place.address, pointer.kind.clone()))
    }

    pub(super) fn compare_values(&mut self, symbol: &str, left: Value, right: Value) -> Result<Value, String> {
        let mut kind = self.meeting_type(&left.kind, &right.kind)?;
        let (mut left, mut right) = (left, right);
        if matches!(kind, Type::Pointer(..)) {
            kind = Type::Scalar(Scalar::Ulong);
        }
        let Some((scalar, count)) = kind.numbers() else {
            return Err(format!("'{symbol}' on '{}'", kind.metal_name()));
        };
        left = self.convert(left, &kind)?;
        right = self.convert(right, &kind)?;
        let code = compare_code(symbol, scalar).ok_or_else(|| format!("'{symbol}' is no comparison"))?;
        let result = Type::vector(Scalar::Bool, count);
        let type_index = self.builder.value_type(&result);
        let id = self.body.compare(type_index, code, left.id, right.id);
        Ok(Value::new(id, result))
    }

    /// `-x`, `+x`, `!x` and `~x`.
    pub(super) fn signed_value(&mut self, operator: &str, value: Value) -> Result<Value, String> {
        if let Type::Matrix(scalar, columns, rows) = value.kind {
            let parts = (0..columns)
                .map(|column| {
                    let column = self.column(&value, column)?;
                    self.signed_value(operator, column)
                })
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(self.matrix(scalar, &parts, rows));
        }
        let Some((scalar, count)) = value.kind.numbers() else {
            return Err(format!("'{operator}' on '{}'", value.kind.metal_name()));
        };
        match operator {
            "!" => {
                let kind = Type::vector(Scalar::Bool, count);
                let value = self.convert(value, &kind)?;
                let yes = self.every_lane(Scalar::Bool, count, 1)?;
                self.operate("^", value, yes)
            }
            "~" => {
                let kind = Type::vector(scalar.promoted_alone_kind(count), count);
                let value = self.convert(value, &kind)?;
                let (scalar, _) = kind.numbers().unwrap_or((Scalar::Int, 1));
                let ones = self.every_lane(scalar, count, -1)?;
                self.operate("^", value, ones)
            }
            "+" => {
                let kind = Type::vector(scalar.promoted_alone_kind(count), count);
                self.convert(value, &kind)
            }
            "-" => {
                let kind = Type::vector(scalar.promoted_alone_kind(count), count);
                let value = self.convert(value, &kind)?;
                let (scalar, _) = kind.numbers().unwrap_or((Scalar::Int, 1));
                let type_index = self.builder.value_type(&kind);
                match self.known(&value) {
                    Some(Known::Whole(number)) => return Ok(self.int_constant(scalar, number.wrapping_neg() as i64)),
                    Some(Known::Float(number)) => return Ok(self.float_constant(scalar, -number as f32)),
                    None => {}
                }
                if scalar.is_float() {
                    let id = self.body.negate(type_index, value.id);
                    return Ok(Value::new(id, kind));
                }
                let zero = self.builder.zero(type_index);
                let id = self.body.binary(type_index, 1, zero, value.id);
                Ok(Value::new(id, kind))
            }
            other => Err(format!("the operator '{other}' is not supported")),
        }
    }

    pub(super) fn every_lane(&mut self, scalar: Scalar, count: u32, number: i64) -> Result<Value, String> {
        let one = self.int_constant(scalar, number);
        self.splat(&one, count)
    }
}

impl Scalar {
    /// What a unary operator raises a number to; vectors keep their lanes' kind.
    fn promoted_alone_kind(self, lanes: u32) -> Scalar {
        match (lanes, self) {
            (1, Scalar::Half | Scalar::Bfloat) => self,
            (1, other) => other.promoted(),
            (_, other) => other,
        }
    }
}
