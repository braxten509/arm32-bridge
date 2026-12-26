//! A game's own shader on a node: its text made ready for the graphics chip, and the values it gets.
//!
//! Used by `super::{pieces, piece_makers, shape_pieces, chip}`. Uses `super::{shader_values, texture}`, `graphics::metal::FlatShader`,
//! `core_data::{collections, string}` and `apple_objects::runtime`.
//!
//! Such a shader is OpenGL ES 2 text that sets `gl_FragColor`. What SpriteKit gives it (`u_texture`, `v_tex_coord`,
//! `u_time`, `SKDefaultShading()` …) is written before it, and its own `main` runs from ours.
//!
//! Main parts, in order: `Shade`, `shade_for`, the values of a node, and the text.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use super::shader_values::{
    held, kind_of, numbers_of, uniforms_of, FLOAT, MATRIX_2, MATRIX_3, MATRIX_4, TEXTURE, VECTOR_2, VECTOR_3, VECTOR_4,
};
use super::texture::texture_state;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::Size;
use crate::apple::graphics::metal::FlatShader;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// How the shader of a shape is kept inside it.
#[derive(Clone, Copy, PartialEq, Hash)]
pub(super) enum Edge {
    /// The shader says itself what shows.
    Free,
    /// What it draws shows as far as the picture under it does, which goes a little beyond the shape.
    Picture,
    /// It colors a stretch of a line.
    Line,
}

/// A shader with the values for one node.
#[derive(Clone)]
pub(super) struct Shade {
    pub(super) shader: Arc<FlatShader>,
    /// First the seconds, the room around a shape or the length of a line, and the size.
    pub(super) values: Vec<[f32; 4]>,
    /// The pictures it reads besides the node's own.
    pub(super) pictures: Vec<Arc<Bitmap>>,
}

impl Shade {
    /// Adds what tells this shader and its values from others.
    pub(super) fn add_look(&self, hasher: &mut DefaultHasher) {
        (Arc::as_ptr(&self.shader) as usize).hash(hasher);
        for number in self.values.iter().flatten() {
            number.to_bits().hash(hasher);
        }
    }
}

/// One value a shader sees under a name.
struct Named {
    name: String,
    kind: isize,
    columns: [[f32; 4]; 4],
}

/// The shader `object` for a node of `size`; `None` for nil or one without text.
pub(super) fn shade_for(object: Id, attributes: Id, size: Size, seconds: f64, edge: Edge) -> Option<Shade> {
    if object == 0 {
        return None;
    }
    let source = string::get(held(object, "source"));
    if source.trim().is_empty() {
        return None;
    }
    let (named, textures) = named_values(object, attributes);
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    edge.hash(&mut hasher);
    for value in &named {
        (&value.name, value.kind).hash(&mut hasher);
    }
    for (name, _) in &textures {
        name.hash(&mut hasher);
    }
    static KNOWN: Mutex<Option<HashMap<u64, Arc<FlatShader>>>> = Mutex::new(None);
    let shader = KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(hasher.finish())
        .or_insert_with(|| {
            let names: Vec<&str> = textures.iter().map(|(name, _)| name.as_str()).collect();
            let text = written(&source, &named, &names, edge);
            let values = 1 + named.iter().map(|value| columns_of(value.kind)).sum::<usize>();
            let names = names.iter().map(|name| name.to_string()).collect();
            Arc::new(FlatShader::new(text, values, names))
        })
        .clone();
    let mut values = vec![[seconds as f32, 0.0, size.width as f32, size.height as f32]];
    for value in &named {
        values.extend_from_slice(&value.columns[..columns_of(value.kind)]);
    }
    let pictures = textures.into_iter().map(|(_, picture)| picture).collect();
    Some(Shade {
        shader,
        values,
        pictures,
    })
}

type Textures = Vec<(String, Arc<Bitmap>)>;

/// The uniforms, then the values of the node's attributes, and the textures apart.
fn named_values(shader: Id, attributes: Id) -> (Vec<Named>, Textures) {
    let (mut named, mut textures) = (Vec::new(), Vec::new());
    for uniform in uniforms_of(shader) {
        let name = string::get(held(uniform, "name"));
        let kind = kind_of(uniform);
        if kind == TEXTURE {
            let state = texture_state(held(uniform, "textureValue"));
            textures.extend(state.and_then(|state| state.bitmap).map(|bitmap| (name, bitmap)));
        } else if columns_of(kind) > 0 {
            let columns = numbers_of(uniform);
            named.push(Named { name, kind, columns });
        }
    }
    for attribute in collections::array_items(held(shader, "attributes")) {
        let name = held(attribute, "name");
        let value = match attributes {
            0 => 0,
            attributes => collections::dictionary_get(attributes, name),
        };
        // The half-size kinds count on from the usual four.
        let kind = property_get(attribute, "type").unwrap_or(0) as isize;
        named.push(Named {
            name: string::get(name),
            kind: match kind {
                kind if kind > VECTOR_4 => (kind - VECTOR_4).min(VECTOR_4),
                kind => kind.max(FLOAT),
            },
            columns: if value == 0 {
                Default::default()
            } else {
                numbers_of(value)
            },
        });
    }
    (named, textures)
}

fn columns_of(kind: isize) -> usize {
    match kind {
        FLOAT | VECTOR_2 | VECTOR_3 | VECTOR_4 => 1,
        MATRIX_2 => 2,
        MATRIX_3 => 3,
        MATRIX_4 => 4,
        _ => 0,
    }
}

const START: &str = "
vec2 v_tex_coord;
vec4 v_color_mix;
float u_time;
vec2 u_sprite_size;
float u_path_length;
float v_path_distance;
vec4 picture_at(sampler2D picture, vec2 place) { return texture(picture, vec2(place.x, 1.0 - place.y)); }
vec4 picture_at(sampler2D picture, vec2 place, float level) { return texture(picture, vec2(place.x, 1.0 - place.y), level); }
#define texture2D picture_at
vec4 SKDefaultShading() {
    vec4 found = v_more.y > 0.5 ? vec4(v_tint.rgb, 1.0) : texture(u_texture, v_spot);
    if (v_more.y < 0.5) found.rgb *= v_tint.rgb;
    return found * v_tint.a;
}
";

/// The whole text of a shader.
fn written(source: &str, named: &[Named], textures: &[&str], edge: Edge) -> String {
    let mut globals = String::from(START);
    let mut begin = String::from(
        "    v_color_mix = vec4(v_tint.rgb, 1.0) * v_tint.a;
    u_time = sprite_values[0].x;
    u_sprite_size = sprite_values[0].zw;\n",
    );
    begin += match edge {
        Edge::Free => "    v_tex_coord = vec2(v_spot.x, 1.0 - v_spot.y);\n",
        Edge::Picture => {
            "    v_tex_coord = v_face * 0.5 + 0.5 + v_face * sprite_values[0].y / max(u_sprite_size, vec2(1.0));\n"
        }
        Edge::Line => {
            "    u_path_length = sprite_values[0].y;
    v_path_distance = v_spot.x;
    v_tex_coord = vec2(v_path_distance / max(u_path_length, 0.001), v_face.y * 0.5 + 0.5);\n"
        }
    };
    let mut place = 1;
    for value in named {
        let name = &value.name;
        let column = |index: usize, part: &str| format!("sprite_values[{}]{part}", place + index);
        let (shape, whole) = match value.kind {
            FLOAT => ("float", column(0, ".x")),
            VECTOR_2 => ("vec2", column(0, ".xy")),
            VECTOR_3 => ("vec3", column(0, ".xyz")),
            VECTOR_4 => ("vec4", column(0, "")),
            MATRIX_2 => ("mat2", format!("mat2({}, {})", column(0, ".xy"), column(1, ".xy"))),
            MATRIX_3 => (
                "mat3",
                format!(
                    "mat3({}, {}, {})",
                    column(0, ".xyz"),
                    column(1, ".xyz"),
                    column(2, ".xyz")
                ),
            ),
            _ => (
                "mat4",
                format!(
                    "mat4({}, {}, {}, {})",
                    column(0, ""),
                    column(1, ""),
                    column(2, ""),
                    column(3, "")
                ),
            ),
        };
        globals.push_str(&format!("{shape} {name};\n"));
        begin.push_str(&format!("    {name} = {whole};\n"));
        place += columns_of(value.kind);
    }
    let given: Vec<&str> = named
        .iter()
        .map(|value| value.name.as_str())
        .chain(textures.iter().copied())
        .collect();
    let (own, left_out) = without_declarations(source, &given);
    let end = match edge {
        Edge::Free | Edge::Line => "",
        Edge::Picture => "    sprite_color *= texture(u_texture, v_spot).a;\n",
    };
    format!(
        "{globals}{left_out}#define gl_FragColor sprite_color
{own}
void main() {{
{begin}    sprite_main();
{end}    sprite_color.rgb += (1.0 - sprite_color.a) * v_more.z;
}}
"
    )
}

/// What SpriteKit gives every shader; a game may declare it as well.
const ALWAYS_THERE: [&str; 7] = [
    "u_texture",
    "u_time",
    "u_sprite_size",
    "u_path_length",
    "v_tex_coord",
    "v_color_mix",
    "v_path_distance",
];

/// A shader's text without its declarations of outside values, its `main` renamed, and those values nobody gives.
fn without_declarations(source: &str, given: &[&str]) -> (String, String) {
    let (mut own, mut missing) = (String::new(), String::new());
    for line in source.lines() {
        let text = line.trim_start();
        let first = text.split_whitespace().next().unwrap_or_default();
        match first {
            "uniform" | "varying" => {
                let Some((declared, rest)) = text.split_once(';') else {
                    continue;
                };
                let words: Vec<&str> = declared
                    .split_whitespace()
                    .skip(1)
                    .filter(|word| !matches!(*word, "highp" | "mediump" | "lowp"))
                    .collect();
                if let [shape, names @ ..] = words.as_slice() {
                    for name in names.concat().split(',') {
                        let known = given.contains(&name) || ALWAYS_THERE.contains(&name);
                        if !known && *shape == "sampler2D" {
                            missing.push_str(&format!("#define {name} u_texture\n"));
                        } else if !known {
                            missing.push_str(&format!("{shape} {name};\n"));
                        }
                    }
                }
                own.push_str(rest);
            }
            "precision" | "#version" | "#extension" => {}
            _ => own.push_str(line),
        }
        own.push('\n');
    }
    (renamed_main(&own), missing)
}

/// Turns `void main()` into `void sprite_main()`, however it is spaced.
fn renamed_main(text: &str) -> String {
    let mut from = 0;
    while let Some(found) = text[from..].find("main") {
        let place = from + found;
        let before = text[..place].trim_end();
        let after = text[place + 4..].trim_start();
        let is_name = before.len() < place && before.ends_with("void");
        if is_name && after.starts_with('(') {
            return format!("{}sprite_main{}", &text[..place], &text[place + 4..]);
        }
        from = place + 4;
    }
    text.to_string()
}
