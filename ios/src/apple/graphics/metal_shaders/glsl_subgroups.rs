//! Translates Metal SIMD-group and quad-group operations into GLSL ES with subgroup extensions.
//!
//! Used by `msl_builtins.rs`, `air_intrinsics.rs` and `glsl_shapes::with_extensions`. A chip without
//! an extension runs every thread as a group of its own, which Metal's rules allow. Uses
//! `glsl_shapes`.
//!
//! Main parts, in order: `subgroup_call`, the GLSL behind each operation, and the shader's opening
//! lines.

use super::glsl_shapes::{Scalar, Shape};

/// The extensions, each of which a chip may have or lack on its own.
const EXTENSIONS: [&str; 7] = [
    "basic",
    "vote",
    "arithmetic",
    "ballot",
    "shuffle",
    "shuffle_relative",
    "quad",
];

/// Declares the GLSL function for one operation and says how to call it and what it gives.
///
/// `None` for an operation GLSL ES has no way to do.
pub(crate) fn subgroup_call(
    helpers: &mut String,
    operation: &str,
    arguments: &[(String, Shape)],
) -> Option<(String, Shape)> {
    let (first, shape) = match arguments.first() {
        Some((text, shape)) => (Some(text.clone()), shape.clone()),
        None => (None, Shape::Scalar(Scalar::Bool)),
    };
    // Which thread to take from, or how far.
    let other = arguments.get(1).map(|(text, _)| format!("uint({text})"));
    let kind = shape.glsl();
    let (feature, real) = match operation.strip_prefix("simd_") {
        Some(rest) => whole_group(rest)?,
        None => quad(operation.strip_prefix("quad_")?, &kind)?,
    };
    let fallback = match operation.split_once('_').map(|(_, rest)| rest) {
        Some("prefix_exclusive_sum") => shape.zero(),
        Some("prefix_exclusive_product") => format!("{kind}(1)"),
        Some("is_first") => "true".to_string(),
        _ => "value".to_string(),
    };
    let mut parameters = Vec::new();
    let mut passed = Vec::new();
    if let Some(first) = first {
        parameters.push(format!("{kind} value"));
        passed.push(first);
    }
    if let Some(other) = other {
        parameters.push("uint other".to_string());
        passed.push(other);
    }
    let name = format!("metal_{operation}");
    let heading = format!("{kind} {name}({})", parameters.join(", "));
    if !helpers.contains(&heading) {
        let definition = format!(
            "#if defined(GL_KHR_shader_subgroup_{feature})\n{heading} {{ return {real}; }}\n\
             #else\n{heading} {{ return {fallback}; }}\n#endif\n"
        );
        helpers.push_str(&definition);
    }
    Some((format!("{name}({})", passed.join(", ")), shape))
}

/// The extension and expression of an operation over a whole SIMD group.
fn whole_group(operation: &str) -> Option<(&'static str, String)> {
    let arithmetic = |function: &str| Some(("arithmetic", format!("{function}(value)")));
    let shuffle = |feature: &'static str, function: &str| Some((feature, format!("{function}(value, other)")));
    match operation {
        "sum" => arithmetic("subgroupAdd"),
        "product" => arithmetic("subgroupMul"),
        "max" => arithmetic("subgroupMax"),
        "min" => arithmetic("subgroupMin"),
        "and" => arithmetic("subgroupAnd"),
        "or" => arithmetic("subgroupOr"),
        "xor" => arithmetic("subgroupXor"),
        "prefix_inclusive_sum" => arithmetic("subgroupInclusiveAdd"),
        "prefix_exclusive_sum" => arithmetic("subgroupExclusiveAdd"),
        "prefix_inclusive_product" => arithmetic("subgroupInclusiveMul"),
        "prefix_exclusive_product" => arithmetic("subgroupExclusiveMul"),
        "any" => Some(("vote", "subgroupAny(value)".to_string())),
        "all" => Some(("vote", "subgroupAll(value)".to_string())),
        "is_first" => Some(("basic", "subgroupElect()".to_string())),
        "broadcast_first" => Some(("ballot", "subgroupBroadcastFirst(value)".to_string())),
        // A broadcast's thread may be worked out as it runs, which only a shuffle allows.
        "broadcast" | "shuffle" => shuffle("shuffle", "subgroupShuffle"),
        "shuffle_xor" => shuffle("shuffle", "subgroupShuffleXor"),
        "shuffle_up" => shuffle("shuffle_relative", "subgroupShuffleUp"),
        "shuffle_down" => shuffle("shuffle_relative", "subgroupShuffleDown"),
        "rotate" | "shuffle_rotate_down" => {
            let from = "(gl_SubgroupInvocationID + other) % gl_SubgroupSize";
            Some(("shuffle", format!("subgroupShuffle(value, {from})")))
        }
        "shuffle_rotate_up" => {
            let from = "(gl_SubgroupInvocationID + gl_SubgroupSize - (other % gl_SubgroupSize)) % gl_SubgroupSize";
            Some(("shuffle", format!("subgroupShuffle(value, {from})")))
        }
        _ => None,
    }
}

/// The same over the four threads of a quad group.
fn quad(operation: &str, kind: &str) -> Option<(&'static str, String)> {
    const ACROSS: &str = "subgroupQuadSwapHorizontal(value)";
    const DOWN: &str = "subgroupQuadSwapVertical(value)";
    const OVER: &str = "subgroupQuadSwapDiagonal(value)";
    let joined = |mark: &str| format!("value {mark} {ACROSS} {mark} {DOWN} {mark} {OVER}");
    let chosen = |function: &str| format!("{function}({function}(value, {ACROSS}), {function}({DOWN}, {OVER}))");
    let lane = |thread: u32| format!("subgroupQuadBroadcast(value, {thread}u)");
    // The thread to take from has to be written out for this call.
    let from = |thread: &str| {
        let (first, second, third, last) = (lane(0), lane(1), lane(2), lane(3));
        format!("{thread} == 0u ? {first} : {thread} == 1u ? {second} : {thread} == 2u ? {third} : {last}")
    };
    let text = match operation {
        "sum" => joined("+"),
        "product" => joined("*"),
        "and" if kind.starts_with("bool") => joined("&&"),
        "or" | "any" if kind.starts_with("bool") => joined("||"),
        "all" if kind.starts_with("bool") => joined("&&"),
        "and" => joined("&"),
        "or" => joined("|"),
        "xor" => joined("^"),
        "max" => chosen("max"),
        "min" => chosen("min"),
        "broadcast_first" => lane(0),
        "broadcast" | "shuffle" => from("other"),
        "shuffle_xor" => from("((gl_SubgroupInvocationID & 3u) ^ other)"),
        "shuffle_up" => from("((gl_SubgroupInvocationID & 3u) - other)"),
        "shuffle_down" => from("((gl_SubgroupInvocationID & 3u) + other)"),
        "shuffle_rotate_down" => from("(((gl_SubgroupInvocationID & 3u) + other) & 3u)"),
        "shuffle_rotate_up" => from("(((gl_SubgroupInvocationID & 3u) + 4u - (other & 3u)) & 3u)"),
        "is_first" => "((gl_SubgroupInvocationID & 3u) == 0u)".to_string(),
        _ => return None,
    };
    Some(("quad", text))
}

/// Emits a subgroup-scoped barrier helper for `simdgroup_barrier`, avoiding whole-workgroup stalls.
///
/// Uses `GL_KHR_shader_subgroup_basic` (`subgroupBarrier` and subgroup memory barriers) when the
/// driver supports subgroups; without it each thread forms its own 1-thread SIMD group, so only
/// non-stalling memory barriers run.
pub(crate) fn subgroup_barrier(helpers: &mut String, device: bool, shared: bool, texture: bool) -> String {
    let mut suffix = String::new();
    let mut real = String::new();
    let mut fallback = String::new();
    if device {
        suffix.push('d');
        real.push_str("subgroupMemoryBarrierBuffer(); ");
        fallback.push_str("memoryBarrierBuffer(); ");
    }
    if shared {
        suffix.push('s');
        real.push_str("subgroupMemoryBarrierShared(); ");
        fallback.push_str("memoryBarrierShared(); ");
    }
    if texture {
        suffix.push('t');
        real.push_str("subgroupMemoryBarrierImage(); ");
        fallback.push_str("memoryBarrierImage(); ");
    }
    if suffix.is_empty() {
        suffix.push('n');
    }
    real.push_str("subgroupBarrier();");
    let name = format!("metal_simd_barrier_{suffix}");
    let heading = format!("void {name}()");
    if !helpers.contains(&heading) {
        let definition = format!(
            "#if defined(GL_KHR_shader_subgroup_basic)\n{heading} {{ {real} }}\n\
             #else\n{heading} {{ {fallback}}}\n#endif\n"
        );
        helpers.push_str(&definition);
    }
    format!("{name}()")
}

/// The lines a shader that asks about its groups opens with, after the version line.
pub(crate) fn opening_lines(source: &str) -> Option<String> {
    if !(source.contains("metal_simd_") || source.contains("metal_quad_")) {
        return None;
    }
    let mut lines = String::new();
    for name in EXTENSIONS {
        lines.push_str(&format!("#extension GL_KHR_shader_subgroup_{name} : enable\n"));
    }
    lines.push_str(
        "#if defined(GL_KHR_shader_subgroup_basic)\n\
         #define metal_simd_lane gl_SubgroupInvocationID\n\
         #define metal_simd_size gl_SubgroupSize\n\
         #define metal_simd_group gl_SubgroupID\n\
         #define metal_simd_groups gl_NumSubgroups\n\
         #else\n\
         #define metal_simd_lane 0u\n\
         #define metal_simd_size 1u\n\
         #define metal_simd_group gl_LocalInvocationIndex\n\
         #define metal_simd_groups (gl_WorkGroupSize.x * gl_WorkGroupSize.y * gl_WorkGroupSize.z)\n\
         #endif\n",
    );
    Some(lines)
}
