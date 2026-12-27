//! `SKLightNode`: how it lights the sprites around it, and the shadows of those that stand in its way.
//!
//! Used by `super::pieces`. Uses `super::{bridge, node, pieces, piece_makers, shading, state, texture}`,
//! `graphics::metal::FlatShader` and `crate::apple::shared`.
//!
//! Measured on Apple's: a light hangs over the scene by a quarter of the view's shorter side. How strong it is depends
//! on how steeply it comes in; with a falloff it is full up to half of that side divided by the falloff, and from there
//! loses with the square of the distance. To that comes a white shine around the light, a quarter as bright as white.
//! Shadows are drawn right under the sprite that casts them, over everything drawn before.
//!
//! Only the graphics chip draws them; the processor shows the sprites without light.
//!
//! Main parts, in order: `SKLightNode`, `Light` and `lights_of`, lit sprites, and shadows.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use super::bridge::{class_is, color_object_or_make, read_color};
use super::node::with_node_mut;
use super::pieces::{upright, Item, Piece, Quad, Source};
use super::shading::Shade;
use super::state::SpriteState;
use super::texture::texture_state;
use super::{BLEND_MODE_ALPHA, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect, Transform};
use crate::apple::graphics::metal::FlatShader;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// As many as Apple's documentation allows.
const MOST_LIGHTS: usize = 8;
/// The numbers of a lit sprite before those of its lights, in fours.
const BEFORE_LIGHTS: usize = 3;
const SHADOW_VALUES: usize = 4;

const WHITE: [f64; 4] = [1.0; 4];
const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const USUAL_SHADOW: [f64; 4] = [0.0, 0.0, 0.0, 0.5];

/// The values: where the unit square lands (two sides, then its corner); the light's height and how many there are; the
/// light from everywhere; for each light its place, its reach and its color.
const LIT: &str = "
void main() {
    vec4 found = texture(u_texture, v_spot);
    if (v_more.y > 0.5) found = vec4(1.0);
    found = vec4(found.rgb * v_tint.rgb, found.a) * v_tint.a;
    vec2 unit = v_face * 0.5 + 0.5;
    vec2 at = sprite_values[0].xy * unit.x + sprite_values[0].zw * unit.y + sprite_values[1].xy;
    vec3 normal = vec3(0.0, 0.0, 1.0);
    BUMPS
    vec3 light = sprite_values[2].rgb;
    float shine = 0.0;
    for (int index = 0; index < int(sprite_values[1].w); index++) {
        vec4 place = sprite_values[3 + index * 2];
        vec3 away = vec3(place.xy - at, sprite_values[1].z);
        float far = max(length(away), 0.001);
        away /= far;
        float near = place.z > 0.0 ? min(1.0, place.z * place.z / (far * far)) : 1.0;
        float facing = max(dot(normal, away), 0.0);
        light += sprite_values[4 + index * 2].rgb * facing * near;
        if (facing > 0.0) {
            float mirrored = max(dot(normal, normalize(away + vec3(0.0, 0.0, 1.0))), 0.0);
            shine += pow(mirrored, 56.0) * near * 0.255;
        }
    }
    sprite_color = vec4(found.rgb * light + (found.a > 0.0 ? shine : 0.0), found.a);
    sprite_color.rgb += (1.0 - sprite_color.a) * v_more.z;
}
";

const BUMPS: &str = "
    vec3 bump = texture(u_bumps, vec2(unit.x, 1.0 - unit.y)).xyz * 2.0 - 1.0;
    vec2 flat_part = normalize(sprite_values[0].xy) * bump.x + normalize(sprite_values[0].zw) * bump.y;
    normal = normalize(vec3(flat_part, bump.z) + vec3(0.0, 0.0, 0.0001));
";

/// The values: the size of what is drawn on and the light's place in the casting sprite's own square; the way from
/// pixels into that square (two sides, then its corner); the color.
const SHADOW: &str = "
void main() {
    vec2 pixel = vec2(v_spot.x, 1.0 - v_spot.y) * sprite_values[0].xy;
    vec2 start = sprite_values[1].xy * pixel.x + sprite_values[1].zw * pixel.y + sprite_values[2].xy;
    vec2 way = sprite_values[0].zw - start;
    way += vec2(equal(way, vec2(0.0))) * 0.000001;
    vec2 one = -start / way, other = (1.0 - start) / way;
    vec2 enters = min(one, other), leaves = max(one, other);
    float first = max(max(enters.x, enters.y), 0.0), last = min(min(leaves.x, leaves.y), 1.0);
    float inside = last - first;
    float change = fwidth(inside);
    // Straight above, below or beside the lamp the numbers jump: no soft edge there.
    float share = change > 0.25 ? step(0.0, inside) : clamp(inside / max(change, 0.000001) + 0.5, 0.0, 1.0);
    if (share <= 0.0) discard;
    vec4 color = sprite_values[3];
    sprite_color = vec4(color.rgb, 1.0) * color.a * share;
}
";

// ----- `SKLightNode` -----

/// Whether there ever was one: a game without them looks no further.
static ANY: AtomicBool = AtomicBool::new(false);

pub(super) fn register() {
    let class = define_class("SKLightNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", init as usize),
            ("encodeWithCoder:", encode_light as usize),
            ("isEnabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("lightColor", color as usize),
            ("setLightColor:", set_color as usize),
            ("ambientColor", ambient_color as usize),
            ("setAmbientColor:", set_ambient_color as usize),
            ("shadowColor", shadow_color as usize),
            ("setShadowColor:", set_shadow_color as usize),
            ("categoryBitMask", category as usize),
            ("setCategoryBitMask:", set_category as usize),
            ("falloff", falloff as usize),
            ("setFalloff:", set_falloff as usize),
        ],
    );
}

define_property!(enabled, set_enabled, "enabled", bool, true);
define_property!(kept_color, set_color, "lightColor", id, 0);
define_property!(kept_ambient_color, set_ambient_color, "ambientColor", id, 0);
define_property!(kept_shadow_color, set_shadow_color, "shadowColor", id, 0);
define_property!(falloff, set_falloff, "falloff", f64, 1.0);

extern "C" fn init(this: Id, _: Sel) -> Id {
    ANY.store(true, Ordering::Relaxed);
    with_node_mut(this, |_| {});
    this
}

/// The colors of a new light, as Apple's answers them.
extern "C" fn color(this: Id, selector: Sel) -> Id {
    color_object_or_make(kept_color(this, selector), WHITE)
}

extern "C" fn ambient_color(this: Id, selector: Sel) -> Id {
    color_object_or_make(kept_ambient_color(this, selector), BLACK)
}

extern "C" fn shadow_color(this: Id, selector: Sel) -> Id {
    color_object_or_make(kept_shadow_color(this, selector), USUAL_SHADOW)
}

extern "C" fn category(this: Id, _: Sel) -> u32 {
    property_get(this, "categoryBitMask").map_or(1, |value| value as u32)
}

extern "C" fn set_category(this: Id, _: Sel, mask: u32) {
    property_set(this, "categoryBitMask", u64::from(mask));
}

/// Encodes `SKLightNode` state with Apple's SpriteKit archive keys.
extern "C" fn encode_light(this: Id, _: Sel, coder: Id) {
    super::saved_nodes::encode_node(this, coder);
    runtime::send(
        coder,
        "encodeBool:forKey:",
        &[usize::from(enabled(this, 0)), string::hand_out("enabled")],
    );
    runtime::send(
        coder,
        "encodeInteger:forKey:",
        &[category(this, 0) as usize, string::hand_out("lightCategoryBitMask")],
    );
    super::saved_nodes::encode_float(coder, "lightDecay", falloff(this, 0) as f32);
    for (key, value) in [
        ("lightColor", color(this, 0)),
        ("ambientColor", ambient_color(this, 0)),
        ("shadowColor", shadow_color(this, 0)),
    ] {
        let [red, green, blue, alpha] = read_color(value, [0.0, 0.0, 0.0, 1.0]);
        for (channel, component) in [
            ("redComponent", red),
            ("greenComponent", green),
            ("blueComponent", blue),
            ("alphaComponent", alpha),
        ] {
            super::saved_nodes::encode_float(coder, &format!("{key}.{channel}"), component as f32);
        }
    }
}

/// Takes over what the scene editor saved.
pub(super) fn read_saved(light: Id, saved: &Saved) {
    ANY.store(true, Ordering::Relaxed);
    property_set(light, "enabled", u64::from(saved.flag("enabled", true)));
    property_set(light, "categoryBitMask", saved.whole("lightCategoryBitMask", 1) as u64);
    property_set(light, "falloff", saved.real("lightDecay", 1.0).to_bits());
    for key in ["lightColor", "ambientColor", "shadowColor"] {
        let part = |name| format!("{key}.{name}Component");
        if saved.has(&part("red")) {
            let rgba = ["red", "green", "blue", "alpha"].map(|name| saved.real(&part(name), 1.0));
            let color = drawing::make_color(rgba);
            property_set_object(light, key, color);
            counted::release(color);
        }
    }
}

// ----- The lights of a scene -----

#[derive(Clone)]
pub(super) struct Light {
    /// In pixels, from the top left.
    at: Point,
    category: u32,
    color: [f64; 4],
    ambient: [f64; 4],
    shadow: [f64; 4],
    falloff: f64,
}

/// The lights of a scene, and the size of the view, in pixels.
#[derive(Default)]
pub(super) struct Lights {
    all: Vec<Light>,
    size: (f64, f64),
}

pub(super) fn lights_of(items: &[Item], size: (f64, f64)) -> Lights {
    if !ANY.load(Ordering::Relaxed) {
        return Lights::default();
    }
    let light = |item: &Item| {
        let node = item.node;
        if !class_is(node, "SKLightNode") || property_get(node, "enabled") == Some(0) {
            return None;
        }
        let rgba = |key, usual| {
            let color = property_get(node, key).unwrap_or(0) as Id;
            drawing::rgba_if_color(color).unwrap_or(usual)
        };
        Some(Light {
            at: Point {
                x: item.to_pixel.tx,
                y: item.to_pixel.ty,
            },
            category: property_get(node, "categoryBitMask").map_or(1, |value| value as u32),
            color: rgba("lightColor", WHITE),
            ambient: rgba("ambientColor", BLACK),
            shadow: rgba("shadowColor", USUAL_SHADOW),
            falloff: property_get(node, "falloff").map_or(1.0, f64::from_bits),
        })
    };
    Lights {
        all: items.iter().filter_map(light).collect(),
        size,
    }
}

// ----- Lit sprites -----

impl Lights {
    /// These lights and those among `items`, what a crop or effect node holds: as measured, a light in there lights
    /// what is in there with it. `None` when there are no more.
    pub(super) fn with_those_in(&self, items: &[Item]) -> Option<Lights> {
        if self.size == (0.0, 0.0) {
            return None;
        }
        let mut lights = lights_of(items, self.size);
        if lights.all.is_empty() {
            return None;
        }
        lights.all.extend(self.all.iter().cloned());
        Some(lights)
    }

    fn among(&self, mask: u32) -> impl Iterator<Item = &Light> {
        self.all.iter().filter(move |light| light.category & mask != 0)
    }

    /// Lights the pieces just added for a sprite. One that no light reaches stays as it is.
    pub(super) fn light_up(&self, pieces: &mut [Piece], sprite: &SpriteState) {
        if sprite.lighting_bit_mask == 0 || self.among(sprite.lighting_bit_mask).next().is_none() {
            return;
        }
        let normals = texture_state(sprite.normal_texture).and_then(|texture| texture.bitmap);
        for piece in pieces {
            let Piece::Quad(quad) = piece else { continue };
            if quad.shade.is_none() {
                quad.shade = Some(Shade {
                    shader: lit_shader(normals.is_some()),
                    values: self.values(&quad.place, sprite.lighting_bit_mask),
                    pictures: normals.iter().cloned().collect(),
                });
            }
        }
    }

    fn values(&self, place: &Transform, mask: u32) -> Vec<[f32; 4]> {
        let side = self.size.0.min(self.size.1);
        let mut values = vec![[0.0; 4]; BEFORE_LIGHTS + 2 * MOST_LIGHTS];
        let mut ambient = [0.0; 3];
        let mut count = 0;
        for light in self.among(mask).take(MOST_LIGHTS) {
            let reach = if light.falloff > 0.0 {
                side / 2.0 / light.falloff
            } else {
                0.0
            };
            let [red, green, blue, strength] = light.color;
            let at = BEFORE_LIGHTS + 2 * count;
            values[at] = [light.at.x, light.at.y, reach, 0.0].map(|value| value as f32);
            values[at + 1] = [red * strength, green * strength, blue * strength, 0.0].map(|value| value as f32);
            for (whole, part) in ambient.iter_mut().zip(light.ambient) {
                *whole += part;
            }
            count += 1;
        }
        values[0] = [place.a, place.b, place.c, place.d].map(|value| value as f32);
        values[1] = [place.tx, place.ty, side / 4.0, count as f64].map(|value| value as f32);
        let [red, green, blue] = ambient.map(|part| part as f32);
        values[2] = [red, green, blue, 0.0];
        values
    }
}

fn lit_shader(has_bumps: bool) -> Arc<FlatShader> {
    static WITH: OnceLock<Arc<FlatShader>> = OnceLock::new();
    static WITHOUT: OnceLock<Arc<FlatShader>> = OnceLock::new();
    let values = BEFORE_LIGHTS + 2 * MOST_LIGHTS;
    let made = |text: String, names: Vec<String>| Arc::new(FlatShader::new(text, values, names));
    if has_bumps {
        return WITH
            .get_or_init(|| made(LIT.replace("BUMPS", BUMPS), vec!["u_bumps".to_string()]))
            .clone();
    }
    WITHOUT
        .get_or_init(|| made(LIT.replace("BUMPS", ""), Vec::new()))
        .clone()
}

// ----- Shadows -----

impl Lights {
    /// Adds the shadows of a sprite that lands at `place`.
    pub(super) fn add_shadows(&self, pieces: &mut Vec<Piece>, sprite: &SpriteState, place: &Transform) {
        if sprite.shadow_cast_bit_mask == 0 {
            return;
        }
        let whole = place.a * place.d - place.b * place.c;
        if whole == 0.0 {
            return;
        }
        // From pixels into the sprite's own square.
        let back = [place.d, -place.b, -place.c, place.a].map(|part| part / whole);
        let corner = (
            -(back[0] * place.tx + back[2] * place.ty),
            -(back[1] * place.tx + back[3] * place.ty),
        );
        for light in self.among(sprite.shadow_cast_bit_mask) {
            let own = (
                back[0] * light.at.x + back[2] * light.at.y + corner.0,
                back[1] * light.at.x + back[3] * light.at.y + corner.1,
            );
            let is_under_it = (0.0..=1.0).contains(&own.0) && (0.0..=1.0).contains(&own.1);
            if is_under_it || light.shadow[3] <= 0.0 {
                continue;
            }
            let values = [
                [self.size.0, self.size.1, own.0, own.1],
                back,
                [corner.0, corner.1, 0.0, 0.0],
                light.shadow,
            ];
            pieces.push(Piece::Quad(Quad {
                place: upright(Rect::new(0.0, 0.0, self.size.0, self.size.1)),
                source: Source::Plain,
                part: [0.0, 0.0, 1.0, 1.0],
                // Nothing at all where no shader draws it.
                tint: [0.0; 4],
                nearest: false,
                blend_mode: BLEND_MODE_ALPHA,
                shade: Some(Shade {
                    shader: shadow_shader(),
                    values: values.map(|four| four.map(|value| value as f32)).to_vec(),
                    pictures: Vec::new(),
                }),
            }));
        }
    }
}

fn shadow_shader() -> Arc<FlatShader> {
    static SHADER: OnceLock<Arc<FlatShader>> = OnceLock::new();
    SHADER
        .get_or_init(|| Arc::new(FlatShader::new(SHADOW.to_string(), SHADOW_VALUES, Vec::new())))
        .clone()
}
