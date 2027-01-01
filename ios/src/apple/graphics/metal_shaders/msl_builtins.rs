//! Metal standard library functions as GLSL ES built-ins.
//!
//! Used by `msl_expressions.rs` for calls that are neither helpers nor constructors. Brings the
//! arguments to one number kind first, as MSL would. Uses `msl_scope` and `glsl_shapes`.
//!
//! Main parts, in order: the lists of same-named functions, then `built_in`, and `rarer` for those
//! that `air_math` spells out.

use super::air_math::math;
use super::glsl_shapes::{Scalar, Shape};
use super::glsl_subgroups::subgroup_call;
use super::msl_scope::{common_base, convert, Term};

/// Built-ins of one float argument that GLSL spells the same way.
const SAME_UNARY: &[&str] = &[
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
    "log",
    "log2",
    "sqrt",
    "floor",
    "ceil",
    "round",
    "trunc",
    "fract",
    "normalize",
    "fwidth",
    "isnan",
    "isinf",
    "length",
    "transpose",
    "determinant",
];
/// Built-ins of several float arguments that GLSL spells the same way.
const SAME_MANY: &[&str] = &[
    "pow",
    "step",
    "dot",
    "cross",
    "distance",
    "reflect",
    "mix",
    "smoothstep",
    "refract",
    "faceforward",
];

/// Functions of several numbers where a single one stands for a vector full of it.
const SPREADS_SINGLE_NUMBERS: &[&str] = &[
    "pow",
    "powr",
    "atan2",
    "min",
    "max",
    "fmin",
    "fmax",
    "clamp",
    "mix",
    "step",
    "smoothstep",
];

/// Maps a Metal standard library function onto GLSL.
pub(crate) fn built_in(helpers: &mut String, name: &str, values: Vec<(String, Shape)>) -> Result<Term, String> {
    if name.starts_with("simd_") || name.starts_with("quad_") {
        if name == "simd_is_helper_thread" {
            return Ok(Term::value(
                "gl_HelperInvocation".to_string(),
                Shape::Scalar(Scalar::Bool),
            ));
        }
        if let Some((call, shape)) = subgroup_call(helpers, name, &values) {
            return Ok(Term::value(call, shape));
        }
    }
    // The samples of what is drawn into; a texture's own are asked of the texture.
    if name == "get_num_samples" && values.is_empty() {
        return Ok(Term::value(
            "uint(gl_NumSamples)".to_string(),
            Shape::Scalar(Scalar::Uint),
        ));
    }
    if name == "get_sample_position" {
        let [sample_index] = values.as_slice() else {
            return Err("'get_sample_position' takes 1 arguments".to_string());
        };
        let index = convert(sample_index.0.clone(), &sample_index.1, &Shape::Scalar(Scalar::Uint))?;
        const SAMPLE_HELPER: &str = "uniform highp vec4 metal_sample_positions[16];\n\
            vec2 metal_sample_position(uint index) {\n    \
                return metal_sample_positions[clamp(index, 0u, 15u)].xy;\n\
            }\n";
        if !helpers.contains("metal_sample_position(") {
            helpers.push_str(SAMPLE_HELPER);
        }
        return Ok(Term::value(
            format!("metal_sample_position({index})"),
            Shape::Vector(Scalar::Float, 2),
        ));
    }
    let shapes: Vec<Shape> = values.iter().map(|(_, shape)| shape.clone()).collect();
    let first = shapes
        .first()
        .cloned()
        .ok_or_else(|| format!("function '{name}' is not supported"))?;
    let bases: Vec<Scalar> = shapes.iter().filter_map(Shape::base).collect();
    let lanes = shapes.iter().map(Shape::lanes).max().unwrap_or(1);
    let float_only = !matches!(
        name,
        "abs"
            | "min"
            | "max"
            | "clamp"
            | "sign"
            | "any"
            | "all"
            | "select"
            | "transpose"
            | "determinant"
            | "min3"
            | "max3"
            | "median3"
            | "absdiff"
            | "hadd"
            | "rhadd"
    ) && !WHOLE_NUMBER_FUNCTIONS.contains(&name);
    // Bring the arguments to one number kind, keeping scalars scalar.
    let base = bases.iter().copied().reduce(common_base).unwrap_or(Scalar::Float);
    let base = if float_only { Scalar::Float } else { base };
    let mut arguments = Vec::with_capacity(values.len());
    for (position, (text, shape)) in values.into_iter().enumerate() {
        let keeps_kind = matches!(name, "any" | "all") || (name == "select" && position == 2);
        // GLSL takes a single number beside a vector only at some places of some functions.
        let is_spread = shape.lanes() == 1 && SPREADS_SINGLE_NUMBERS.contains(&name);
        arguments.push(if keeps_kind || shape.base().is_none() {
            text
        } else {
            let text = convert(text, &shape, &Shape::of(base, shape.lanes()))?;
            if is_spread && lanes > 1 {
                format!("{}({text})", Shape::of(base, lanes).glsl())
            } else {
                text
            }
        });
    }
    let widest = if shapes.iter().any(|shape| shape.base().is_none()) {
        first.clone()
    } else {
        Shape::of(base, lanes)
    };
    let need = |count: usize| {
        if arguments.len() == count {
            Ok(())
        } else {
            Err(format!("'{name}' takes {count} arguments"))
        }
    };
    let joined = arguments.join(", ");
    let left = arguments.first().cloned().unwrap_or_default();
    let middle = arguments.get(1).cloned().unwrap_or_default();
    let right = arguments.get(2).cloned().unwrap_or_default();
    let spelled = |function: &str| format!("{function}({joined})");
    let (text, shape) = match name {
        "length" | "distance" | "dot" | "determinant" => (spelled(name), Shape::Scalar(Scalar::Float)),
        "isnan" | "isinf" => (spelled(name), Shape::of(Scalar::Bool, lanes)),
        // An array is compared whole, so the view of it that some shaders compare is the array itself.
        "make_array_ref" => (left, widest),
        "any" | "all" if lanes == 1 => (format!("bool({left})"), Shape::Scalar(Scalar::Bool)),
        "any" | "all" => (spelled(name), Shape::Scalar(Scalar::Bool)),
        "absdiff" => {
            need(2)?;
            if base.is_float() {
                (format!("abs(({left}) - ({middle}))"), widest)
            } else if base.is_unsigned() {
                (format!("(max({left}, {middle}) - min({left}, {middle}))"), widest)
            } else {
                let unsigned_shape = Shape::of(Scalar::Uint, lanes);
                (
                    format!(
                        "{}(max({left}, {middle}) - min({left}, {middle}))",
                        unsigned_shape.glsl()
                    ),
                    unsigned_shape,
                )
            }
        }
        "hadd" => {
            need(2)?;
            if base.is_float() {
                (format!("((({left}) + ({middle})) * 0.5)"), widest)
            } else {
                (
                    format!("((({left}) & ({middle})) + ((({left}) ^ ({middle})) >> 1))"),
                    widest,
                )
            }
        }
        "rhadd" => {
            need(2)?;
            if base.is_float() {
                (format!("((({left}) + ({middle})) * 0.5)"), widest)
            } else {
                (
                    format!("((({left}) | ({middle})) - ((({left}) ^ ({middle})) >> 1))"),
                    widest,
                )
            }
        }
        "unpack_unorm565_to_float" | "unpack_unorm565_to_half" => {
            need(1)?;
            let bits = format!("uint({left})");
            (
                format!(
                    "vec3(float(({bits} >> 11u) & 31u) / 31.0, float(({bits} >> 5u) & 63u) / 63.0, \
                     float({bits} & 31u) / 31.0)"
                ),
                Shape::Vector(Scalar::Float, 3),
            )
        }
        "pack_float_to_unorm565" | "pack_half_to_unorm565" => {
            need(1)?;
            (
                format!(
                    "((uint(round(clamp(({left}).x, 0.0, 1.0) * 31.0)) << 11u) | \
                     (uint(round(clamp(({left}).y, 0.0, 1.0) * 63.0)) << 5u) | \
                     uint(round(clamp(({left}).z, 0.0, 1.0) * 31.0)))"
                ),
                Shape::Scalar(Scalar::Uint),
            )
        }
        "transpose" => match first {
            Shape::Matrix(element, columns, rows) => (spelled(name), Shape::Matrix(element, rows, columns)),
            _ => return Err("'transpose' needs a matrix".to_string()),
        },
        _ if SAME_UNARY.contains(&name) || SAME_MANY.contains(&name) => (spelled(name), widest),
        "abs" if base.is_unsigned() => (left, widest),
        "abs" | "sign" | "min" | "max" | "clamp" => (spelled(name), widest),
        "fabs" => (spelled("abs"), widest),
        "fmin" => (spelled("min"), widest),
        "fmax" => (spelled("max"), widest),
        "rint" => (spelled("roundEven"), widest),
        "rsqrt" => (spelled("inversesqrt"), widest),
        "powr" => (spelled("pow"), widest),
        "atan2" => (spelled("atan"), widest),
        "dfdx" | "dfdx_fine" | "dfdx_coarse" => (spelled("dFdx"), widest),
        "dfdy" | "dfdy_fine" | "dfdy_coarse" => (spelled("dFdy"), widest),
        "fwidth_fine" | "fwidth_coarse" => (spelled("fwidth"), widest),
        "saturate" => (format!("clamp({left}, 0.0, 1.0)"), widest),
        "exp10" => (format!("exp(({left}) * {})", std::f32::consts::LN_10), widest),
        "log10" => (format!("(log({left}) * {})", std::f32::consts::LOG10_E), widest),
        "length_squared" => (format!("dot({left}, {left})"), Shape::Scalar(Scalar::Float)),
        "distance_squared" => (
            format!("dot(({left}) - ({middle}), ({left}) - ({middle}))"),
            Shape::Scalar(Scalar::Float),
        ),
        "fmod" => {
            need(2)?;
            (
                format!("(({left}) - ({middle}) * trunc(({left}) / ({middle})))"),
                widest,
            )
        }
        "fma" => {
            need(3)?;
            (format!("(({left}) * ({middle}) + ({right}))"), widest)
        }
        "select" => {
            need(3)?;
            let picked = Shape::of(base, lanes);
            let text = if shapes[2].lanes() == 1 {
                format!("(bool({right}) ? ({middle}) : ({left}))")
            } else if base.is_float() {
                format!("mix({left}, {middle}, {right})")
            } else {
                let items: Vec<String> = (0..lanes)
                    .map(|lane| format!("({right})[{lane}] ? ({middle})[{lane}] : ({left})[{lane}]"))
                    .collect();
                format!("{}({})", picked.glsl(), items.join(", "))
            };
            (text, picked)
        }
        _ => return rarer(helpers, name, &arguments, &shapes, base, lanes),
    };
    Ok(Term::value(text, shape))
}

/// The functions that `air_math` spells out, which holds whole numbers as `int`.
fn rarer(
    helpers: &mut String,
    name: &str,
    arguments: &[String],
    shapes: &[Shape],
    base: Scalar,
    lanes: u32,
) -> Result<Term, String> {
    let unknown = || format!("function '{name}' is not supported");
    let ordered = matches!(name, "isordered" | "isunordered");
    if let (true, [left, right]) = (ordered, arguments) {
        let either = if lanes == 1 {
            format!("(isnan({left}) || isnan({right}))")
        } else {
            format!("bvec{lanes}(ivec{lanes}(isnan({left})) | ivec{lanes}(isnan({right})))")
        };
        let text = match (name, lanes) {
            ("isunordered", _) => either,
            (_, 1) => format!("(!{either})"),
            _ => format!("not({either})"),
        };
        return Ok(Term::value(text, Shape::of(Scalar::Bool, lanes)));
    }
    let given = shapes.iter().filter_map(Shape::base).reduce(common_base);
    let kind = if WHOLE_NUMBER_FUNCTIONS.contains(&name) {
        given.filter(|kind| !kind.is_float()).ok_or_else(unknown)?
    } else {
        base
    };
    // `pack_float_to_unorm4x8` and `unpack_unorm4x8_to_float` go by other names there.
    let (packs, unpacks) = (name.strip_prefix("pack_"), name.strip_prefix("unpack_"));
    let called = match (packs, unpacks) {
        (Some(rest), _) => format!("pack.{}", rest.rsplit("_to_").next().unwrap_or_default()),
        (_, Some(rest)) => format!("unpack.{}", rest.split("_to_").next().unwrap_or_default()),
        _ if kind.is_float() => name.to_string(),
        _ if kind.is_unsigned() => format!("{name}.u"),
        _ => format!("{name}.s"),
    };
    let called = called
        .replace("_srgb", ".srgb")
        .replace("mulhi", "mul_hi")
        .replace("addsat", "add_sat")
        .replace("subsat", "sub_sat");
    let whole = !kind.is_float() || unpacks.is_some();
    let source = if whole {
        let signed = Shape::of(kind, lanes);
        let held = Shape::of(Scalar::Int, lanes).glsl();
        let texts: Vec<String> = arguments
            .iter()
            .zip(shapes)
            .map(|(text, shape)| {
                if shape.lanes() == lanes {
                    format!("{held}({text})")
                } else {
                    format!("int({text})")
                }
            })
            .collect();
        (signed, texts)
    } else {
        (Shape::of(kind, lanes), arguments.to_vec())
    };
    let text = math(helpers, &called, &source.0, &source.1).ok_or_else(unknown)?;
    let shape = match (packs, unpacks, name) {
        (Some(_), ..) => Shape::Scalar(Scalar::Uint),
        (_, Some(layout), _) => Shape::of(Scalar::Float, if layout.contains("2x16") { 2 } else { 4 }),
        (.., "isfinite" | "isnormal" | "signbit") => Shape::of(Scalar::Bool, lanes),
        _ => Shape::of(kind, lanes),
    };
    let kept = match kind {
        Scalar::Uchar if whole && unpacks.is_none() => format!("(({text}) & 255)"),
        Scalar::Ushort if whole && unpacks.is_none() => format!("(({text}) & 65535)"),
        _ => text,
    };
    let is_int = whole && unpacks.is_none() || packs.is_some();
    Ok(Term::value(
        if is_int {
            format!("{}({kept})", shape.glsl())
        } else {
            kept
        },
        shape,
    ))
}

/// Functions whose arguments must stay whole numbers.
const WHOLE_NUMBER_FUNCTIONS: &[&str] = &[
    "popcount",
    "clz",
    "ctz",
    "reverse_bits",
    "rotate",
    "extract_bits",
    "insert_bits",
    "mulhi",
    "add_sat",
    "sub_sat",
    "addsat",
    "subsat",
    "unpack_unorm565_to_float",
    "unpack_unorm565_to_half",
    "unpack_unorm4x8_to_float",
    "unpack_snorm4x8_to_float",
    "unpack_unorm2x16_to_float",
    "unpack_snorm2x16_to_float",
    "unpack_unorm4x8_srgb_to_float",
];
