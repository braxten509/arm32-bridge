//! Core Image Kernel Language (CIKL) statement/expression evaluator and math builtins.
//!
//! Used by `super::kernel_language`. Uses `super::kernel_ast`.
//!
//! Main parts, in order: `evaluate_kernel`, `EvalContext`, statement/expression evaluation,
//! sampler reads, and math/vector builtins.

use std::collections::HashMap;

use super::kernel_ast::{
    AssignOp, BinaryOp, BoundSampler, Expression, ParsedKernel, Statement, UnaryOp, Value, MAX_LOOP_STEPS,
};
use super::shapes::FilterMode;

/// Evaluates a parsed kernel at output pixel coordinate `(coord_x, coord_y)`.
pub(super) fn evaluate_kernel(
    kernel: &ParsedKernel,
    coord: [f32; 2],
    samplers: &[BoundSampler<'_>],
    arguments: &[Value],
) -> Value {
    let mut variables: HashMap<String, Value> = HashMap::new();
    for (param, value) in kernel.params.iter().zip(arguments.iter()) {
        variables.insert(param.name.clone(), *value);
    }
    let state = EvalContext { coord, samplers };
    if let Some(returned) = exec_block(&kernel.body, &mut variables, &state) {
        return returned;
    }
    if kernel.return_components == 2 {
        Value::Vec2(coord)
    } else {
        Value::Vec4([0.0, 0.0, 0.0, 0.0])
    }
}

struct EvalContext<'a> {
    coord: [f32; 2],
    samplers: &'a [BoundSampler<'a>],
}

fn exec_block(
    statements: &[Statement],
    variables: &mut HashMap<String, Value>,
    state: &EvalContext<'_>,
) -> Option<Value> {
    for statement in statements {
        if let Some(returned) = exec_statement(statement, variables, state) {
            return Some(returned);
        }
    }
    None
}

fn exec_statement(
    statement: &Statement,
    variables: &mut HashMap<String, Value>,
    state: &EvalContext<'_>,
) -> Option<Value> {
    match statement {
        Statement::Declare { name, init } => {
            let value = init
                .as_ref()
                .map_or(Value::Float(0.0), |expr| eval_expr(expr, variables, state));
            variables.insert(name.clone(), value);
            None
        }
        Statement::Assign {
            target,
            swizzle,
            operator,
            value,
        } => {
            let right = eval_expr(value, variables, state);
            let current = variables.get(target).copied().unwrap_or(Value::Float(0.0));
            let updated = if let Some(mask) = swizzle {
                let mut lanes = current.as_vec4();
                let incoming = right.components();
                for (position, letter) in mask.chars().enumerate() {
                    if let Some(lane) = swizzle_lane(letter) {
                        let source_value = incoming.get(position).copied().unwrap_or(incoming[0]);
                        lanes[lane] = apply_assign_scalar(lanes[lane], source_value, *operator);
                    }
                }
                match current {
                    Value::Vec2(_) => Value::Vec2([lanes[0], lanes[1]]),
                    Value::Vec3(_) => Value::Vec3([lanes[0], lanes[1], lanes[2]]),
                    _ => Value::Vec4(lanes),
                }
            } else {
                match operator {
                    AssignOp::Set => right,
                    AssignOp::Add => apply_binary(BinaryOp::Add, current, right),
                    AssignOp::Sub => apply_binary(BinaryOp::Sub, current, right),
                    AssignOp::Mul => apply_binary(BinaryOp::Mul, current, right),
                    AssignOp::Div => apply_binary(BinaryOp::Div, current, right),
                }
            };
            variables.insert(target.clone(), updated);
            None
        }
        Statement::Return(expr) => Some(
            expr.as_ref()
                .map_or(Value::Float(0.0), |item| eval_expr(item, variables, state)),
        ),
        Statement::If {
            condition,
            then_body,
            else_body,
        } => {
            if eval_expr(condition, variables, state).as_bool() {
                exec_block(then_body, variables, state)
            } else {
                exec_block(else_body, variables, state)
            }
        }
        Statement::While { condition, body } => {
            for _ in 0..MAX_LOOP_STEPS {
                if !eval_expr(condition, variables, state).as_bool() {
                    break;
                }
                if let Some(returned) = exec_block(body, variables, state) {
                    return Some(returned);
                }
            }
            None
        }
        Statement::For {
            init,
            condition,
            step,
            body,
        } => {
            if let Some(init_stmt) = init {
                exec_statement(init_stmt, variables, state);
            }
            for _ in 0..MAX_LOOP_STEPS {
                if let Some(cond_expr) = condition {
                    if !eval_expr(cond_expr, variables, state).as_bool() {
                        break;
                    }
                }
                if let Some(returned) = exec_block(body, variables, state) {
                    return Some(returned);
                }
                if let Some(step_stmt) = step {
                    exec_statement(step_stmt, variables, state);
                }
            }
            None
        }
        Statement::Expression(expr) => {
            let _ = eval_expr(expr, variables, state);
            None
        }
    }
}

fn eval_expr(expr: &Expression, variables: &HashMap<String, Value>, state: &EvalContext<'_>) -> Value {
    match expr {
        Expression::Number(number) => Value::Float(*number),
        Expression::Bool(flag) => Value::Bool(*flag),
        Expression::Variable(name) => variables.get(name).copied().unwrap_or(Value::Float(0.0)),
        Expression::Unary(UnaryOp::Negate, inner) => {
            let items: Vec<f32> = eval_expr(inner, variables, state)
                .components()
                .into_iter()
                .map(|number| -number)
                .collect();
            Value::from_components(&items)
        }
        Expression::Unary(UnaryOp::Not, inner) => Value::Bool(!eval_expr(inner, variables, state).as_bool()),
        Expression::Binary(operator, left, right) => {
            let left_value = eval_expr(left, variables, state);
            let right_value = eval_expr(right, variables, state);
            apply_binary(*operator, left_value, right_value)
        }
        Expression::Ternary(condition, when_true, when_false) => {
            if eval_expr(condition, variables, state).as_bool() {
                eval_expr(when_true, variables, state)
            } else {
                eval_expr(when_false, variables, state)
            }
        }
        Expression::Field(base, field) => {
            let value = eval_expr(base, variables, state);
            let items = value.components();
            let selected: Vec<f32> = field
                .chars()
                .filter_map(|letter| swizzle_lane(letter).map(|lane| items.get(lane).copied().unwrap_or(0.0)))
                .collect();
            Value::from_components(&selected)
        }
        Expression::Index(base, index) => {
            let items = eval_expr(base, variables, state).components();
            let position = eval_expr(index, variables, state).as_f32().max(0.0) as usize;
            Value::Float(items.get(position).copied().unwrap_or(0.0))
        }
        Expression::Method(receiver, method, arguments) => {
            let target = eval_expr(receiver, variables, state);
            let evaluated: Vec<Value> = arguments.iter().map(|item| eval_expr(item, variables, state)).collect();
            eval_method(target, method, &evaluated, state)
        }
        Expression::Call(name, arguments) => {
            let evaluated: Vec<Value> = arguments.iter().map(|item| eval_expr(item, variables, state)).collect();
            eval_builtin(name, &evaluated, state)
        }
    }
}

fn eval_method(target: Value, method: &str, arguments: &[Value], state: &EvalContext<'_>) -> Value {
    match method {
        "coord" => Value::Vec2(state.coord),
        "sample" => {
            let point = arguments.first().map_or(state.coord, |item| item.as_vec2());
            sample_at(target, point, state)
        }
        "transform" => arguments.first().copied().unwrap_or(Value::Vec2(state.coord)),
        "extent" => {
            if let Value::SamplerIndex(index) = target {
                if let Some(bound) = state.samplers.get(index) {
                    return Value::Vec4([bound.origin[0], bound.origin[1], bound.size[0], bound.size[1]]);
                }
            }
            Value::Vec4([0.0; 4])
        }
        "size" => {
            if let Value::SamplerIndex(index) = target {
                if let Some(bound) = state.samplers.get(index) {
                    return Value::Vec2(bound.size);
                }
            }
            Value::Vec2([0.0, 0.0])
        }
        "origin" => {
            if let Value::SamplerIndex(index) = target {
                if let Some(bound) = state.samplers.get(index) {
                    return Value::Vec2(bound.origin);
                }
            }
            Value::Vec2([0.0, 0.0])
        }
        _ => Value::Float(0.0),
    }
}

fn eval_builtin(name: &str, arguments: &[Value], state: &EvalContext<'_>) -> Value {
    match name {
        "destCoord" => Value::Vec2(state.coord),
        "samplerCoord" => Value::Vec2(state.coord),
        "samplerTransform" => arguments.get(1).copied().unwrap_or(Value::Vec2(state.coord)),
        "samplerOrigin" => {
            if let Some(Value::SamplerIndex(index)) = arguments.first() {
                if let Some(bound) = state.samplers.get(*index) {
                    return Value::Vec2(bound.origin);
                }
            }
            Value::Vec2([0.0, 0.0])
        }
        "samplerSize" => {
            if let Some(Value::SamplerIndex(index)) = arguments.first() {
                if let Some(bound) = state.samplers.get(*index) {
                    return Value::Vec2(bound.size);
                }
            }
            Value::Vec2([0.0, 0.0])
        }
        "samplerExtent" => {
            if let Some(Value::SamplerIndex(index)) = arguments.first() {
                if let Some(bound) = state.samplers.get(*index) {
                    return Value::Vec4([bound.origin[0], bound.origin[1], bound.size[0], bound.size[1]]);
                }
            }
            Value::Vec4([0.0; 4])
        }
        "sample" => {
            let sampler = arguments.first().copied().unwrap_or(Value::SamplerIndex(0));
            let point = arguments.get(1).map_or(state.coord, |item| item.as_vec2());
            sample_at(sampler, point, state)
        }
        "premultiply" => {
            let pixel = arguments.first().map_or([0.0; 4], |item| item.as_vec4());
            Value::Vec4([pixel[0] * pixel[3], pixel[1] * pixel[3], pixel[2] * pixel[3], pixel[3]])
        }
        "unpremultiply" => {
            let pixel = arguments.first().map_or([0.0; 4], |item| item.as_vec4());
            if pixel[3] > 0.0 {
                Value::Vec4([pixel[0] / pixel[3], pixel[1] / pixel[3], pixel[2] / pixel[3], pixel[3]])
            } else {
                Value::Vec4([0.0; 4])
            }
        }
        "float" | "half" | "int" | "uint" => Value::Float(arguments.first().map_or(0.0, |item| item.as_f32())),
        "vec2" | "float2" | "half2" => construct_vector(2, arguments),
        "vec3" | "float3" | "half3" => construct_vector(3, arguments),
        "vec4" | "float4" | "half4" => construct_vector(4, arguments),
        "abs" => map_unary(arguments, f32::abs),
        "floor" => map_unary(arguments, f32::floor),
        "ceil" => map_unary(arguments, f32::ceil),
        "round" => map_unary(arguments, f32::round),
        "fract" => map_unary(arguments, |number| number - number.floor()),
        "sqrt" => map_unary(arguments, |number| number.max(0.0).sqrt()),
        "inversesqrt" | "rsqrt" => map_unary(arguments, |number| 1.0 / number.max(1.0e-12).sqrt()),
        "sin" => map_unary(arguments, f32::sin),
        "cos" => map_unary(arguments, f32::cos),
        "tan" => map_unary(arguments, f32::tan),
        "asin" => map_unary(arguments, |number| number.clamp(-1.0, 1.0).asin()),
        "acos" => map_unary(arguments, |number| number.clamp(-1.0, 1.0).acos()),
        "exp" => map_unary(arguments, f32::exp),
        "exp2" => map_unary(arguments, f32::exp2),
        "log" => map_unary(arguments, |number| number.max(1.0e-12).ln()),
        "log2" => map_unary(arguments, |number| number.max(1.0e-12).log2()),
        "sign" => map_unary(arguments, |number| {
            if number > 0.0 {
                1.0
            } else if number < 0.0 {
                -1.0
            } else {
                0.0
            }
        }),
        "saturate" => map_unary(arguments, |number| number.clamp(0.0, 1.0)),
        "min" => map_binary(arguments, f32::min),
        "max" => map_binary(arguments, f32::max),
        "pow" => map_binary(arguments, f32::powf),
        "mod" | "fmod" => map_binary(arguments, |left, right| left - right * (left / right).floor()),
        "atan" | "atan2" => {
            if arguments.len() >= 2 {
                map_binary(arguments, f32::atan2)
            } else {
                map_unary(arguments, f32::atan)
            }
        }
        "step" => map_binary(arguments, |edge, value| if value < edge { 0.0 } else { 1.0 }),
        "clamp" => map_ternary(arguments, |value, low, high| value.max(low).min(high)),
        "mix" => map_ternary(arguments, |first, second, share| first + (second - first) * share),
        "smoothstep" => map_ternary(arguments, |edge0, edge1, value| {
            let share = ((value - edge0) / (edge1 - edge0).max(1.0e-6)).clamp(0.0, 1.0);
            share * share * (3.0 - 2.0 * share)
        }),
        "dot" => {
            let first = arguments.first().map_or_else(Vec::new, |item| item.components());
            let second = arguments.get(1).map_or_else(Vec::new, |item| item.components());
            let total: f32 = first.iter().zip(second.iter()).map(|(one, two)| one * two).sum();
            Value::Float(total)
        }
        "length" => {
            let items = arguments.first().map_or_else(Vec::new, |item| item.components());
            Value::Float(items.iter().map(|item| item * item).sum::<f32>().sqrt())
        }
        "distance" => {
            let first = arguments.first().map_or_else(Vec::new, |item| item.components());
            let second = arguments.get(1).map_or_else(Vec::new, |item| item.components());
            let squared: f32 = first
                .iter()
                .zip(second.iter())
                .map(|(one, two)| (one - two) * (one - two))
                .sum();
            Value::Float(squared.sqrt())
        }
        "normalize" => {
            let items = arguments.first().map_or_else(Vec::new, |item| item.components());
            let len = items.iter().map(|item| item * item).sum::<f32>().sqrt().max(1.0e-12);
            let scaled: Vec<f32> = items.into_iter().map(|item| item / len).collect();
            Value::from_components(&scaled)
        }
        _ => Value::Float(0.0),
    }
}

fn sample_at(sampler: Value, point: [f32; 2], state: &EvalContext<'_>) -> Value {
    let index = match sampler {
        Value::SamplerIndex(index) => index,
        _ => 0,
    };
    let Some(bound) = state.samplers.get(index) else {
        return Value::Vec4([0.0; 4]);
    };
    let pixel = match bound.filter {
        FilterMode::Nearest => bound.raster.get(point[0].floor() as i64, point[1].floor() as i64),
        FilterMode::Linear => bound.raster.sample(point[0] as f64, point[1] as f64),
    };
    Value::Vec4(pixel)
}

fn construct_vector(width: usize, arguments: &[Value]) -> Value {
    let mut flat = Vec::new();
    for item in arguments {
        flat.extend(item.components());
    }
    if flat.len() == 1 {
        let single = flat[0];
        return Value::from_components(&vec![single; width]);
    }
    flat.resize(width, 0.0);
    Value::from_components(&flat[..width])
}

fn map_unary(arguments: &[Value], function: impl Fn(f32) -> f32) -> Value {
    let items: Vec<f32> = arguments
        .first()
        .map_or_else(|| vec![0.0], |item| item.components())
        .into_iter()
        .map(function)
        .collect();
    Value::from_components(&items)
}

fn map_binary(arguments: &[Value], function: impl Fn(f32, f32) -> f32) -> Value {
    let first = arguments.first().map_or_else(|| vec![0.0], |item| item.components());
    let second = arguments.get(1).map_or_else(|| vec![0.0], |item| item.components());
    let width = first.len().max(second.len());
    let mut output = Vec::with_capacity(width);
    for i in 0..width {
        let left = first[i % first.len()];
        let right = second[i % second.len()];
        output.push(function(left, right));
    }
    Value::from_components(&output)
}

fn map_ternary(arguments: &[Value], function: impl Fn(f32, f32, f32) -> f32) -> Value {
    let first = arguments.first().map_or_else(|| vec![0.0], |item| item.components());
    let second = arguments.get(1).map_or_else(|| vec![0.0], |item| item.components());
    let third = arguments.get(2).map_or_else(|| vec![0.0], |item| item.components());
    let width = first.len().max(second.len()).max(third.len());
    let mut output = Vec::with_capacity(width);
    for i in 0..width {
        output.push(function(
            first[i % first.len()],
            second[i % second.len()],
            third[i % third.len()],
        ));
    }
    Value::from_components(&output)
}

fn apply_binary(operator: BinaryOp, left: Value, right: Value) -> Value {
    match operator {
        BinaryOp::And => Value::Bool(left.as_bool() && right.as_bool()),
        BinaryOp::Or => Value::Bool(left.as_bool() || right.as_bool()),
        BinaryOp::Less => Value::Bool(left.as_f32() < right.as_f32()),
        BinaryOp::LessEqual => Value::Bool(left.as_f32() <= right.as_f32()),
        BinaryOp::Greater => Value::Bool(left.as_f32() > right.as_f32()),
        BinaryOp::GreaterEqual => Value::Bool(left.as_f32() >= right.as_f32()),
        BinaryOp::Equal => Value::Bool((left.as_f32() - right.as_f32()).abs() < 1.0e-6),
        BinaryOp::NotEqual => Value::Bool((left.as_f32() - right.as_f32()).abs() >= 1.0e-6),
        BinaryOp::Add => map_binary(&[left, right], |one, two| one + two),
        BinaryOp::Sub => map_binary(&[left, right], |one, two| one - two),
        BinaryOp::Mul => map_binary(&[left, right], |one, two| one * two),
        BinaryOp::Div => map_binary(&[left, right], |one, two| if two != 0.0 { one / two } else { 0.0 }),
        BinaryOp::Mod => map_binary(&[left, right], |one, two| if two != 0.0 { one % two } else { 0.0 }),
    }
}

fn apply_assign_scalar(current: f32, incoming: f32, operator: AssignOp) -> f32 {
    match operator {
        AssignOp::Set => incoming,
        AssignOp::Add => current + incoming,
        AssignOp::Sub => current - incoming,
        AssignOp::Mul => current * incoming,
        AssignOp::Div => {
            if incoming != 0.0 {
                current / incoming
            } else {
                0.0
            }
        }
    }
}

fn swizzle_lane(letter: char) -> Option<usize> {
    match letter {
        'x' | 'r' => Some(0),
        'y' | 'g' => Some(1),
        'z' | 'b' => Some(2),
        'w' | 'a' => Some(3),
        _ => None,
    }
}
