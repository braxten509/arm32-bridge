//! Apple's math functions and number conversions as GLSL ES expressions.
//!
//! Used by `air_intrinsics.rs` for every call that only computes a value. Integers narrower than
//! 32 bits are held as signed `int` values, so unsigned ones are masked before use and results are
//! wrapped back. Uses `air_values`, `air_instructions` and `glsl_shapes`.
//!
//! Main parts, in order: helper functions some shaders need, `convert`, `math` with its integer
//! part, and `split_number` for functions that answer with two values.

use super::air_operators::{per_lane, unsigned_value, wrapped};
use super::air_values::Emitter;
use super::glsl_shapes::{Scalar, Shape};

/// Name, and text, of a GLSL function that is added only to shaders that call it.
const HELPERS: [(&str, &str); 4] = [
    (
        "high_product",
        "int high_product(int a, int b) {\n    int high, low;\n    imulExtended(a, b, high, low);\n    \
         return high;\n}\n",
    ),
    (
        "high_product_unsigned",
        "int high_product_unsigned(int a, int b) {\n    uint high, low;\n    \
         umulExtended(uint(a), uint(b), high, low);\n    return int(high);\n}\n",
    ),
    (
        "limited_sum",
        "int limited_sum(int a, int b, int c) {\n    int high, low;\n    imulExtended(a, b, high, low);\n    \
         uint sum = uint(low) + uint(c);\n    high += (c >> 31) + (sum < uint(low) ? 1 : 0);\n    \
         if (high == (int(sum) >> 31)) return int(sum);\n    \
         return high < 0 ? (-2147483647 - 1) : 2147483647;\n}\n",
    ),
    (
        "limited_sum_unsigned",
        "int limited_sum_unsigned(int a, int b, int c) {\n    uint high, low;\n    \
         umulExtended(uint(a), uint(b), high, low);\n    uint sum = low + uint(c);\n    \
         high += sum < low ? 1u : 0u;\n    return high != 0u ? -1 : int(sum);\n}\n",
    ),
];

/// The largest float that still fits an unsigned 32-bit number.
const LARGEST_UNSIGNED: &str = "4294967040.0";

/// `air.convert.<kind>.<type>.<kind>.<type>`, where kind is `s`, `u` or `f`.
pub(crate) fn convert(name: &str, source: &Shape, target: &Shape, value: &str) -> Result<String, String> {
    let parts: Vec<&str> = name.split('.').collect();
    let (to, from) = (parts.get(1).copied(), parts.get(3).copied());
    let glsl = target.glsl();
    let from_float = source.base().is_some_and(Scalar::is_float);
    let to_float = target.base().is_some_and(Scalar::is_float);
    Ok(match (from, to) {
        (_, Some("u")) if from_float => {
            let unsigned = Shape::of(Scalar::Uint, target.lanes()).glsl();
            wrapped(
                target,
                format!("{glsl}({unsigned}(clamp({value}, 0.0, {LARGEST_UNSIGNED})))"),
            )
        }
        (Some("u"), _) if source.base() == Some(Scalar::Bool) => format!("{glsl}({value})"),
        (Some("u"), _) if to_float => format!("{glsl}({})", unsigned_value(source, value)),
        (Some("u"), _) => wrapped(target, format!("{glsl}({})", unsigned_value(source, value))),
        _ if to_float => format!("{glsl}({value})"),
        _ => wrapped(target, format!("{glsl}({value})")),
    })
}

/// One math call as an expression, or `None` when the translator does not know it.
pub(crate) fn math(emitter: &mut Emitter<'_>, name: &str, source: &Shape, values: &[String]) -> Option<String> {
    let mut parts = name.split('.');
    let head = parts.next()?;
    let head = head
        .strip_prefix("fast_")
        .or_else(|| head.strip_prefix("precise_"))
        .unwrap_or(head);
    if source.base().is_some_and(|base| !base.is_float()) || head == "unpack" {
        return whole_number_math(emitter, name, source, values);
    }
    let value = |index: usize| values.get(index).map(String::as_str);
    let first = value(0)?;
    let call = |function: &str, count: usize| -> Option<String> {
        (values.len() >= count).then(|| format!("{function}({})", values[..count].join(", ")))
    };
    let pi = std::f32::consts::PI;
    match head {
        "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "asinh" | "acosh" | "atanh"
        | "exp" | "exp2" | "log" | "log2" | "sqrt" | "floor" | "ceil" | "trunc" | "fract" | "sign" | "normalize"
        | "length" | "isnan" | "isinf" | "fwidth" | "transpose" | "determinant" => call(head, 1),
        "sinpi" => Some(format!("sin(({first}) * {pi:?})")),
        "cospi" => Some(format!("cos(({first}) * {pi:?})")),
        "tanpi" => Some(format!("tan(({first}) * {pi:?})")),
        "fabs" | "abs" => call("abs", 1),
        // GLSL lets halves round either way; Metal rounds them away from zero.
        "round" => Some(format!("(sign({first}) * floor(abs({first}) + 0.5))")),
        "rint" => call("roundEven", 1),
        "rsqrt" => call("inversesqrt", 1),
        "dfdx" => call("dFdx", 1),
        "dfdy" => call("dFdy", 1),
        "saturate" => Some(format!("clamp({first}, 0.0, 1.0)")),
        "exp10" => Some(format!("exp2(({first}) * {:?})", std::f32::consts::LOG2_10)),
        "log10" => Some(format!("(log2({first}) * {:?})", std::f32::consts::LOG10_2)),
        "pow" | "powr" => call("pow", 2),
        "atan2" => call("atan", 2),
        "fmin" | "min" | "minnum" => call("min", 2),
        "fmax" | "max" | "maxnum" => call("max", 2),
        "fmin3" | "min3" => Some(format!("min(min({first}, {}), {})", value(1)?, value(2)?)),
        "fmax3" | "max3" => Some(format!("max(max({first}, {}), {})", value(1)?, value(2)?)),
        "fmedian3" | "median3" => middle(first, value(1)?, value(2)?),
        "fdim" => Some(format!("max(({first}) - ({}), 0.0)", value(1)?)),
        "ldexp" => Some(format!("(({first}) * exp2({}({})))", source.glsl(), value(1)?)),
        "fmod" => {
            let second = value(1)?;
            Some(format!("({first}) - ({second}) * trunc(({first}) / ({second}))"))
        }
        "copysign" => {
            let one = format!("{}(1.0)", source.glsl());
            Some(format!("abs({first}) * (step(0.0, {}) * 2.0 - {one})", value(1)?))
        }
        "isfinite" => per_test(source, first, |lane| format!("!(isnan({lane}) || isinf({lane}))")),
        "signbit" => per_test(source, first, |lane| format!("floatBitsToInt({lane}) < 0")),
        "step" | "dot" | "cross" | "distance" | "reflect" => call(head, 2),
        "fma" | "fmuladd" => Some(format!("(({first}) * ({}) + ({}))", value(1)?, value(2)?)),
        "clamp" | "mix" | "smoothstep" | "refract" | "faceforward" => call(head, 3),
        "pack" => pack(name, first),
        _ => None,
    }
}

fn middle(first: &str, second: &str, third: &str) -> Option<String> {
    Some(format!(
        "max(min({first}, {second}), min(max({first}, {second}), {third}))"
    ))
}

/// A yes-or-no test of each lane.
fn per_test(source: &Shape, value: &str, test: impl Fn(&str) -> String) -> Option<String> {
    Some(match source.lanes() {
        1 => test(value),
        lanes => per_lane(&format!("bvec{lanes}"), lanes, |lane| {
            test(&format!("({value})[{lane}]"))
        }),
    })
}

/// `air.pack.<layout>`: float lanes into one 32-bit number.
fn pack(name: &str, value: &str) -> Option<String> {
    let layout = name.split('.').nth(1)?;
    let packed = |value: &str| format!("int(packUnorm4x8({value}))");
    Some(match layout {
        "unorm4x8" if name.contains(".srgb") => packed(&format!("vec4({}, ({value}).w)", to_srgb(value))),
        "unorm4x8" => packed(value),
        "snorm4x8" => format!("int(packSnorm4x8({value}))"),
        "unorm2x16" => format!("int(packUnorm2x16({value}))"),
        "snorm2x16" => format!("int(packSnorm2x16({value}))"),
        _ => return None,
    })
}

/// `air.unpack.<layout>`: the other way around.
fn unpack(name: &str, value: &str) -> Option<String> {
    let layout = name.split('.').nth(1)?;
    Some(match layout {
        "unorm4x8" if name.contains(".srgb") => {
            let color = format!("unpackUnorm4x8(uint({value}))");
            format!("vec4({}, {color}.w)", from_srgb(&color))
        }
        "unorm4x8" => format!("unpackUnorm4x8(uint({value}))"),
        "snorm4x8" => format!("unpackSnorm4x8(uint({value}))"),
        "unorm2x16" => format!("unpackUnorm2x16(uint({value}))"),
        "snorm2x16" => format!("unpackSnorm2x16(uint({value}))"),
        _ => return None,
    })
}

fn to_srgb(color: &str) -> String {
    format!(
        "mix(1.055 * pow(({color}).xyz, vec3(1.0 / 2.4)) - 0.055, ({color}).xyz * 12.92, \
         lessThanEqual(({color}).xyz, vec3(0.0031308)))"
    )
}

fn from_srgb(color: &str) -> String {
    format!(
        "mix(pow((({color}).xyz + 0.055) / 1.055, vec3(2.4)), ({color}).xyz / 12.92, \
         lessThanEqual(({color}).xyz, vec3(0.04045)))"
    )
}

/// Functions of whole numbers and of yes-or-no lanes.
fn whole_number_math(emitter: &mut Emitter<'_>, name: &str, source: &Shape, values: &[String]) -> Option<String> {
    let mut parts = name.split('.');
    let head = parts.next()?;
    // Integer forms name their signedness, as in `air.max.u.v4i32`.
    let is_unsigned = parts.next() == Some("u") || head.starts_with('u');
    let base = source.base()?;
    let bits = base.size() as u32 * 8;
    let spare = 32 - bits;
    let glsl = source.glsl();
    let value = |index: usize| values.get(index).map(String::as_str);
    let first = value(0)?;
    let plain = |index: usize| -> Option<String> {
        let text = value(index)?;
        Some(if is_unsigned {
            unsigned_value(source, text)
        } else {
            text.to_string()
        })
    };
    let answer = |text: String| {
        Some(if is_unsigned {
            wrapped(source, format!("{glsl}({text})"))
        } else {
            text
        })
    };
    let lanes = |lane_text: &dyn Fn(u32, &dyn Fn(usize) -> Option<String>) -> Option<String>| -> Option<String> {
        let count = source.lanes();
        let pick = |lane: u32| {
            move |index: usize| -> Option<String> {
                let text = values.get(index)?;
                Some(if count == 1 {
                    format!("({text})")
                } else {
                    format!("({text})[{lane}]")
                })
            }
        };
        let items = (0..count)
            .map(|lane| lane_text(lane, &pick(lane)))
            .collect::<Option<Vec<_>>>()?;
        Some(if count == 1 {
            items.into_iter().next()?
        } else {
            format!("{glsl}({})", items.join(", "))
        })
    };
    match head {
        "any" | "all" => Some(format!("{head}({first})")),
        "unpack" => unpack(name, first),
        "abs" if is_unsigned => Some(first.to_string()),
        "abs" => Some(wrapped(source, format!("abs({first})"))),
        "min" | "umin" | "smin" => answer(format!("min({}, {})", plain(0)?, plain(1)?)),
        "max" | "umax" | "smax" => answer(format!("max({}, {})", plain(0)?, plain(1)?)),
        "min3" => answer(format!("min(min({}, {}), {})", plain(0)?, plain(1)?, plain(2)?)),
        "max3" => answer(format!("max(max({}, {}), {})", plain(0)?, plain(1)?, plain(2)?)),
        "median3" => answer(middle(&plain(0)?, &plain(1)?, &plain(2)?)?),
        "clamp" => answer(format!("min(max({}, {}), {})", plain(0)?, plain(1)?, plain(2)?)),
        "popcount" => Some(format!("{glsl}(bitCount({}))", unsigned_value(source, first))),
        "clz" => Some(format!(
            "({} - findMSB({}))",
            bits as i32 - 1,
            unsigned_value(source, first)
        )),
        "ctz" => lanes(&|_, pick| {
            let lane = pick(0)?;
            Some(format!("({lane} == 0 ? {bits} : findLSB({lane}))"))
        }),
        "reverse_bits" => Some(format!("(bitfieldReverse({first}) >> {spare})")),
        "rotate" => lanes(&|_, pick| {
            let (number, turn) = (pick(0)?, pick(1)?);
            let number = if spare == 0 {
                format!("uint({number})")
            } else {
                format!("(uint({number}) & {}u)", u32::MAX >> spare)
            };
            let around = format!("({turn} & {})", bits - 1);
            Some(wrapped(
                &Shape::Scalar(base),
                format!(
                    "int(({number} << {around}) | ({number} >> (({bits} - {around}) & {})))",
                    bits - 1
                ),
            ))
        }),
        "extract_bits" => {
            let (offset, count) = (value(1)?, value(2)?);
            answer(format!("bitfieldExtract({}, {offset}, {count})", plain(0)?))
        }
        "insert_bits" => {
            let (insert, offset, count) = (value(1)?, value(2)?, value(3)?);
            Some(wrapped(
                source,
                format!("bitfieldInsert({first}, {insert}, {offset}, {count})"),
            ))
        }
        "mul_hi" | "mad_hi" if spare == 0 => {
            let helper = need(
                emitter,
                if is_unsigned {
                    "high_product_unsigned"
                } else {
                    "high_product"
                },
            );
            let product = lanes(&|_, pick| Some(format!("{helper}({}, {})", pick(0)?, pick(1)?)))?;
            Some(if head == "mad_hi" {
                format!("({product} + ({}))", value(2)?)
            } else {
                product
            })
        }
        "add_sat" | "sub_sat" | "mad_sat" if spare == 0 => {
            if head == "sub_sat" && is_unsigned {
                return lanes(&|_, pick| {
                    let (left, right) = (pick(0)?, pick(1)?);
                    Some(format!("(uint({left}) < uint({right}) ? 0 : {left} - {right})"))
                });
            }
            let helper = need(
                emitter,
                if is_unsigned {
                    "limited_sum_unsigned"
                } else {
                    "limited_sum"
                },
            );
            lanes(&|_, pick| {
                Some(match head {
                    "add_sat" => format!("{helper}({}, 1, {})", pick(0)?, pick(1)?),
                    "sub_sat" => format!("{helper}({}, -1, {})", pick(1)?, pick(0)?),
                    _ => format!("{helper}({}, {}, {})", pick(0)?, pick(1)?, pick(2)?),
                })
            })
        }
        "add_sat" | "sub_sat" | "mad_sat" => {
            // Narrow numbers cannot overflow 32 bits on the way; `plain` keeps unsigned ones `uint`.
            let (left, right) = (plain(0)?, plain(1)?);
            let exact = match head {
                "add_sat" => format!("({left}) + ({right})"),
                "sub_sat" if is_unsigned => format!("max({left}, {right}) - ({right})"),
                "sub_sat" => format!("({left}) - ({right})"),
                _ => format!("({left}) * ({right}) + ({})", plain(2)?),
            };
            if is_unsigned {
                return answer(format!("min({exact}, {}u)", (1u32 << bits) - 1));
            }
            let (lowest, highest) = (-(1i32 << (bits - 1)), (1i32 << (bits - 1)) - 1);
            Some(wrapped(source, format!("clamp({exact}, {lowest}, {highest})")))
        }
        _ => None,
    }
}

/// Adds a helper function to the shader once and gives its name.
fn need(emitter: &mut Emitter<'_>, name: &'static str) -> &'static str {
    if let Some((_, text)) = HELPERS.iter().find(|(helper, _)| *helper == name) {
        if !emitter.globals.contains(text) {
            emitter.globals.push_str(text);
        }
    }
    name
}

/// The answer and the second value of `sincos`, `modf` and `frexp`, which store one through a pointer.
pub(crate) fn split_number(name: &str, shape: &Shape, value: &str) -> Option<(String, String)> {
    let lanes = shape.lanes();
    let glsl = shape.glsl();
    let whole = Shape::of(Scalar::Int, lanes).glsl();
    if name.contains("sincos") {
        return Some((format!("sin({value})"), format!("cos({value})")));
    }
    if name.contains("modf") {
        return Some((format!("({value}) - trunc({value})"), format!("trunc({value})")));
    }
    if name.contains("frexp") {
        // The number is a fraction in 0.5..1 times a power of two; zero is left as it is.
        let present = if lanes == 1 {
            format!("(({value}) != 0.0)")
        } else {
            format!("notEqual({value}, {glsl}(0.0))")
        };
        let bits = format!("floatBitsToInt({value})");
        let mask = i32::from_ne_bytes(0x807F_FFFFu32.to_ne_bytes());
        return Some((
            format!(
                "{glsl}({present}) * intBitsToFloat(({bits} & {mask}) | {})",
                0.5f32.to_bits()
            ),
            format!("{whole}({present}) * ((({bits} >> 23) & 255) - 126)"),
        ));
    }
    None
}
