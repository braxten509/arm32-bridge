//! Checks that Metal shader text in the style of common shader tools can be read.
//!
//! Tests `compile_msl` in the parent module, on text written for this file.
//!
//! Main parts, in order: the shader text, the check that it is read, and the check of parts picked twice.

use super::{compile_msl, ResourceKind, ShaderStage};

/// The things such tools write that a simple reader stumbles over, one kernel and one pair of stages.
const TOOL_WRITTEN: &str = r#"
using namespace metal;
typedef packed_float4 four_rows[4];
template<typename Kind, size_t Count>
struct Fixed {
    Kind elements[Count ? Count : 1];
    thread Kind& operator [] (size_t place) thread { return elements[place]; }
};
template<typename Kind>
[[clang::optnone]] Kind doubled(Kind value) { return value + value; }
struct Counter { uint total; uint seen[4]; };
constant spvUnsafeArray<float, 3> weights = spvUnsafeArray<float, 3>({ 1.0, 2.0, 3.0 });
kernel void count(device Counter& counter [[buffer(0)]], const device void* raw [[buffer(1)]],
                  uint3 place [[thread_position_in_grid]])
{
    uint known = 8u, more = popcount(place.x) + as_type<uint>(weights[1]);
    do {
    } while (!atomic_compare_exchange_weak_explicit((volatile device atomic_uint*)&counter.total, &known, more,
                                                    memory_order_relaxed, memory_order_relaxed) && known == 8u);
    counter.seen[place.x & 3u]++;
    counter.seen[0] = doubled(((const device uint*)raw)[place.y]);
}
struct Corner { float4 position [[position]]; float cut [[clip_distance]] [2]; float2 at [[user(locn0)]]; };
vertex Corner corner(uint id [[vertex_id]], constant four_rows& rows [[buffer(0)]])
{
    Corner made = {};
    made.position = float4(rows[id & 3u]);
    made.cut[0] = made.position.x, made.cut[1] = made.position.y;
    return made;
}
struct Spot { float2 at [[user(locn0)]]; };
static inline __attribute__((always_inline))
float shade(depth2d_array<float> map, sampler look, float2 at) {
    return map.sample_compare(look, at, 1u, 0.5, level(0.0));
}
fragment float4 paint(Spot spot [[stage_in]], uint sample_number [[sample_id]],
                      depth2d_array<float> map [[texture(0)]], sampler look [[sampler(0)]])
{
    float lit = shade(map, look, spot.at);
    return float4(lit, fast::clamp(float(sample_number), 0.0, 1.0), select(0.0, 1.0, lit > 0.5), 1.0);
}
"#;

#[own_test]
fn tool_written_shaders_are_read() {
    let library = compile_msl(TOOL_WRITTEN, &[]).expect("the text can be read");
    let stages: Vec<_> = library
        .functions
        .iter()
        .map(|function| (function.name.as_str(), function.stage))
        .collect();
    let wanted = [
        ("count", ShaderStage::Compute),
        ("corner", ShaderStage::Vertex),
        ("paint", ShaderStage::Fragment),
    ];
    assert_eq!(stages, wanted);
}

/// Parts picked from picked parts count within the first choice, not within the whole value.
#[own_test]
fn parts_picked_twice_are_the_right_ones() {
    let translated = |parts: &str| {
        let text = format!(
            "using namespace metal;
            struct Look {{ float4 tint; }};
            fragment float4 paint(constant Look& look [[buffer(0)]]) {{ return float4(look.tint.{parts}, 0.0, 1.0); }}"
        );
        let library = compile_msl(&text, &[]).expect("the text can be read");
        library.functions[0].glsl_source.clone()
    };
    let picked_once = translated("wz");
    assert_ne!(picked_once, translated("xy"), "the choice shows in the program");
    assert_eq!(translated("wzyx.xy"), picked_once);
}

/// Naga-style MSL: `using metal::uint;`, partial/nested aggregate initializers, `DefaultConstructible()`,
/// `metal::numeric_limits`, and `metal::discard_fragment()`.
#[own_test]
fn naga_msl_features_translate() {
    const NAGA_SOURCE: &str = r#"
#include <metal_stdlib>
#include <simd/simd.h>
using metal::uint;
struct DefaultConstructible {
    template<typename T>
    operator T() && noexcept {
        return T {};
    }
};
struct type_1 {
    metal::float4 inner[2];
};
struct Packed {
    metal::float3 position;
    char _pad0[4];
    type_1 rows;
};
struct VertexOut {
    metal::float4 position [[position]];
};
vertex VertexOut main_vertex(uint index [[vertex_id]]) {
    type_1 partial = type_1 { metal::float4(1.0, 2.0, 3.0, 4.0) };
    Packed record = Packed { metal::float3(1.0, 0.0, 0.0) };
    metal::float4 fallback = index == 0u ? partial.inner[0] : DefaultConstructible();
    return VertexOut { fallback + metal::float4(record.position, 1.0) };
}
fragment metal::float4 main_fragment(VertexOut input [[stage_in]]) {
    float limit = metal::numeric_limits<float>::infinity();
    if (input.position.x > limit) {
        metal::discard_fragment();
    }
    return input.position;
}
"#;
    let library = compile_msl(NAGA_SOURCE, &[]).expect("naga MSL translates");
    let names: Vec<&str> = library.functions.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["main_vertex", "main_fragment"]);
    assert!(library.functions[1].glsl_source.contains("discard;"));
}

/// ANGLE's way with textures: pointers to a texture and its sampler, held in a template struct.
///
/// GLSL has no such pointers, so each must be followed to the argument it was filled with.
#[own_test]
fn textures_held_in_structs_are_followed() {
    const SOURCE: &str = r#"
#include <metal_stdlib>
#define SWAPPED_INDEX 3
constant bool swapped [[function_constant(SWAPPED_INDEX)]];
template <typename T>
struct Env {
    thread T *texture;
    thread metal::sampler *sampler;
};
struct Globals {
    Env<metal::texture2d<float>> first;
    Env<metal::texture2d<float>> second;
};
template <typename T>
thread T *address_of_it(thread T &value) {
    return &value;
}
static metal::float4 read(thread Env<metal::texture2d<float>> &env) {
    return (*env.texture).sample(*env.sampler, metal::float2(0.5));
}
static metal::float4 both(thread Globals &globals) {
    return swapped ? read(globals.second) : read(globals.first) + read(globals.second);
}
fragment metal::float4 main0(metal::texture2d<float> one [[texture(0)]], metal::sampler first [[sampler(0)]],
                             metal::texture2d<float> other [[texture(1)]], metal::sampler second [[sampler(1)]]) {
    Globals globals;
    globals.first.texture = address_of_it(one);
    globals.first.sampler = address_of_it(first);
    globals.second.texture = address_of_it(other);
    globals.second.sampler = address_of_it(second);
    return both(globals);
}
"#;
    let library = compile_msl(SOURCE, &[]).expect("textures held in a struct translate");
    let mut read: Vec<u32> = library.functions[0]
        .bindings
        .iter()
        .filter(|binding| binding.kind == ResourceKind::Texture2D)
        .map(|binding| binding.metal_index)
        .collect();
    read.sort_unstable();
    assert_eq!(read, [0, 1], "each struct leads to its own texture");
}
