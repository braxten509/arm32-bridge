//! Apple `air.*` and `llvm.*` intrinsic calls as GLSL ES expressions and statements.
//!
//! Used by `air_instructions.rs` for every call. A call it does not know is an error, so no shader
//! is emitted with a function GLSL lacks. Uses `air_values`, `air_memory` and `glsl_shapes`.
//!
//! Main parts, in order: `emit_call`, then private lowerings for texture sampling, texture reads
//! and writes, atomics, number conversions and math functions.

use super::air_memory::pointer;
use super::air_values::{Emitter, Operand, Pointer};
use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::{ResourceKind, ShaderStage};

/// Lowers one call; `result_id` is the value it defines, if any.
pub(crate) fn emit_call(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    callee_name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let name = callee_name.trim_start_matches('\u{1}');
    if [
        "llvm.lifetime.",
        "llvm.dbg.",
        "llvm.assume",
        "llvm.experimental.noalias",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
    {
        return Ok(());
    }
    let Some(rest) = name.strip_prefix("air.").or_else(|| name.strip_prefix("llvm.")) else {
        return Err(format!("call to '{name}' is not supported"));
    };
    if rest.starts_with("discard_fragment") {
        emitter.line("discard;");
    } else if rest.starts_with("wg.barrier") || rest.starts_with("simdgroup.barrier") {
        emitter.line("memoryBarrierShared();");
        emitter.line("barrier();");
    } else if rest.starts_with("sample_texture_") {
        sample(emitter, result_id, rest, arguments)?;
    } else if rest.starts_with("read_texture_")
        || rest.starts_with("write_texture_")
        || rest.starts_with("get_width_texture_")
        || rest.starts_with("get_height_texture_")
        || rest.starts_with("get_depth_texture_")
    {
        texture_access(emitter, result_id, rest, arguments)?;
    } else if rest.starts_with("atomic.") {
        atomic(emitter, result_id, rest, arguments)?;
    } else {
        let id = result_id.ok_or_else(|| format!("call to '{name}' is not supported"))?;
        let mut values = Vec::with_capacity(arguments.len());
        for &argument in arguments {
            values.push(emitter.value(argument)?);
        }
        let shape = emitter.value_shape(id)?;
        let expression = if rest.starts_with("convert.") {
            convert(rest, &shape, &values)?
        } else {
            let source = match arguments.first() {
                Some(&argument) => emitter.value_shape(argument)?,
                None => shape.clone(),
            };
            math(rest, &source, &values).ok_or_else(|| format!("function '{name}' is not supported"))?
        };
        emitter.line(&format!("v{id} = {expression};"));
    }
    Ok(())
}

fn texture_of(emitter: &Emitter<'_>, value_id: usize) -> Result<(String, TextureShape), String> {
    match emitter.operands.get(&value_id) {
        Some(Operand::Texture { name, texture }) => Ok((name.clone(), texture.clone())),
        _ => Err("texture call without a texture argument".to_string()),
    }
}

/// Stores a sampled or read color, which newer AIR wraps in a struct with a residency flag.
fn assign_color(emitter: &mut Emitter<'_>, id: Option<usize>, color: &str) -> Result<(), String> {
    let Some(id) = id else {
        return Ok(());
    };
    match emitter.value_shape(id)? {
        Shape::Struct(fields) => {
            let (name, field) = &fields.fields[0];
            emitter.line(&format!("v{id}.{name} = {}({color});", field.glsl()));
            for (name, field) in fields.fields.iter().skip(1) {
                emitter.line(&format!("v{id}.{name} = {};", field.zero()));
            }
        }
        shape => emitter.line(&format!("v{id} = {}({color});", shape.glsl())),
    }
    Ok(())
}

fn sample(emitter: &mut Emitter<'_>, result_id: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
    let argument = |index: usize| {
        arguments
            .get(index)
            .copied()
            .ok_or_else(|| format!("'{name}' has too few arguments"))
    };
    let (texture_name, texture) = texture_of(emitter, argument(0)?)?;
    if texture.depth {
        return Err("sampling a depth texture is not supported".to_string());
    }
    let mut coordinate = emitter.value(argument(2)?)?;
    let mut next = 3;
    if texture.kind == ResourceKind::Texture2DArray {
        let slice = emitter.value(argument(next)?)?;
        coordinate = format!("vec3({coordinate}, float({slice}))");
        next += 1;
    }
    if name.contains("_grad") {
        let across = emitter.value(argument(next)?)?;
        let down = emitter.value(argument(next + 1)?)?;
        let color = format!("textureGrad({texture_name}, {coordinate}, {across}, {down})");
        return assign_color(emitter, result_id, &color);
    }

    // An optional (flag, integer offset) pair, then a (explicit level?, level or bias) pair.
    let mut offset = None;
    let mut explicit_level = "false".to_string();
    let mut level = "0.0".to_string();
    while next + 1 < arguments.len() {
        if emitter.value_shape(arguments[next])? != Shape::Scalar(Scalar::Bool) {
            break;
        }
        let second = emitter.value_shape(arguments[next + 1])?;
        if second.base() == Some(Scalar::Int) && second.lanes() > 1 {
            let text = emitter.value(arguments[next + 1])?;
            if text != second.zero() {
                if emitter.find_constant(arguments[next + 1]).is_none() {
                    return Err("a texture offset chosen at run time is not supported".to_string());
                }
                offset = Some(text);
            }
        } else if second.base() == Some(Scalar::Float) {
            explicit_level = emitter.value(arguments[next])?;
            level = emitter.value(arguments[next + 1])?;
        } else {
            break;
        }
        next += 2;
    }
    let fragment = emitter.stage == ShaderStage::Fragment;
    let (function, extra) = match explicit_level.as_str() {
        "true" => ("textureLod", Some(level)),
        "false" if fragment => ("texture", Some(level).filter(|bias| bias != "0.0")),
        // Only fragment shaders pick a mip level on their own.
        "false" => ("textureLod", Some("0.0".to_string())),
        _ => return Err("a texture level mode chosen at run time is not supported".to_string()),
    };
    let color = match (offset, extra) {
        (None, None) => format!("{function}({texture_name}, {coordinate})"),
        (None, Some(extra)) => format!("{function}({texture_name}, {coordinate}, {extra})"),
        (Some(offset), extra) if function == "textureLod" => {
            let level = extra.unwrap_or_else(|| "0.0".to_string());
            format!("textureLodOffset({texture_name}, {coordinate}, {level}, {offset})")
        }
        (Some(offset), None) => format!("textureOffset({texture_name}, {coordinate}, {offset})"),
        (Some(offset), Some(bias)) => format!("textureOffset({texture_name}, {coordinate}, {offset}, {bias})"),
    };
    assign_color(emitter, result_id, &color)
}

fn texture_access(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let mut values = Vec::new();
    let first = arguments
        .first()
        .copied()
        .ok_or_else(|| format!("'{name}' has no texture"))?;
    let (texture_name, texture) = texture_of(emitter, first)?;
    for &argument in &arguments[1..] {
        values.push(emitter.value(argument)?);
    }
    let value = |index: usize| values.get(index).cloned().unwrap_or_else(|| "0".to_string());
    let layered = texture.kind == ResourceKind::Texture2DArray;
    let lanes = texture.coordinate_lanes();
    if texture.kind == ResourceKind::TextureCube && !name.starts_with("get_") {
        return Err("reading or writing cube texture pixels is not supported".to_string());
    }
    if name.starts_with("get_") {
        let axis = if name.starts_with("get_width") {
            "x"
        } else if name.starts_with("get_height") {
            "y"
        } else {
            "z"
        };
        let size = if texture.written {
            format!("imageSize({texture_name}).{axis}")
        } else {
            format!("textureSize({texture_name}, int({})).{axis}", value(0))
        };
        return assign_color(emitter, result_id, &size);
    }
    let coordinate = if layered {
        format!("ivec3(ivec2({}), int({}))", value(0), value(1))
    } else {
        format!("ivec{lanes}({})", value(0))
    };
    let after = usize::from(layered) + 1;
    if name.starts_with("read_texture_") {
        if texture.written {
            return Err("reading a writable texture is not supported".to_string());
        }
        let color = format!("texelFetch({texture_name}, {coordinate}, int({}))", value(after));
        return assign_color(emitter, result_id, &color);
    }
    if !texture.written {
        return Err("writing a texture not declared writable".to_string());
    }
    let pixel = match texture.sample.glsl() {
        "int" => "ivec4",
        "uint" => "uvec4",
        _ => "vec4",
    };
    emitter.line(&format!(
        "imageStore({texture_name}, {coordinate}, {pixel}({}));",
        value(after)
    ));
    Ok(())
}

/// `air.atomic.<space>.<operation>.<sign>.i32(pointer, value, ...)`.
fn atomic(emitter: &mut Emitter<'_>, result_id: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
    let parts: Vec<&str> = name.split('.').collect();
    let operation = parts.get(2).copied().unwrap_or_default();
    let is_unsigned = parts.contains(&"u");
    let address = arguments
        .first()
        .copied()
        .ok_or_else(|| "atomic call without an address".to_string())?;
    // Threadgroup variables are `int`; storage buffers hold `uint` words.
    let (target, word) = match pointer(emitter, address)? {
        Pointer::Variable { path, .. } => (path, "int"),
        Pointer::Buffer { buffer, offset, .. } => {
            let entry = &mut emitter.buffers[buffer];
            if entry.words.vectors {
                return Err("atomics outside a compute shader are not supported".to_string());
            }
            entry.used_bytes = entry.used_bytes.max(offset.constant.saturating_add(4));
            (entry.words.load(&Shape::Scalar(Scalar::Uint), &offset), "uint")
        }
    };
    let operand = |emitter: &mut Emitter<'_>| -> Result<String, String> {
        let value = arguments
            .get(1)
            .copied()
            .ok_or_else(|| "atomic call without a value".to_string())?;
        Ok(format!("{word}({})", emitter.value(value)?))
    };
    let function = match operation {
        "load" => {
            if let Some(id) = result_id {
                emitter.line(&format!("v{id} = int({target});"));
            }
            return Ok(());
        }
        "store" => {
            let value = operand(emitter)?;
            emitter.line(&format!("{target} = {value};"));
            return Ok(());
        }
        "add" | "sub" => "atomicAdd",
        "min" if (word == "uint") == is_unsigned => "atomicMin",
        "max" if (word == "uint") == is_unsigned => "atomicMax",
        "and" => "atomicAnd",
        "or" => "atomicOr",
        "xor" => "atomicXor",
        "xchg" => "atomicExchange",
        _ => return Err(format!("atomic operation '{name}' is not supported")),
    };
    let mut value = operand(emitter)?;
    if operation == "sub" {
        value = if word == "uint" {
            format!("(~{value} + 1u)")
        } else {
            format!("-{value}")
        };
    }
    match result_id {
        Some(id) => emitter.line(&format!("v{id} = int({function}({target}, {value}));")),
        None => emitter.line(&format!("{function}({target}, {value});")),
    }
    Ok(())
}

/// `air.convert.<kind>.<type>.<kind>.<type>`, where kind is `s`, `u` or `f`.
fn convert(name: &str, target: &Shape, values: &[String]) -> Result<String, String> {
    let parts: Vec<&str> = name.split('.').collect();
    let value = values.first().ok_or_else(|| "conversion without a value".to_string())?;
    let unsigned = Shape::of(Scalar::Uint, target.lanes()).glsl();
    let target = target.glsl();
    Ok(match (parts.get(1).copied(), parts.get(3).copied()) {
        (_, Some("u")) => format!("{target}({unsigned}({value}))"),
        (Some("u"), _) => format!("{target}({unsigned}({value}))"),
        _ => format!("{target}({value})"),
    })
}

fn math(name: &str, source: &Shape, values: &[String]) -> Option<String> {
    let mut parts = name.split('.');
    let head = parts.next()?;
    let head = head
        .strip_prefix("fast_")
        .or_else(|| head.strip_prefix("precise_"))
        .unwrap_or(head);
    // Integer forms name their signedness, as in `air.max.u.v4i32`.
    let is_unsigned = parts.next() == Some("u");
    let value = |index: usize| values.get(index).map(String::as_str);
    let first = value(0)?;
    let call = |function: &str, count: usize| -> Option<String> {
        if values.len() < count {
            return None;
        }
        let arguments = &values[..count];
        if !is_unsigned {
            return Some(format!("{function}({})", arguments.join(", ")));
        }
        let unsigned = Shape::of(Scalar::Uint, source.lanes()).glsl();
        let cast: Vec<String> = arguments.iter().map(|item| format!("{unsigned}({item})")).collect();
        Some(format!("{}({function}({}))", source.glsl(), cast.join(", ")))
    };
    let scale = |text: &str| Some(format!("{}({text})", source.glsl()));
    match head {
        "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "asinh" | "acosh" | "atanh"
        | "exp" | "exp2" | "log" | "log2" | "sqrt" | "floor" | "ceil" | "round" | "trunc" | "fract" | "sign"
        | "normalize" | "length" | "isnan" | "isinf" | "fwidth" | "transpose" | "determinant" => call(head, 1),
        "fabs" | "abs" if is_unsigned => Some(first.to_string()),
        "fabs" | "abs" => call("abs", 1),
        "rint" => call("roundEven", 1),
        "rsqrt" => call("inversesqrt", 1),
        "dfdx" => call("dFdx", 1),
        "dfdy" => call("dFdy", 1),
        "saturate" => Some(format!("clamp({first}, 0.0, 1.0)")),
        "exp10" => Some(format!("exp(({first}) * {})", std::f32::consts::LN_10)),
        "log10" => Some(format!("(log({first}) * {})", std::f32::consts::LOG10_E)),
        "pow" | "powr" => call("pow", 2),
        "atan2" => call("atan", 2),
        "fmin" | "min" | "minnum" | "umin" | "smin" => call("min", 2),
        "fmax" | "max" | "maxnum" | "umax" | "smax" => call("max", 2),
        "fmod" => {
            let second = value(1)?;
            Some(format!("({first}) - ({second}) * trunc(({first}) / ({second}))"))
        }
        "copysign" => {
            let second = value(1)?;
            scale("1.0").map(|one| format!("abs({first}) * (step(0.0, {second}) * 2.0 - {one})"))
        }
        "step" | "dot" | "cross" | "distance" | "reflect" => call(head, 2),
        "fma" | "fmuladd" => Some(format!("(({first}) * ({}) + ({}))", value(1)?, value(2)?)),
        "clamp" | "mix" | "smoothstep" | "refract" | "faceforward" => call(head, 3),
        _ => None,
    }
}
