//! The shaders of lit meshes: the same light as `scene_kit::shading` computes on the processor.
//!
//! Used by `super::solid_meshes`. Uses nothing.
//!
//! Main parts, in order: `MOST_LIGHTS` and `SHADERS`.
//!
//! `scene_kit::chip` writes the numbers of `Frame` and `Look` in the order given here.

/// How many lights `Frame` has room for.
pub(crate) const MOST_LIGHTS: usize = 16;

pub(super) const SHADERS: &str = "
#include <metal_stdlib>
using namespace metal;
struct Light {
    float4 color;     // times its strength; then its kind: 0 around, 1 far, 2 lamp, 3 spot, 4 other
    float4 place;     // then how fast it fades
    float4 direction; // then the cosine of the cone's inner edge
    float4 reach;     // where it starts and ends to fade, the cosine of the outer edge
};
struct Frame {
    float4 eye;       // then the number of lights
    float4 fog;       // start, end, exponent
    float4 fog_color;
    Light lights[16];
};
struct Look {
    float4x4 to_target;
    float4x4 to_world;
    float4x4 turn;
    float4x4 spots;
    float4 diffuse;
    float4 ambient;
    float4 specular;
    float4 emission;
    float4 shine;     // exponent, whether it shines, whether metal tints it, how metallic
    float4 way;       // 0 lit, 1 its own color, 2 plain; strength; whether colors stay unmultiplied
};
struct Corner {
    float3 place [[attribute(0)]];
    float3 normal [[attribute(1)]];
    float2 spot [[attribute(2)]];
    float4 color [[attribute(3)]];
};
struct Point {
    float4 position [[position]];
    float dot_size [[point_size]];
    float3 world;
    float3 normal;
    float2 spot;
    float4 color;
};
vertex Point solid_corner(Corner corner [[stage_in]], constant Look& look [[buffer(2)]]) {
    Point made;
    float4 place = float4(corner.place, 1.0);
    made.position = look.to_target * place;
    made.position.z = (made.position.z + made.position.w) * 0.5;
    made.dot_size = 1.0;
    made.world = (look.to_world * place).xyz;
    float3 turned = (look.turn * float4(corner.normal, 0.0)).xyz;
    made.normal = turned / max(length(turned), 0.000001);
    made.spot = (look.spots * float4(corner.spot, 0.0, 1.0)).xy;
    made.color = corner.color;
    return made;
}
static float3 lit(float3 world, float3 normal, float3 color, float3 found, constant Frame& frame, constant Look& look) {
    float3 total = look.emission.rgb;
    float3 to_eye = frame.eye.xyz - world;
    to_eye = to_eye / max(length(to_eye), 0.000001);
    float3 tint = look.specular.rgb;
    if (look.shine.z > 0.5) {
        tint = mix(float3(0.04), color, look.shine.w);
    }
    int count = int(frame.eye.w);
    for (int index = 0; index < count; index++) {
        Light light = frame.lights[index];
        float kind = light.color.w;
        if (kind < 0.5) {
            total += look.ambient.rgb * found * light.color.rgb;
            continue;
        }
        if (kind > 4.5) {
            total += look.shine.z > 0.5 ? color * light.color.rgb : float3(0.0);
            continue;
        }
        float3 towards = -light.direction.xyz;
        float strength = 1.0;
        if (kind > 1.5) {
            float3 way = light.place.xyz - world;
            float distance = length(way);
            towards = distance > 0.00001 ? way / distance : float3(0.0, 1.0, 0.0);
            if (light.reach.y > light.reach.x && light.reach.y > 0.0) {
                float gone = clamp((distance - light.reach.x) / (light.reach.y - light.reach.x), 0.0, 1.0);
                strength = pow(max(1.0 - gone, 0.0), max(light.place.w, 0.01));
            } else if (kind < 3.5) {
                strength = 1.0 / (1.0 + 0.02 * distance * distance);
            }
            if (kind > 2.5 && kind < 3.5) {
                float cosine = dot(-towards, light.direction.xyz);
                float outer = light.reach.z;
                float inner = light.direction.w;
                if (cosine <= outer) {
                    strength = 0.0;
                } else if (cosine < inner) {
                    strength *= clamp((cosine - outer) / max(inner - outer, 0.0001), 0.0, 1.0);
                }
            }
        }
        float facing = dot(normal, towards);
        if (strength <= 0.0001 || facing <= 0.0) {
            continue;
        }
        float glint = 0.0;
        if (look.shine.y > 0.5) {
            float3 middle = towards + to_eye;
            middle = middle / max(length(middle), 0.000001);
            glint = pow(max(dot(normal, middle), 0.000001), look.shine.x);
        }
        total += (color * facing + tint * glint) * light.color.rgb * strength;
    }
    return total;
}
static float4 color_of(Point point, bool from_front, float4 found, constant Frame& frame, constant Look& look) {
    if (found.a > 0.0) {
        found.rgb /= found.a;
    }
    float3 color = look.diffuse.rgb * found.rgb * point.color.rgb;
    float alpha = clamp(look.diffuse.a * found.a * point.color.a * look.way.y, 0.0, 1.0);
    if (look.way.x < 0.5) {
        float3 normal = point.normal / max(length(point.normal), 0.000001);
        color = lit(point.world, from_front ? normal : -normal, color, found.rgb, frame, look);
    } else if (look.way.x < 1.5) {
        color += look.emission.rgb;
    }
    if (look.way.x < 1.5 && frame.fog.y > frame.fog.x) {
        float share = clamp((length(frame.eye.xyz - point.world) - frame.fog.x) / (frame.fog.y - frame.fog.x), 0.0, 1.0);
        color = mix(color, frame.fog_color.rgb, pow(share, max(frame.fog.z, 0.01)));
    }
    color = clamp(color, 0.0, 1.0);
    return float4(look.way.z > 0.5 ? color : color * alpha, alpha);
}
fragment float4 solid_color(Point point [[stage_in]], bool from_front [[front_facing]],
                            constant Frame& frame [[buffer(1)]], constant Look& look [[buffer(2)]],
                            texture2d<float> picture [[texture(0)]], sampler reading [[sampler(0)]]) {
    return color_of(point, from_front, picture.sample(reading, point.spot), frame, look);
}
fragment float4 holed_color(Point point [[stage_in]], bool from_front [[front_facing]],
                            constant Frame& frame [[buffer(1)]], constant Look& look [[buffer(2)]],
                            texture2d<float> picture [[texture(0)]], sampler reading [[sampler(0)]]) {
    float4 color = color_of(point, from_front, picture.sample(reading, point.spot), frame, look);
    if (color.a <= 0.001) {
        discard_fragment();
    }
    return color;
}
";
