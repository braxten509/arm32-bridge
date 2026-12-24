//! Metal standard library functions as GLSL ES built-ins.
//!
//! Used by `msl_expressions.rs` for calls that are neither helpers nor constructors. Brings the
//! arguments to one number kind first, as MSL would. Uses `msl_scope` and `glsl_shapes`.
//!
//! Main parts, in order: the lists of same-named functions, then `built_in`.

use super::glsl_shapes::{Scalar, Shape};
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

/// Maps a Metal standard library function onto GLSL.
pub(crate) fn built_in(name: &str, values: Vec<(String, Shape)>) -> Result<Term, String> {
    let shapes: Vec<Shape> = values.iter().map(|(_, shape)| shape.clone()).collect();
    let first = shapes
        .first()
        .cloned()
        .ok_or_else(|| format!("function '{name}' is not supported"))?;
    let bases: Vec<Scalar> = shapes.iter().filter_map(Shape::base).collect();
    let lanes = shapes.iter().map(Shape::lanes).max().unwrap_or(1);
    let float_only = !matches!(
        name,
        "abs" | "min" | "max" | "clamp" | "sign" | "any" | "all" | "select" | "transpose" | "determinant"
    );
    // Bring the arguments to one number kind, keeping scalars scalar.
    let base = bases.iter().copied().reduce(common_base).unwrap_or(Scalar::Float);
    let base = if float_only { Scalar::Float } else { base };
    let mut arguments = Vec::with_capacity(values.len());
    for (position, (text, shape)) in values.into_iter().enumerate() {
        let keeps_kind = matches!(name, "any" | "all") || (name == "select" && position == 2);
        arguments.push(if keeps_kind || shape.base().is_none() {
            text
        } else {
            convert(text, &shape, &Shape::of(base, shape.lanes()))?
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
        "any" | "all" => (spelled(name), Shape::Scalar(Scalar::Bool)),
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
        "dfdx" => (spelled("dFdx"), widest),
        "dfdy" => (spelled("dFdy"), widest),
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
        _ => return Err(format!("function '{name}' is not supported")),
    };
    Ok(Term::value(text, shape))
}
