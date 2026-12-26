//! Operators, casts and comparisons of Apple's shader code as GLSL ES expressions.
//!
//! LLVM has one kind of whole number and says in each operation how to read its sign; GLSL has
//! signed and unsigned ones. Whole numbers are kept signed here and turned over where it matters.
//!
//! Used by `air_instructions.rs`, `air_intrinsics.rs` and `air_math.rs`. Uses `glsl_shapes`.
//!
//! Main parts, in order: LLVM's operation numbers, `per_lane`, `unsigned_value` and `wrapped`,
//! `binary`, `cast` with `rearranged`, and `compare`.

use super::glsl_shapes::{Scalar, Shape};

const BINOP_ADD: u64 = 0;
const BINOP_SUB: u64 = 1;
const BINOP_MUL: u64 = 2;
const BINOP_UDIV: u64 = 3;
const BINOP_SDIV: u64 = 4;
const BINOP_UREM: u64 = 5;
const BINOP_SREM: u64 = 6;
const BINOP_SHL: u64 = 7;
const BINOP_LSHR: u64 = 8;
const BINOP_ASHR: u64 = 9;
const BINOP_AND: u64 = 10;
const BINOP_OR: u64 = 11;
const BINOP_XOR: u64 = 12;

const CAST_TRUNC: u64 = 0;
const CAST_ZEXT: u64 = 1;
const CAST_SEXT: u64 = 2;
const CAST_FPTOUI: u64 = 3;
const CAST_FPTOSI: u64 = 4;
const CAST_UITOFP: u64 = 5;
const CAST_SITOFP: u64 = 6;
const CAST_FPTRUNC: u64 = 7;
const CAST_FPEXT: u64 = 8;
const CAST_BITCAST: u64 = 11;
const CAST_ADDRSPACE: u64 = 12;

const PREDICATE_ORDERED: u64 = 7;
const PREDICATE_UNORDERED: u64 = 8;

/// Builds a vector constructor by repeating an expression for each lane.
pub(crate) fn per_lane(constructor: &str, lanes: u32, lane_expression: impl Fn(u32) -> String) -> String {
    let items: Vec<String> = (0..lanes).map(lane_expression).collect();
    format!("{constructor}({})", items.join(", "))
}

/// Views an `int` scalar or vector expression as unsigned, keeping only the bits its kind has.
pub(crate) fn unsigned_value(shape: &Shape, value: &str) -> String {
    let whole = format!("{}({value})", Shape::of(Scalar::Uint, shape.lanes()).glsl());
    match shape.base().map(Scalar::size) {
        Some(1) if shape.base() != Some(Scalar::Bool) => format!("({whole} & 255u)"),
        Some(2) => format!("({whole} & 65535u)"),
        _ => whole,
    }
}

/// Brings an `int` expression back into the range of a narrower kind, as its overflow would.
pub(crate) fn wrapped(shape: &Shape, value: String) -> String {
    match shape.base() {
        Some(Scalar::Char | Scalar::Uchar) => format!("(({value}) << 24) >> 24"),
        Some(Scalar::Short | Scalar::Ushort) => format!("(({value}) << 16) >> 16"),
        _ => value,
    }
}

pub(crate) fn binary(opcode: u64, shape: &Shape, left: &str, right: &str) -> Result<String, String> {
    let base = shape.base().ok_or_else(|| "arithmetic on a non-number".to_string())?;
    let lanes = shape.lanes();
    let infix = |operator: &str| format!("({left}) {operator} ({right})");
    if base == Scalar::Bool {
        let operator = match opcode {
            BINOP_AND => "&&",
            BINOP_OR => "||",
            BINOP_XOR => "^^",
            _ => return Err("unsupported boolean arithmetic".to_string()),
        };
        return Ok(if lanes == 1 {
            infix(operator)
        } else {
            per_lane(&shape.glsl(), lanes, |lane| {
                format!("({left})[{lane}] {operator} ({right})[{lane}]")
            })
        });
    }
    // Metal's remainder keeps the sign of the dividend, unlike GLSL's `mod`.
    let remainder =
        |dividend: &str, divisor: &str| format!("({dividend}) - ({divisor}) * (({dividend}) / ({divisor}))");
    if base.is_float() {
        return Ok(match opcode {
            BINOP_ADD => infix("+"),
            BINOP_SUB => infix("-"),
            BINOP_MUL => infix("*"),
            BINOP_SDIV => infix("/"),
            BINOP_SREM => format!("({left}) - ({right}) * trunc(({left}) / ({right}))"),
            _ => return Err("unsupported float arithmetic".to_string()),
        });
    }
    let as_signed = |value: String| wrapped(shape, format!("{}({value})", shape.glsl()));
    Ok(match opcode {
        BINOP_ADD => wrapped(shape, infix("+")),
        BINOP_SUB => wrapped(shape, infix("-")),
        BINOP_MUL => wrapped(shape, infix("*")),
        BINOP_SDIV => wrapped(shape, infix("/")),
        BINOP_SREM => remainder(left, right),
        BINOP_UDIV => as_signed(format!(
            "{} / {}",
            unsigned_value(shape, left),
            unsigned_value(shape, right)
        )),
        BINOP_UREM => as_signed(remainder(&unsigned_value(shape, left), &unsigned_value(shape, right))),
        BINOP_SHL => wrapped(shape, infix("<<")),
        BINOP_ASHR => infix(">>"),
        BINOP_LSHR => as_signed(format!("{} >> ({right})", unsigned_value(shape, left))),
        BINOP_AND => infix("&"),
        BINOP_OR => infix("|"),
        BINOP_XOR => infix("^"),
        _ => return Err(format!("unsupported integer operation {opcode}")),
    })
}

pub(crate) fn cast(opcode: u64, source: &Shape, target: &Shape, value: &str) -> Result<String, String> {
    let (Some(from), Some(to)) = (source.base(), target.base()) else {
        return Err("conversion of a non-number".to_string());
    };
    let glsl = target.glsl();
    let convert = |inner: String| format!("{glsl}({inner})");
    let narrow_bits = |scalar: Scalar| match scalar.size() {
        1 => Some(24),
        2 => Some(16),
        _ => None,
    };
    Ok(match opcode {
        CAST_TRUNC if to == Scalar::Bool => {
            if target.lanes() == 1 {
                format!("(({value}) & 1) != 0")
            } else {
                per_lane(&glsl, target.lanes(), |lane| format!("(({value})[{lane}] & 1) != 0"))
            }
        }
        CAST_TRUNC => match narrow_bits(to) {
            Some(spare) => format!("(({value}) << {spare}) >> {spare}"),
            None => convert(value.to_string()),
        },
        CAST_ZEXT => match narrow_bits(from) {
            Some(spare) if from != Scalar::Bool => convert(format!("({value}) & {}", (1u32 << (32 - spare)) - 1)),
            _ => convert(value.to_string()),
        },
        // Sign extension of a boolean gives all ones.
        CAST_SEXT if from == Scalar::Bool => format!("-{}", convert(value.to_string())),
        CAST_SEXT | CAST_FPTOSI | CAST_SITOFP | CAST_FPTRUNC | CAST_FPEXT => convert(value.to_string()),
        CAST_FPTOUI => {
            let whole = Shape::of(Scalar::Uint, source.lanes()).glsl();
            wrapped(target, convert(format!("{whole}({value})")))
        }
        CAST_UITOFP => convert(unsigned_value(source, value)),
        CAST_BITCAST | CAST_ADDRSPACE if source.glsl() == glsl => value.to_string(),
        CAST_BITCAST if source.lanes() != target.lanes() || from.size() != 4 || to.size() != 4 => {
            if source.size() != target.size() || from == Scalar::Bool || to == Scalar::Bool {
                return Err(format!("unsupported conversion {} to {glsl}", source.glsl()));
            }
            rearranged(source, target, value)
        }
        CAST_BITCAST => {
            if from.is_float() {
                format!("floatBitsToInt({value})")
            } else {
                format!("intBitsToFloat({value})")
            }
        }
        _ => return Err(format!("unsupported conversion {} to {glsl}", source.glsl())),
    })
}

/// The bits of a value of one type as another type of the same size.
pub(crate) fn same_bits(source: &Shape, target: &Shape, value: &str) -> Result<String, String> {
    if source.glsl() == target.glsl() {
        return Ok(value.to_string());
    }
    cast(CAST_BITCAST, source, target, value)
}

/// The same bits seen as lanes of another size.
pub(crate) fn rearranged(source: &Shape, target: &Shape, value: &str) -> String {
    let (Some(from), Some(to)) = (source.base(), target.base()) else {
        return value.to_string();
    };
    let source_bits = from.size() as u32 * 8;
    let target_bits = to.size() as u32 * 8;
    let lane_bits = |lane: u32| {
        let text = if source.lanes() == 1 {
            format!("({value})")
        } else {
            format!("({value})[{lane}]")
        };
        match from {
            Scalar::Float => format!("floatBitsToUint({text})"),
            Scalar::Half => format!("packHalf2x16(vec2({text}, 0.0))"),
            _ => unsigned_value(&Shape::Scalar(from), &text),
        }
    };
    let lane = |lane: u32| {
        let start = lane * target_bits;
        let bits = if source_bits >= target_bits {
            format!("({} >> {}u)", lane_bits(start / source_bits), start % source_bits)
        } else {
            let pieces: Vec<String> = (0..target_bits / source_bits)
                .map(|piece| {
                    format!(
                        "({} << {}u)",
                        lane_bits(start / source_bits + piece),
                        piece * source_bits
                    )
                })
                .collect();
            format!("({})", pieces.join(" | "))
        };
        match to {
            Scalar::Float => format!("uintBitsToFloat({bits})"),
            Scalar::Half => format!("unpackHalf2x16({bits}).x"),
            _ => wrapped(&Shape::Scalar(to), format!("int({bits})")),
        }
    };
    if target.lanes() == 1 {
        lane(0)
    } else {
        per_lane(&target.glsl(), target.lanes(), lane)
    }
}

pub(crate) fn compare(predicate: u64, shape: &Shape, left: &str, right: &str) -> Result<String, String> {
    let lanes = shape.lanes();
    if predicate == PREDICATE_ORDERED || predicate == PREDICATE_UNORDERED {
        let test = |first: String, second: String| {
            if predicate == PREDICATE_ORDERED {
                format!("!(isnan({first}) || isnan({second}))")
            } else {
                format!("isnan({first}) || isnan({second})")
            }
        };
        return Ok(if lanes == 1 {
            test(left.to_string(), right.to_string())
        } else {
            per_lane(&format!("bvec{lanes}"), lanes, |lane| {
                test(format!("({left})[{lane}]"), format!("({right})[{lane}]"))
            })
        });
    }
    // Float predicates are 0..=15 (ordered and unordered pairs), integer ones 32..=41.
    let (operator, function, is_unsigned) = match predicate {
        0 => return Ok(Shape::of(Scalar::Bool, lanes).zero()),
        15 => return Ok(format!("{}(true)", Shape::of(Scalar::Bool, lanes).glsl())),
        1 | 9 | 32 => ("==", "equal", false),
        6 | 14 | 33 => ("!=", "notEqual", false),
        2 | 10 | 38 => (">", "greaterThan", false),
        3 | 11 | 39 => (">=", "greaterThanEqual", false),
        4 | 12 | 40 => ("<", "lessThan", false),
        5 | 13 | 41 => ("<=", "lessThanEqual", false),
        34 => (">", "greaterThan", true),
        35 => (">=", "greaterThanEqual", true),
        36 => ("<", "lessThan", true),
        37 => ("<=", "lessThanEqual", true),
        _ => return Err(format!("unsupported comparison {predicate}")),
    };
    let (left, right) = if is_unsigned {
        (unsigned_value(shape, left), unsigned_value(shape, right))
    } else {
        (left.to_string(), right.to_string())
    };
    if lanes == 1 {
        return Ok(format!("({left}) {operator} ({right})"));
    }
    if shape.base() == Some(Scalar::Bool) && !matches!(function, "equal" | "notEqual") {
        return Err("ordered comparison of booleans".to_string());
    }
    Ok(format!("{function}({left}, {right})"))
}
