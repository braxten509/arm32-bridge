//! Calls of Metal functions that do more than give back a value.
//!
//! These are atomics, and those that fill in a second answer. Used by `msl_expressions.rs`. Uses
//! `msl_scope`, `msl_types`, `glsl_shapes` and `air_math`.
//!
//! Main parts, in order: `atomic`, the memory word it works on, and `special_call`.

use super::air_math::split_number;
use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::msl_scope::{convert, Term, Translator};
use super::msl_types::MslExpression;

/// Flags mentioned in a `mem_flags` argument to a barrier or fence call.
#[derive(Default)]
struct MemoryFlags {
    device: bool,
    threadgroup: bool,
    texture: bool,
}

fn memory_flags_in(expression: &MslExpression) -> MemoryFlags {
    let mut flags = MemoryFlags::default();
    collect_memory_flags(expression, &mut flags);
    flags
}

fn collect_memory_flags(expression: &MslExpression, flags: &mut MemoryFlags) {
    match expression {
        MslExpression::Ident(name) => {
            if name.contains("mem_texture") {
                flags.texture = true;
            }
            if name.contains("mem_device") {
                flags.device = true;
            }
            if name.contains("mem_threadgroup") {
                flags.threadgroup = true;
            }
        }
        MslExpression::Binary { left, right, .. } => {
            collect_memory_flags(left, flags);
            collect_memory_flags(right, flags);
        }
        MslExpression::Unary { operand, .. }
        | MslExpression::Cast {
            expression: operand, ..
        } => {
            collect_memory_flags(operand, flags);
        }
        _ => {}
    }
}

impl Translator<'_> {
    /// Translates `threadgroup_barrier`, `simdgroup_barrier`, and `atomic_thread_fence`.
    pub(super) fn barrier_call(&mut self, name: &str, arguments: &[MslExpression]) -> Option<Term> {
        let flags = arguments.first().map(memory_flags_in).unwrap_or_default();
        let compute = self.stage == super::ShaderStage::Compute;
        match name {
            "threadgroup_barrier" => {
                if flags.texture {
                    self.pending.push("memoryBarrierImage();".to_string());
                }
                if flags.device {
                    self.pending.push("memoryBarrierBuffer();".to_string());
                }
                if flags.threadgroup && compute {
                    self.pending.push("memoryBarrierShared();".to_string());
                }
                Some(Term::Nothing("barrier()".to_string()))
            }
            "simdgroup_barrier" => {
                let call = super::glsl_subgroups::subgroup_barrier(
                    &mut self.helpers,
                    flags.device,
                    flags.threadgroup && compute,
                    flags.texture,
                );
                Some(Term::Nothing(call))
            }
            "atomic_thread_fence" => {
                let function = if flags.texture && !flags.device && !flags.threadgroup {
                    "memoryBarrierImage()"
                } else {
                    "memoryBarrier()"
                };
                Some(Term::Nothing(function.to_string()))
            }
            _ => None,
        }
    }

    /// `atomic_fetch_add_explicit(address, value, order)` and its like, on whole numbers.
    pub(super) fn atomic(&mut self, name: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        let unsupported = || format!("'{name}' is not supported");
        let address = arguments.first().ok_or_else(unsupported)?;
        let operation = name.trim_start_matches("atomic_").trim_end_matches("_explicit");
        // Metal loads through a pointer to `const` too; everything else needs memory it may write.
        let (word, held, shape) = self.atomic_word(address, operation != "load")?;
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
        if is_signed && held == Scalar::Uint && matches!(operation.trim_start_matches("fetch_"), "min" | "max") {
            let compare_op = operation.trim_start_matches("fetch_");
            let current = self.temporary();
            let previous = self.temporary();
            let next_bits = self.temporary();
            self.pending.push(format!("uint {answer} = 0u;"));
            self.pending.push(format!("uint {current} = {word};"));
            self.pending.push(format!(
                "for (;;) {{ uint {next_bits} = uint({compare_op}(int({current}), int({given}))); \
                 uint {previous} = atomicCompSwap({word}, {current}, {next_bits}); \
                 if ({previous} == {current}) {{ {answer} = {previous}; break; }} \
                 {current} = {previous}; }}"
            ));
            return convert(answer, &result, &shape).map(|text| Term::value(text, shape));
        }
        let function = match operation.trim_start_matches("fetch_") {
            "add" => "atomicAdd",
            "sub" => {
                // Whole numbers wrap around, so adding the negative takes away.
                given = format!("(~({given}) + {})", if held == Scalar::Uint { "1u" } else { "1" });
                "atomicAdd"
            }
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
    fn atomic_word(&mut self, address: &MslExpression, writes: bool) -> Result<(String, Scalar, Shape), String> {
        let whole = |shape: &Shape| matches!(shape, Shape::Scalar(Scalar::Int | Scalar::Uint));
        match self.expression(address)? {
            Term::Place { buffer, offset, shape }
            | Term::Pointer {
                buffer,
                offset,
                element: shape,
            } if whole(&shape) => {
                let writable = self.buffers[buffer].writable;
                if writes && !writable {
                    return Err("writing to a read-only buffer".to_string());
                }
                if writable && !self.buffers[buffer].is_storage {
                    self.needs_storage.insert(self.buffers[buffer].metal_index);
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
            ("spvDepthCast" | "spvTextureCast", [texture]) => {
                let is_depth = name == "spvDepthCast";
                match self.expression(texture)? {
                    Term::Texture { name, mut texture } => {
                        if is_depth {
                            texture.depth = true;
                        }
                        Ok(Some(Term::Texture { name, texture }))
                    }
                    Term::TextureChoice {
                        names,
                        remaining_dimensions,
                        mut texture,
                        index,
                    } => {
                        if !remaining_dimensions.is_empty() {
                            return Err(format!("'{name}' needs a single texture"));
                        }
                        if is_depth {
                            texture.depth = true;
                        }
                        Ok(Some(Term::TextureChoice {
                            names,
                            remaining_dimensions,
                            texture,
                            index,
                        }))
                    }
                    _ => Err(format!("'{name}' needs a texture")),
                }
            }
            ("spvGatherSwizzle", [texture_expr, sampler_expr, swizzle_expr, component_expr, rest @ ..]) => {
                let receiver = self.expression(texture_expr)?;
                let swizzle_bits = self.value_as(swizzle_expr, &Shape::Scalar(Scalar::Uint))?;
                let component_index = match component_expr {
                    MslExpression::Ident(ident) => match ident.rsplit("::").next().unwrap_or_default() {
                        "x" => 0u32,
                        "y" => 1u32,
                        "z" => 2u32,
                        "w" => 3u32,
                        _ => 0u32,
                    },
                    _ => 0u32,
                };
                let gather_channel = |this: &mut Self, channel: &str| -> Result<(String, Shape), String> {
                    let mut gather_args = Vec::with_capacity(rest.len() + 2);
                    gather_args.push(sampler_expr.clone());
                    gather_args.extend(rest.iter().cloned());
                    gather_args.push(MslExpression::Ident(format!("component::{channel}")));
                    let term = this.method(receiver.clone(), "gather", &gather_args)?;
                    this.read(term)
                };
                let default_channel = ["x", "y", "z", "w"][component_index as usize];
                let (default_gather, shape) = gather_channel(self, default_channel)?;
                let (red_gather, _) = gather_channel(self, "x")?;
                let (green_gather, _) = gather_channel(self, "y")?;
                let (blue_gather, _) = gather_channel(self, "z")?;
                let (alpha_gather, _) = gather_channel(self, "w")?;
                let result = self.temporary();
                let zero = shape.zero();
                let one = format!("{}(1)", shape.glsl());
                let code = format!("(({swizzle_bits} >> {}u) & 255u)", component_index * 8);
                self.pending.push(format!("{};", shape.declare(&result)));
                self.pending.push(format!(
                    "switch ({code}) {{ \
                     case 1u: {result} = {zero}; break; \
                     case 2u: {result} = {one}; break; \
                     case 3u: {result} = {red_gather}; break; \
                     case 4u: {result} = {green_gather}; break; \
                     case 5u: {result} = {blue_gather}; break; \
                     case 6u: {result} = {alpha_gather}; break; \
                     default: {result} = {default_gather}; break; }}"
                ));
                Ok(Some(Term::value(result, shape)))
            }
            ("spvGatherCompareSwizzle", [texture_expr, sampler_expr, swizzle_expr, rest @ ..]) => {
                let receiver = self.expression(texture_expr)?;
                let swizzle_bits = self.value_as(swizzle_expr, &Shape::Scalar(Scalar::Uint))?;
                let mut gather_args = Vec::with_capacity(rest.len() + 1);
                gather_args.push(sampler_expr.clone());
                gather_args.extend(rest.iter().cloned());
                let term = self.method(receiver, "gather_compare", &gather_args)?;
                let (gathered, shape) = self.read(term)?;
                let result = self.temporary();
                let zero = shape.zero();
                let one = format!("{}(1.0)", shape.glsl());
                self.pending.push(format!("{};", shape.declare(&result)));
                self.pending.push(format!(
                    "switch ({swizzle_bits} & 255u) {{ \
                     case 1u: {result} = {zero}; break; \
                     case 2u: {result} = {one}; break; \
                     default: {result} = {gathered}; break; }}"
                ));
                Ok(Some(Term::value(result, shape)))
            }
            ("spvGatherConstOffsets", [texture_expr, sampler_expr, offsets_expr, component_expr, rest @ ..]) => {
                let receiver = self.expression(texture_expr)?;
                let mut lanes = Vec::with_capacity(4);
                let mut result_shape = Shape::Vector(Scalar::Float, 4);
                for index in 0..4 {
                    let offset_item = MslExpression::Index {
                        receiver: Box::new(offsets_expr.clone()),
                        index: Box::new(MslExpression::IntLiteral(index.to_string())),
                    };
                    let mut gather_args = Vec::with_capacity(rest.len() + 3);
                    gather_args.push(sampler_expr.clone());
                    gather_args.extend(rest.iter().cloned());
                    gather_args.push(offset_item);
                    gather_args.push(component_expr.clone());
                    let term = self.method(receiver.clone(), "gather", &gather_args)?;
                    let (gathered, shape) = self.read(term)?;
                    result_shape = shape;
                    lanes.push(format!("({gathered}).w"));
                }
                Ok(Some(Term::value(
                    format!("{}({})", result_shape.glsl(), lanes.join(", ")),
                    result_shape,
                )))
            }
            ("spvGatherCompareConstOffsets", [texture_expr, sampler_expr, offsets_expr, rest @ ..]) => {
                let receiver = self.expression(texture_expr)?;
                let mut lanes = Vec::with_capacity(4);
                let mut result_shape = Shape::Vector(Scalar::Float, 4);
                for index in 0..4 {
                    let offset_item = MslExpression::Index {
                        receiver: Box::new(offsets_expr.clone()),
                        index: Box::new(MslExpression::IntLiteral(index.to_string())),
                    };
                    let mut gather_args = Vec::with_capacity(rest.len() + 2);
                    gather_args.push(sampler_expr.clone());
                    gather_args.extend(rest.iter().cloned());
                    gather_args.push(offset_item);
                    let term = self.method(receiver.clone(), "gather_compare", &gather_args)?;
                    let (gathered, shape) = self.read(term)?;
                    result_shape = shape;
                    lanes.push(format!("({gathered}).w"));
                }
                Ok(Some(Term::value(
                    format!("{}({})", result_shape.glsl(), lanes.join(", ")),
                    result_shape,
                )))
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

    /// A value for a texture atomic, which Metal may give as four numbers of which the first counts.
    fn one_number(&mut self, given: &MslExpression, scalar: &Shape) -> Result<String, String> {
        let (text, shape) = self.value_of(given)?;
        match shape.base() {
            Some(base) if shape.lanes() > 1 => convert(format!("({text}).x"), &Shape::Scalar(base), scalar),
            _ => convert(text, &shape, scalar),
        }
    }

    /// Texture atomic operations lowered to GLSL ES `imageAtomic*` (`GL_OES_shader_image_atomic`).
    pub(crate) fn texture_atomic(
        &mut self,
        name: &str,
        texture: &TextureShape,
        method: &str,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        if !texture.written {
            return Err("atomic operation on a texture not declared writable".to_string());
        }
        self.mark_image_atomic(name);
        let scalar = Shape::Scalar(texture.sample);
        if method == "atomic_compare_exchange_weak" {
            let (position, next) = self.pixel(texture, name, arguments, 0)?;
            let expected = arguments
                .get(next)
                .ok_or_else(|| "'atomic_compare_exchange_weak' needs expected value".to_string())?;
            let desired = arguments
                .get(next + 1)
                .ok_or_else(|| "'atomic_compare_exchange_weak' needs desired value".to_string())?;
            let Term::Value {
                text: expected_text,
                shape: expected_shape,
                assignable: true,
            } = self.expression(expected)?
            else {
                return Err("'atomic_compare_exchange_weak' needs an assignable expected value".to_string());
            };
            let expected_lane = if expected_shape.lanes() > 1 {
                format!("{expected_text}.x")
            } else {
                expected_text.clone()
            };
            let expected_lane_shape = Shape::Scalar(expected_shape.base().unwrap_or(texture.sample));
            let expected_scalar = convert(expected_lane.clone(), &expected_lane_shape, &scalar)?;
            let desired_scalar = self.one_number(desired, &scalar)?;
            let previous = self.temporary();
            self.pending.push(format!(
                "{} = imageAtomicCompSwap({name}, {position}, {expected_scalar}, {desired_scalar});",
                scalar.declare(&previous)
            ));
            let matched = self.temporary();
            self.pending
                .push(format!("bool {matched} = ({previous} == {expected_scalar});"));
            let written_back = convert(previous, &scalar, &expected_lane_shape)?;
            self.pending.push(format!("{expected_lane} = {written_back};"));
            return Ok(Term::value(matched, Shape::Scalar(Scalar::Bool)));
        }
        let (position, next) = self.pixel(texture, name, arguments, 0)?;
        let value = match arguments.get(next) {
            // Adding nothing gives back what is there.
            _ if method == "atomic_load" => format!("{}(0)", scalar.glsl()),
            Some(given) => self.one_number(given, &scalar)?,
            None => return Err(format!("'{method}' needs a value")),
        };
        let value = match method {
            // Whole numbers wrap around, so adding the negative takes away.
            "atomic_fetch_sub" => format!("(~({value}) + {}(1))", scalar.glsl()),
            _ => value,
        };
        let glsl_function = match method {
            "atomic_fetch_add" | "atomic_fetch_sub" | "atomic_load" => "imageAtomicAdd",
            "atomic_fetch_min" => "imageAtomicMin",
            "atomic_fetch_max" => "imageAtomicMax",
            "atomic_fetch_and" => "imageAtomicAnd",
            "atomic_fetch_or" => "imageAtomicOr",
            "atomic_fetch_xor" => "imageAtomicXor",
            "atomic_exchange" | "atomic_store" => "imageAtomicExchange",
            _ => return Err(format!("texture method '{method}' is not supported")),
        };
        let answer = self.temporary();
        self.pending.push(format!(
            "{} = {glsl_function}({name}, {position}, {value});",
            scalar.declare(&answer)
        ));
        Ok(Term::value(
            format!("{}({answer})", Shape::Vector(texture.sample, 4).glsl()),
            Shape::Vector(texture.sample, 4),
        ))
    }
}
