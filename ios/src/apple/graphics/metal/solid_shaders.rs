//! The shaders of lit meshes: the same light as `scene_kit::shading` computes on the processor.
//!
//! Used by `super::{lamp_pictures, solid_meshes}`. Uses nothing.
//!
//! Main parts, in order: `MOST_LIGHTS`, `SHADERS` with what all share, `Looks` and `shaders_for` with the texts it
//! puts together, and `LAMP_SHADERS`.
//!
//! `scene_kit::chip` writes the numbers of `Frame` and `Look` in the order given here.

/// How many lights `Frame` has room for.
pub(crate) const MOST_LIGHTS: usize = 16;

pub(super) const SHADERS: &str = "
#include <metal_stdlib>
using namespace metal;
struct Light {
    float4 color;     // times its strength; then its kind: 0 around, 1 far, 2 lamp, 3 spot, 4 other,
                      // 5 surroundings, 6 the lamp at the camera
    float4 place;     // then how fast it fades
    float4 direction; // then the cosine of the cone's inner edge
    float4 reach;     // where it starts and ends to fade, the cosine of the outer edge, which lamp with shadows
    // For surroundings, how red, green and blue grow towards where a surface faces: place, direction and reach.
};
struct Frame {
    float4 eye;       // then the number of lights
    float4 fog;       // start, end, exponent; then whether there is no lamp at all
    float4 fog_color;
    Light lights[16];
};
struct Look {
    float4x4 to_target;
    float4x4 to_world;
    float4x4 turn;
    float4x4 spots;
    float4 diffuse;
    float4 ambient;   // then how much light from all around gets there
    float4 specular;  // then how rough it is
    float4 emission;  // then whether the picture lies by the second set of spots
    float4 multiply;  // then whether light from everywhere finds the color `ambient`
    float4 shine;     // exponent, how it shines (0 not, 1 Blinn, 2 Phong), whether it is lit by its
                      // surroundings, how metallic
    float4 way;       // 0 lit, 1 its own color, 2 plain; strength; then whether the picture of the glow belongs
                      // to `own_light`, and a bit for each light that leaves it out
    float4 own_light; // falls on it by itself; then whether its back faces the other way
    float4 channel_solidity; // per-channel RGBZero solidity; w > 0.5 enables per-channel scaling
};
// Eight pictures in the order of `scene_kit::surface_pictures::Part`, with three lines each: how its spots
// lie across and whether it is there (2 for the second set of spots), how they lie down and whether its number is reversed, and its shares.
// Then the picture of what is around: whether it is there (2 when it turns with the camera), how strong, its rim,
// and how often it is halved. Last, the camera's directions to its right and up.
struct Layers {
    float4 lines[27];
};
// What a surface is like at one spot.
struct Surface {
    float3 specular;
    float3 emission;
    float3 own_light;
    float3 multiply;
    float3 normal;
    float metal;
    float around;
    float solid;
    float rough;
    float3 mirrored;
    float mirror;     // 0 for none, otherwise 1
    float rim;
    float3 shade0;    // how much light of each lamp with shadows gets here
    float3 shade1;
    float3 shade2;
};
struct Corner {
    float3 place [[attribute(0)]];
    float3 normal [[attribute(1)]];
    float4 spots [[attribute(2)]]; // of the first and of the second set
    float4 color [[attribute(3)]];
};
struct Point {
    float4 position [[position]];
    float dot_size [[point_size]];
    float3 world;
    float3 normal;
    float2 spot;
    float4 raw_spots;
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
    made.spot = (look.spots * float4(look.emission.w > 0.5 ? corner.spots.zw : corner.spots.xy, 0.0, 1.0)).xy;
    made.raw_spots = corner.spots;
    made.color = corner.color;
    return made;
}
static Surface surface_of(Point point, bool from_front, constant Look& look) {
    Surface surface;
    surface.specular = look.specular.rgb;
    surface.emission = look.emission.rgb;
    surface.own_light = look.own_light.rgb;
    surface.multiply = look.multiply.rgb;
    float3 normal = point.normal / max(length(point.normal), 0.000001);
    surface.normal = from_front || look.own_light.w < 0.5 ? normal : -normal;
    surface.metal = look.shine.w;
    surface.around = look.ambient.w;
    surface.solid = 1.0;
    surface.rough = look.specular.w;
    surface.mirrored = float3(0.0);
    surface.mirror = 0.0;
    surface.rim = 0.0;
    surface.shade0 = float3(1.0);
    surface.shade1 = float3(1.0);
    surface.shade2 = float3(1.0);
    return surface;
}
// How much a rough surface mirrors of its surroundings.
static float mirrored_share(float rough) {
    return 1.0 / (1.0 + 5.3 * rough * rough * rough * rough);
}
// How the light of a lamp glints; both ways are one long.
static float3 glint_of(float3 normal, float3 towards, float3 to_eye, float3 tint, constant Look& look, float rough) {
    if (look.shine.y < 0.5) {
        return float3(0.0);
    }
    if (look.shine.y > 1.5) {
        float3 off = reflect(-towards, normal);
        return tint * pow(max(dot(off, to_eye), 0.000001), look.shine.x);
    }
    float3 middle = towards + to_eye;
    middle = middle / max(length(middle), 0.000001);
    float near = max(dot(normal, middle), 0.0);
    if (look.shine.z < 0.5) {
        return tint * pow(max(near, 0.000001), look.shine.x);
    }
    if (rough <= 0.0) {
        return float3(0.0);
    }
    float spread = rough * rough * rough * rough;
    float light = max(dot(normal, towards), 0.0);
    float eye = max(abs(dot(normal, to_eye)), 0.0001);
    float peak = near * near * (spread - 1.0) + 1.0;
    float hidden = light * sqrt(eye * eye * (1.0 - spread) + spread) + eye * sqrt(light * light * (1.0 - spread) + spread);
    float glint = spread / max(peak * peak, 0.000000001) * 0.5 / max(hidden, 0.000001);
    // A face seen from behind doesn't shine more at its rim.
    float rim = dot(normal, to_eye) > 0.0 ? 1.0 - max(dot(to_eye, middle), 0.0) : 0.0;
    float rise = pow(max(rim, 0.000001), 5.0);
    return (tint + (1.0 - tint) * rise) * glint;
}
static float3 lit(float3 world, float3 color, constant Frame& frame, constant Look& look, Surface surface) {
    float3 normal = surface.normal;
    bool is_metallic = look.shine.z > 0.5;
    float3 total = surface.emission;
    float3 to_eye = frame.eye.xyz - world;
    to_eye = to_eye / max(length(to_eye), 0.000001);
    float3 tint = is_metallic ? mix(float3(0.04), color, surface.metal) : surface.specular;
    if (surface.mirror > 0.5) {
        float rim = clamp(1.0 - dot(normal, to_eye), 0.0, 1.0);
        if (is_metallic) {
            float3 most = max(float3(1.0 - surface.rough), tint);
            float3 share = tint + (most - tint) * pow(max(rim, 0.000001), 5.0);
            total += surface.mirrored * share * mirrored_share(surface.rough) * surface.around;
        } else {
            total += surface.mirrored * (surface.rim > 0.0 ? pow(max(rim, 0.000001), surface.rim) : 1.0);
        }
    }
    total += color * (!is_metallic && frame.fog.w > 0.5 ? float3(1.0) : surface.own_light);
    float scattered = is_metallic ? 1.0 - surface.metal : 1.0;
    int count = int(frame.eye.w);
    for (int index = 0; index < count; index++) {
        Light light = frame.lights[index];
        float kind = light.color.w;
        if ((int(look.way.w) >> index & 1) == 1) {
            continue;
        }
        if (kind < 0.5) {
            total += (look.multiply.w > 0.5 ? look.ambient.rgb : color) * light.color.rgb * surface.around;
            continue;
        }
        if (kind > 4.5 && kind < 5.5) {
            float3 more = float3(dot(light.place.xyz, normal), dot(light.direction.xyz, normal), dot(light.reach.xyz, normal));
            float3 found = max(light.color.rgb + more, float3(0.0));
            total += is_metallic ? color * found * surface.around * scattered : float3(0.0);
            continue;
        }
        if (kind > 5.5 && is_metallic) {
            continue;
        }
        float3 towards = -light.direction.xyz;
        float strength = 1.0;
        if (kind > 1.5) {
            float3 way = light.place.xyz - world;
            float distance = length(way);
            towards = distance > 0.00001 ? way / distance : float3(0.0, 1.0, 0.0);
            if (kind < 5.5 && is_metallic) {
                float far = light.reach.y > 0.0 ? distance / light.reach.y : 0.0;
                float near_end = max(1.0 - far * far * far * far, 0.0);
                strength = 318.31 / max(distance * distance, 0.00001) * near_end * near_end;
            } else if (kind < 5.5 && light.reach.y > light.reach.x && light.reach.y > 0.0) {
                float gone = clamp((distance - light.reach.x) / (light.reach.y - light.reach.x), 0.0, 1.0);
                strength = light.place.w > 0.0 ? pow(max(1.0 - gone, 0.0), light.place.w) : 1.0;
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
        float3 glint = glint_of(normal, towards, to_eye, tint, look, surface.rough);
        float lamp = light.reach.w;
        float3 shade = lamp < 0.5 ? float3(1.0) : lamp < 1.5 ? surface.shade0 : lamp < 2.5 ? surface.shade1 : surface.shade2;
        total += (color * scattered * surface.around + glint) * light.color.rgb * facing * strength * shade;
    }
    return total;
}
static float4 color_of(Point point, float4 found, constant Frame& frame, constant Look& look, Surface surface) {
    if (found.a > 0.0) {
        found.rgb /= found.a;
    }
    float3 color = look.diffuse.rgb * found.rgb * point.color.rgb;
    float alpha = clamp(look.diffuse.a * found.a * point.color.a * look.way.y * surface.solid, 0.0, 1.0);
    if (look.way.x < 0.5) {
        color = lit(point.world, color, frame, look, surface);
    } else if (look.way.x < 1.5) {
        color += surface.emission;
    }
    color *= surface.multiply;
    if (look.way.x < 1.5 && frame.fog.y > frame.fog.x) {
        float share = clamp((length(frame.eye.xyz - point.world) - frame.fog.x) / (frame.fog.y - frame.fog.x), 0.0, 1.0);
        color = mix(color, frame.fog_color.rgb, frame.fog.z > 0.0 ? pow(share, frame.fog.z) : 1.0);
    }
    color = clamp(color, 0.0, 1.0);
    if (look.channel_solidity.w > 0.5) {
        color *= look.channel_solidity.rgb;
    }
    return float4(color * alpha, alpha);
}
";

/// What the shader of a surface has to do.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Looks {
    /// Whether to leave out what can't be seen, so that it leaves no depth.
    pub(super) has_holes: bool,
    /// Whether parts of the surface are pictures.
    pub(super) has_layers: bool,
    /// How many lamps cast shadows on it.
    pub(super) lamps: usize,
    /// Pass 1 of per-channel RGBZero blending: outputs `channel_solidity * alpha` to attenuate destination.
    pub(super) channel_mask: bool,
}

/// The shaders `solid_corner` and `solid_color` for surfaces with these looks.
pub(super) fn shaders_for(looks: Looks) -> String {
    let mut whole = String::from(SHADERS);
    let (mut inputs, mut steps) = (String::new(), String::new());
    if looks.has_layers {
        whole += LAYER_HELPERS;
        inputs += LAYER_INPUTS;
        steps += LAYER_STEPS;
    }
    if looks.lamps > 0 {
        whole += LAMP_NUMBERS;
        inputs += ", constant Lamps& lamps [[buffer(4)]]";
        steps += LAMP_START;
    }
    for lamp in 0..looks.lamps {
        let place = FIRST_LAMP + lamp;
        inputs += &format!(
            ", depth2d<float> lamp{lamp} [[texture({place})]], sampler lamp{lamp}_reading [[sampler({place})]]"
        );
        steps += &LAMP_STEPS.replace("LAMP", &lamp.to_string());
    }
    let holes = if looks.has_holes {
        "if (color.a <= 0.001) { discard_fragment(); }"
    } else {
        ""
    };
    let output = if looks.channel_mask {
        "return float4(look.channel_solidity.rgb * color.a, color.a);"
    } else {
        "return color;"
    };
    whole
        + &COLOR
            .replace("INPUTS", &inputs)
            .replace("STEPS", &steps)
            .replace("HOLES", holes)
            .replace("OUTPUT", output)
}

const COLOR: &str = "
fragment float4 solid_color(Point point [[stage_in]], bool from_front [[front_facing]],
                            constant Frame& frame [[buffer(1)]], constant Look& look [[buffer(2)]],
                            texture2d<float> picture [[texture(0)]], sampler reading [[sampler(0)]] INPUTS) {
    Surface surface = surface_of(point, from_front, look);
    STEPS
    float4 color = color_of(point, picture.sample(reading, point.spot), frame, look, surface);
    HOLES
    OUTPUT
}
";

/// The place of the first lamp's picture among the pictures of `solid_color`.
pub(super) const FIRST_LAMP: usize = 10;

pub(super) const LAMP_NUMBERS: &str = "
struct Lamps {
    float4x4 from_world[3];
    float4 look[3];   // how far out of the surface and how much nearer to look, and how far apart
    float4 color[3];
};
";

pub(super) const LAMP_START: &str = "
    float3 outward = point.normal / max(length(point.normal), 0.000001);
    outward = from_front || look.own_light.w < 0.5 ? outward : -outward;
";

/// Finds how much of one lamp's light gets to a spot, from nine places around it.
pub(super) const LAMP_STEPS: &str = "
    if (look.way.x < 0.5) {
        float distance = (lamps.from_world[LAMP] * float4(point.world, 1.0)).w;
        float3 near_spot = point.world + outward * (lamps.look[LAMP].x * distance);
        float4 place = lamps.from_world[LAMP] * float4(near_spot, 1.0);
        float3 seen = place.xyz / max(place.w, 0.000001);
        float2 middle = float2(seen.x * 0.5 + 0.5, 0.5 - seen.y * 0.5);
        float depth = seen.z * 0.5 + 0.5;
        bool is_known = place.w > 0.0 && depth < 1.0 && middle.x > 0.0 && middle.x < 1.0 && middle.y > 0.0 && middle.y < 1.0;
        if (is_known) {
            float open = 0.0;
            for (int index = 0; index < 9; index++) {
                float2 step_by = float2(float(index % 3) - 1.0, float(index / 3) - 1.0) * lamps.look[LAMP].z;
                open += lampLAMP.sample_compare(lampLAMP_reading, middle + step_by, depth - lamps.look[LAMP].y);
            }
            float3 dark = mix(float3(1.0), lamps.color[LAMP].rgb, lamps.color[LAMP].a);
            surface.shadeLAMP = mix(dark, float3(1.0), open / 9.0);
        }
    }
";

/// Draws only how far away things are from a lamp.
pub(super) const LAMP_SHADERS: &str = "
#include <metal_stdlib>
using namespace metal;
struct Corner {
    float3 place [[attribute(0)]];
};
struct Point {
    float4 position [[position]];
};
vertex Point lamp_corner(Corner corner [[stage_in]], constant float4x4& to_lamp [[buffer(1)]]) {
    Point made;
    made.position = to_lamp * float4(corner.place, 1.0);
    made.position.z = (made.position.z + made.position.w) * 0.5;
    return made;
}
";

pub(super) const LAYER_HELPERS: &str = "
static float2 spot_on(constant Layers& layers, int part, float4 raw_spots) {
    float3 from = float3(layers.lines[part * 3].w > 1.5 ? raw_spots.zw : raw_spots.xy, 1.0);
    return float2(dot(layers.lines[part * 3].xyz, from), dot(layers.lines[part * 3 + 1].xyz, from));
}
static bool is_there(constant Layers& layers, int part) {
    return layers.lines[part * 3].w > 0.5;
}
static float4 straight(float4 found) {
    return found.a > 0.0 ? float4(found.rgb / found.a, found.a) : found;
}
static float number_of(constant Layers& layers, int part, float4 found) {
    float sum = dot(found, layers.lines[part * 3 + 2]);
    return layers.lines[part * 3 + 1].w > 0.5 ? 1.0 - sum : sum;
}
static float3 flat_side(float3 side, float3 normal) {
    float3 flat_part = side - normal * dot(side, normal);
    return flat_part / max(length(flat_part), 0.000001);
}
";

pub(super) const LAYER_INPUTS: &str = ", constant Layers& layers [[buffer(3)]],
                     texture2d<float> multiplied [[texture(1)]], sampler multiplied_reading [[sampler(1)]],
                     texture2d<float> clear [[texture(2)]], sampler clear_reading [[sampler(2)]],
                     texture2d<float> shiny [[texture(3)]], sampler shiny_reading [[sampler(3)]],
                     texture2d<float> glowing [[texture(4)]], sampler glowing_reading [[sampler(4)]],
                     texture2d<float> metal [[texture(5)]], sampler metal_reading [[sampler(5)]],
                     texture2d<float> rough [[texture(6)]], sampler rough_reading [[sampler(6)]],
                     texture2d<float> corners [[texture(7)]], sampler corners_reading [[sampler(7)]],
                     texture2d<float> bumps [[texture(8)]], sampler bumps_reading [[sampler(8)]],
                     texture2d<float> around [[texture(9)]], sampler around_reading [[sampler(9)]]";

pub(super) const LAYER_STEPS: &str = "
    float4 raw_spots = point.raw_spots;
    // Whether a part has a picture is the same for all spots, so that it can be read inside the condition.
    if (is_there(layers, 0)) {
        surface.multiply *= multiplied.sample(multiplied_reading, spot_on(layers, 0, raw_spots)).rgb;
    }
    if (is_there(layers, 1)) {
        surface.solid = number_of(layers, 1, clear.sample(clear_reading, spot_on(layers, 1, raw_spots)));
    }
    if (is_there(layers, 2)) {
        surface.specular *= shiny.sample(shiny_reading, spot_on(layers, 2, raw_spots)).rgb;
    }
    if (is_there(layers, 3)) {
        float3 glow = glowing.sample(glowing_reading, spot_on(layers, 3, raw_spots)).rgb;
        if (look.way.z > 0.5) {
            surface.own_light *= glow;
        } else {
            surface.emission *= glow;
        }
    }
    if (is_there(layers, 4)) {
        surface.metal *= number_of(layers, 4, metal.sample(metal_reading, spot_on(layers, 4, raw_spots)));
    }
    if (is_there(layers, 5)) {
        float rough_here = number_of(layers, 5, rough.sample(rough_reading, spot_on(layers, 5, raw_spots)));
        if (look.shine.z > 0.5) {
            surface.rough = look.specular.w <= 0.0 ? 0.0 : clamp(look.specular.w * rough_here, 0.05, 1.0);
        }
    }
    if (is_there(layers, 6)) {
        surface.around *= number_of(layers, 6, corners.sample(corners_reading, spot_on(layers, 6, raw_spots)));
    }
    if (is_there(layers, 7)) {
        float2 bumps_spot = spot_on(layers, 7, raw_spots);
        float3 lean = bumps.sample(bumps_reading, bumps_spot).rgb * 2.0 - 1.0;
        float3 world_right = dfdx(point.world);
        float3 world_down = dfdy(point.world);
        float2 spot_right = dfdx(bumps_spot);
        float2 spot_down = dfdy(bumps_spot);
        float3 normal = surface.normal;
        float3 across_down = cross(world_down, normal);
        float3 across_right = cross(normal, world_right);
        float turned = dot(world_right, across_down) < 0.0 ? -1.0 : 1.0;
        float3 side = (across_down * spot_right.x + across_right * spot_down.x) * turned;
        float3 below = (across_down * spot_right.y + across_right * spot_down.y) * turned;
        float height = layers.lines[23].x;
        float3 leaned = flat_side(side, normal) * (lean.x * height) - flat_side(below, normal) * (lean.y * height) + normal * lean.z;
        float spread = abs(spot_right.x * spot_down.y - spot_down.x * spot_right.y);
        // A mesh without spots on the picture stays as it is.
        if (spread > 0.0 && length(leaned) > 0.000001) {
            surface.normal = leaned / length(leaned);
        }
    }
    if (layers.lines[24].x > 0.5) {
        float3 from_eye = point.world - frame.eye.xyz;
        float3 away = reflect(from_eye / max(length(from_eye), 0.000001), surface.normal);
        float2 seen;
        if (layers.lines[24].x > 1.5) {
            float3 right = layers.lines[25].xyz;
            float3 up = layers.lines[26].xyz;
            float3 by_eye = float3(dot(away, right), dot(away, up), dot(away, cross(right, up)) + 1.0);
            seen = float2(0.5, 0.5) + float2(by_eye.x, -by_eye.y) / (2.0 * max(length(by_eye), 0.000001));
        } else {
            float turned_to = abs(away.x) + abs(away.z) > 0.0 ? atan2(away.z, away.x) : 0.0;
            seen = float2(turned_to / 6.2831853, 0.5 - asin(clamp(away.y, -1.0, 1.0)) / 3.14159265);
        }
        float halvings = look.shine.z > 0.5 ? surface.rough * layers.lines[24].w : 0.0;
        surface.mirrored = straight(around.sample(around_reading, seen, level(halvings))).rgb * layers.lines[24].y;
        surface.mirror = 1.0;
        surface.rim = layers.lines[24].z;
    }
";
