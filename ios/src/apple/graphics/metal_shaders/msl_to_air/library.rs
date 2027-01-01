//! The standard library's math, integer, relational, geometric and packing functions.
//!
//! Used by `calls`. Uses `value`, `operators` and `convert`. Each becomes the `air.*` builtin
//! Apple's compiler calls, fast unless `precise::` is written, as Metal compiles by default.
//!
//! Main parts, in order: `standard`, functions of floats, of whole numbers, of vectors and
//! matrices, functions that store a second answer, and packing.

use super::calls::Argument;
use super::convert::builtin_type;
use super::resolve::plain_name;
use super::types::{Scalar, Type};
use super::value::{Lowerer, Operand, Value};

/// Functions of floating point numbers that give a result of their arguments' type.
const FLOAT_ONLY: &[&str] = &[
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "asinh",
    "acosh",
    "atanh",
    "exp",
    "exp2",
    "exp10",
    "log",
    "log2",
    "log10",
    "sqrt",
    "rsqrt",
    "floor",
    "ceil",
    "round",
    "rint",
    "trunc",
    "fract",
    "fabs",
    "normalize",
    "saturate",
    "sign",
    "sinpi",
    "cospi",
    "tanpi",
    "fmin",
    "fmax",
    "fmin3",
    "fmax3",
    "fmedian3",
    "pow",
    "powr",
    "atan2",
    "fmod",
    "fdim",
    "copysign",
    "nextafter",
    "step",
    "mix",
    "smoothstep",
    "fma",
    "reflect",
    "refract",
    "faceforward",
    "cross",
    "dfdx",
    "dfdy",
    "fwidth",
];

/// Functions of whole numbers only.
const WHOLE_ONLY: &[&str] = &[
    "abs_diff",
    "add_sat",
    "sub_sat",
    "mad_sat",
    "mul_hi",
    "mad_hi",
    "mul24",
    "mad24",
    "hadd",
    "rhadd",
    "popcount",
    "clz",
    "ctz",
    "reverse_bits",
    "rotate",
    "extract_bits",
    "insert_bits",
];

/// Functions that answer yes or no of each float.
const QUESTIONS: &[&str] = &[
    "isnan",
    "isinf",
    "isfinite",
    "isnormal",
    "isordered",
    "isunordered",
    "signbit",
];

/// What a name shared by floats and whole numbers is called for each.
const BOTH: &[&str] = &["abs", "min", "max", "min3", "max3", "median3", "clamp"];

impl Lowerer<'_> {
    /// A call of the standard library; `None` when there is no such function.
    pub(super) fn standard(
        &mut self,
        callee: &str,
        template_arguments: &[String],
        arguments: Vec<Argument>,
        expected: Option<&Type>,
    ) -> Result<Option<Operand>, String> {
        let precise = callee.contains("precise::");
        let mut name = plain_name(callee);
        while let Some(rest) = name.strip_prefix("fast::").or_else(|| name.strip_prefix("precise::")) {
            name = rest;
        }
        let name = match name {
            "mulhi" => "mul_hi",
            "addsat" => "add_sat",
            "subsat" => "sub_sat",
            "absdiff" => "abs_diff",
            "median" => "median3",
            "dFdx" | "dfdx_fine" | "dfdx_coarse" => "dfdx",
            "dFdy" | "dfdy_fine" | "dfdy_coarse" => "dfdy",
            "fwidth_fine" | "fwidth_coarse" => "fwidth",
            other => other,
        };
        if let Some(made) = self.synchronisation(name, &arguments)? {
            return Ok(Some(Operand::Value(made)));
        }
        if matches!(name, "modf" | "sincos" | "frexp") {
            return self.two_answers(name, precise, arguments).map(Some);
        }
        if let Some(made) = self.special(name, template_arguments, arguments, precise, expected)? {
            return Ok(Some(Operand::Value(made)));
        }
        Ok(None)
    }

    fn special(
        &mut self,
        name: &str,
        template_arguments: &[String],
        arguments: Vec<Argument>,
        precise: bool,
        expected: Option<&Type>,
    ) -> Result<Option<Value>, String> {
        let known = FLOAT_ONLY.contains(&name)
            || WHOLE_ONLY.contains(&name)
            || QUESTIONS.contains(&name)
            || BOTH.contains(&name)
            || matches!(
                name,
                "dot"
                    | "length"
                    | "length_squared"
                    | "distance"
                    | "distance_squared"
                    | "transpose"
                    | "determinant"
                    | "select"
                    | "any"
                    | "all"
                    | "ldexp"
                    | "ilogb"
                    | "discard_fragment"
                    | "get_sample_position"
            )
            || name.starts_with("pack_")
            || name.starts_with("unpack_")
            || name.starts_with("simd_")
            || name.starts_with("quad_");
        if !known {
            return Ok(None);
        }
        let _ = (template_arguments, expected);
        let values = self.read_arguments(arguments)?;
        let needs = |count: usize| match values.len() >= count {
            true => Ok(()),
            false => Err(format!("'{name}' is given too few values")),
        };
        if name.starts_with("simd_") || name.starts_with("quad_") {
            return self.group_function(name, &values).map(Some);
        }
        if name == "discard_fragment" {
            self.body.call(None, "air.discard_fragment", Vec::new());
            return Ok(Some(Value::new(0, Type::Void)));
        }
        needs(1)?;
        let first = values[0].clone();
        Ok(Some(match name {
            "get_sample_position" => {
                let number = self.convert(first, &Type::Scalar(Scalar::Uint))?;
                let kind = Type::Vector(Scalar::Float, 2);
                self.builtin("air.get_sample_position.v2f32", &kind, &[&number])
            }
            "any" | "all" => {
                let count = first.kind.numbers().map_or(1, |numbers| numbers.1);
                let truths = Type::vector(Scalar::Bool, count);
                let first = self.convert(first, &truths)?;
                if count == 1 {
                    first
                } else {
                    let call = format!("air.{name}.v{count}i1");
                    self.builtin(&call, &Type::Scalar(Scalar::Bool), &[&first])
                }
            }
            "select" => {
                needs(3)?;
                let other = values[1].clone();
                let kind = self.meeting_type(&first.kind, &other.kind)?;
                let count = kind.numbers().map_or(1, |numbers| numbers.1);
                let first = self.convert(first, &kind)?;
                let other = self.convert(other, &kind)?;
                let truths = match values[2].kind.numbers() {
                    Some((_, 1)) => Type::Scalar(Scalar::Bool),
                    _ => Type::vector(Scalar::Bool, count),
                };
                let choice = self.convert(values[2].clone(), &truths)?;
                let type_index = self.builder.value_type(&kind);
                // `select(a, b, c)` gives `b` where `c` holds.
                let id = self.body.select(type_index, choice.id, other.id, first.id);
                Value::new(id, kind)
            }
            "transpose" => self.transpose(&first)?,
            "determinant" => self.determinant(&first)?,
            "dot" => {
                needs(2)?;
                let (one, two) = self.alike(&first, &values[1], false)?;
                self.dot(&one, &two)?
            }
            "length_squared" => self.dot(&first, &first)?,
            "distance_squared" => {
                needs(2)?;
                let apart = self.operate("-", first, values[1].clone())?;
                self.dot(&apart, &apart)?
            }
            "length" | "distance" => self.float_call(name, &values, precise, true)?,
            "ldexp" => {
                needs(2)?;
                let count = first.kind.numbers().map_or(1, |numbers| numbers.1);
                let power = self.convert(values[1].clone(), &Type::vector(Scalar::Int, count))?;
                let call = self.float_name("ldexp", &first.kind, precise)?;
                let kind = first.kind.loaded();
                self.builtin(&call, &kind, &[&first, &power])
            }
            "ilogb" => {
                let Some((scalar, count)) = first.kind.numbers() else {
                    return Err("'ilogb' of what is no number".to_string());
                };
                let call = format!("air.ilogb.{}", float_suffix(scalar, count));
                self.builtin(&call, &Type::vector(Scalar::Int, count), &[&first])
            }
            _ if name.starts_with("pack_") => self.pack_call(name, &first)?,
            _ if name.starts_with("unpack_") => self.unpack_call(name, &first)?,
            _ if QUESTIONS.contains(&name) => {
                let values = self.all_alike(&values, true)?;
                let Some((scalar, count)) = values[0].kind.numbers() else {
                    return Err(format!("'{name}' of what is no number"));
                };
                let call = format!("air.{name}.{}", float_suffix(scalar, count));
                let parts: Vec<&Value> = values.iter().collect();
                self.builtin(&call, &Type::vector(Scalar::Bool, count), &parts)
            }
            _ => {
                let floats = values
                    .iter()
                    .any(|value| value.kind.numbers().is_some_and(|numbers| numbers.0.is_float()));
                if WHOLE_ONLY.contains(&name) || (BOTH.contains(&name) && !floats) {
                    self.whole_call(name, &values)?
                } else {
                    let name = match name {
                        "abs" => "fabs",
                        "min" => "fmin",
                        "max" => "fmax",
                        "min3" => "fmin3",
                        "max3" => "fmax3",
                        "median3" => "fmedian3",
                        other => other,
                    };
                    self.float_call(name, &values, precise, false)?
                }
            }
        }))
    }

    /// Two values brought to one kind; whole numbers become floats when `floats` says so.
    fn alike(&mut self, one: &Value, two: &Value, floats: bool) -> Result<(Value, Value), String> {
        let mut made = self.all_alike(&[one.clone(), two.clone()], floats)?;
        let second = made.pop().ok_or("two values")?;
        Ok((made.pop().ok_or("two values")?, second))
    }

    fn all_alike(&mut self, values: &[Value], floats: bool) -> Result<Vec<Value>, String> {
        let mut count = 1;
        let mut scalar: Option<Scalar> = None;
        for value in values {
            let Some((one, lanes)) = value.kind.numbers() else {
                return Err(format!("math on '{}'", value.kind.metal_name()));
            };
            count = count.max(lanes);
            scalar = Some(match scalar {
                None => one,
                Some(known) if known == one => known,
                // A float written beside a half takes the half's side only as a vector.
                Some(known) => known.meeting(one),
            });
        }
        let mut scalar = scalar.ok_or("math on nothing")?;
        // A vector's kind of number wins over a lone number's.
        if let Some((vector, _)) = values
            .iter()
            .filter_map(|value| value.kind.numbers())
            .find(|numbers| numbers.1 > 1 && (numbers.0.is_float() || !floats))
        {
            scalar = vector;
        }
        if floats && !scalar.is_float() {
            scalar = Scalar::Float;
        }
        let kind = Type::vector(scalar, count);
        values.iter().map(|value| self.convert(value.clone(), &kind)).collect()
    }

    fn float_name(&mut self, name: &str, kind: &Type, precise: bool) -> Result<String, String> {
        let Some((scalar, count)) = kind.numbers() else {
            return Err(format!("'{name}' of what is no number"));
        };
        let speed = if precise { "" } else { "fast_" };
        Ok(format!("air.{speed}{name}.{}", float_suffix(scalar, count)))
    }

    /// A function of floats; `lone` when it answers with one number.
    fn float_call(&mut self, name: &str, values: &[Value], precise: bool, lone: bool) -> Result<Value, String> {
        let arguments = values;
        let mut values = match (name, arguments) {
            ("refract", [first, second, _]) => self.all_alike(&[first.clone(), second.clone()], true)?,
            _ => self.all_alike(arguments, true)?,
        };
        let kind = values[0].kind.clone();
        if let ("refract", [_, _, ratio], Some((scalar, _))) = (name, arguments, kind.numbers()) {
            values.push(self.convert(ratio.clone(), &Type::Scalar(scalar))?);
        }
        let call = self.float_name(name, &kind, precise)?;
        let result = match (lone, kind.numbers()) {
            (true, Some((scalar, _))) => Type::Scalar(scalar),
            _ => kind,
        };
        let parts: Vec<&Value> = values.iter().collect();
        Ok(self.builtin(&call, &result, &parts))
    }

    fn whole_call(&mut self, name: &str, values: &[Value]) -> Result<Value, String> {
        // The places and lengths of bit fields are numbers of their own.
        let same = match name {
            "extract_bits" => 1,
            "insert_bits" => 2,
            _ => values.len(),
        };
        let mut made = self.all_alike(&values[..same.min(values.len())], false)?;
        let kind = made[0].kind.clone();
        for value in values.iter().skip(made.len()) {
            made.push(self.convert(value.clone(), &Type::Scalar(Scalar::Uint))?);
        }
        let Some((scalar, count)) = kind.numbers() else {
            return Err(format!("'{name}' of what is no number"));
        };
        if scalar.is_float() {
            return Err(format!("'{name}' of floats"));
        }
        let call = format!("air.{name}.{}", builtin_type(scalar, count));
        let parts: Vec<&Value> = made.iter().collect();
        Ok(self.builtin(&call, &kind, &parts))
    }

    fn transpose(&mut self, matrix: &Value) -> Result<Value, String> {
        let Type::Matrix(scalar, columns, rows) = matrix.kind else {
            return Err("'transpose' of what is no matrix".to_string());
        };
        let old = (0..columns)
            .map(|column| self.column(matrix, column))
            .collect::<Result<Vec<_>, _>>()?;
        let new = (0..rows)
            .map(|row| {
                let parts = old
                    .iter()
                    .map(|column| Ok(self.lane(column, row)?.id))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.gather_lanes(scalar, &parts))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(self.matrix(scalar, &new, columns))
    }

    /// By expansion along the first column.
    fn determinant(&mut self, matrix: &Value) -> Result<Value, String> {
        let Type::Matrix(scalar, columns, rows) = matrix.kind else {
            return Err("'determinant' of what is no matrix".to_string());
        };
        if columns != rows {
            return Err("'determinant' of a matrix that is not square".to_string());
        }
        let mut numbers = Vec::new();
        for column in 0..columns {
            let column = self.column(matrix, column)?;
            let lanes = (0..rows)
                .map(|row| self.lane(&column, row))
                .collect::<Result<Vec<_>, _>>()?;
            numbers.push(lanes);
        }
        let _ = scalar;
        self.expanded(&numbers)
    }

    fn expanded(&mut self, columns: &[Vec<Value>]) -> Result<Value, String> {
        if columns.len() == 1 {
            return Ok(columns[0][0].clone());
        }
        let mut total: Option<Value> = None;
        for row in 0..columns.len() {
            let smaller: Vec<Vec<Value>> = columns[1..]
                .iter()
                .map(|column| {
                    let kept = column.iter().enumerate().filter(|(at, _)| *at != row);
                    kept.map(|(_, value)| value.clone()).collect()
                })
                .collect();
            let minor = self.expanded(&smaller)?;
            let term = self.operate("*", columns[0][row].clone(), minor)?;
            total = Some(match total {
                None => term,
                Some(sum) => self.operate(if row % 2 == 0 { "+" } else { "-" }, sum, term)?,
            });
        }
        total.ok_or_else(|| "a matrix without columns".to_string())
    }

    /// `modf`, `sincos` and `frexp`, which give one answer and store another.
    fn two_answers(&mut self, name: &str, precise: bool, arguments: Vec<Argument>) -> Result<Operand, String> {
        let mut arguments = arguments.into_iter();
        let (Some(first), Some(second)) = (arguments.next(), arguments.next()) else {
            return Err(format!("'{name}' takes two things"));
        };
        let value = self.read(first.operand.ok_or("a number is wanted")?)?;
        let values = self.all_alike(&[value], true)?;
        let value = values[0].clone();
        let target = second.operand.ok_or("somewhere to store is wanted")?;
        // The second argument is a reference in most forms and a pointer in others.
        let place = match target {
            Operand::Value(pointer) => self.dereference(&pointer)?,
            Operand::Place(place) if matches!(place.kind, Type::Pointer(..)) => {
                let pointer = self.load_place(&place)?;
                self.dereference(&pointer)?
            }
            Operand::Place(place) => place,
        };
        let count = value.kind.numbers().map_or(1, |numbers| numbers.1);
        let stored = match name {
            "frexp" => Type::vector(Scalar::Int, count),
            _ => value.kind.clone(),
        };
        // The builtin writes a whole vector, so a swizzle's lanes get room of their own.
        let room = match place.lanes.is_none() && place.kind.loaded() == stored {
            true => place.clone(),
            false => self.variable(&stored),
        };
        let call = self.float_name(name, &value.kind, precise)?;
        let kind = value.kind.clone();
        let pointer = Value::new(room.address, Type::pointer(stored, room.space));
        let answer = self.builtin(&call, &kind, &[&value, &pointer]);
        if room.address != place.address {
            let made = self.load_place(&room)?;
            let wanted = match (&place.lanes, place.kind.numbers()) {
                (Some(lanes), Some((scalar, _))) => Type::vector(scalar, lanes.len() as u32),
                _ => place.kind.loaded(),
            };
            let made = self.convert(made, &wanted)?;
            self.store_place(&place, &made)?;
        }
        Ok(Operand::Value(answer))
    }

    /// `pack_float_to_snorm4x8` and its kin.
    fn pack_call(&mut self, name: &str, value: &Value) -> Result<Value, String> {
        let rest = &name["pack_".len()..];
        let (source, layout) = rest
            .split_once("_to_")
            .ok_or_else(|| format!("'{name}' is not supported"))?;
        let scalar = match source {
            "half" => Scalar::Half,
            _ => Scalar::Float,
        };
        let (layout, srgb) = match layout.strip_prefix("srgb_").or_else(|| layout.strip_suffix("_srgb")) {
            Some(layout) => (layout, ".srgb"),
            None => (layout, ""),
        };
        let count = lanes_in(layout).ok_or_else(|| format!("'{name}' is not supported"))?;
        let value = self.convert(value.clone(), &Type::vector(scalar, count))?;
        let call = format!("air.pack.{layout}{srgb}.{}", float_suffix(scalar, count));
        let result = match layout {
            "unorm2x8" | "snorm2x8" | "unorm565" | "unorm4444" | "unorm5551" => Scalar::Ushort,
            _ => Scalar::Uint,
        };
        Ok(self.builtin(&call, &Type::Scalar(result), &[&value]))
    }

    /// `unpack_unorm4x8_to_float` and its kin.
    fn unpack_call(&mut self, name: &str, value: &Value) -> Result<Value, String> {
        let rest = &name["unpack_".len()..];
        let (layout, target) = rest
            .split_once("_to_")
            .ok_or_else(|| format!("'{name}' is not supported"))?;
        let scalar = match target {
            "half" => Scalar::Half,
            _ => Scalar::Float,
        };
        let (layout, srgb) = match layout.strip_suffix("_srgb") {
            Some(layout) => (layout, ".srgb"),
            None => (layout, ""),
        };
        let count = lanes_in(layout).ok_or_else(|| format!("'{name}' is not supported"))?;
        let call = format!("air.unpack.{layout}{srgb}.{}", float_suffix(scalar, count));
        Ok(self.builtin(&call, &Type::vector(scalar, count), &[value]))
    }
}

/// The part of a float builtin's name that says its type, as `v4f32`.
pub(super) fn float_suffix(scalar: Scalar, count: u32) -> String {
    match count {
        1 => scalar.builtin_name().to_string(),
        count => format!("v{count}{}", scalar.builtin_name()),
    }
}

/// How many numbers a packed format holds.
fn lanes_in(layout: &str) -> Option<u32> {
    Some(match layout {
        "unorm4x8" | "snorm4x8" | "unorm10a2" | "unorm4444" | "unorm5551" => 4,
        "unorm2x16" | "snorm2x16" | "unorm2x8" | "snorm2x8" | "half2x16" => 2,
        "unorm565" | "rg11b10f" | "rgb9e5" => 3,
        _ => return None,
    })
}
