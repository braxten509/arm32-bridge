//! The shaders behind GLKit's effects: written for the settings in use, and given their values.
//!
//! Used by `super::effect` (`prepare` with a `Look`) and `super::skybox` (`program_for`, `put_picture`).
//! Uses `super::math` and `crate::apple::graphics::{eagl, opengl}`.
//!
//! Main parts, in order: OpenGL calls and numbers, `Look`, `prepare`, the values' places, the
//! shader texts, and the table of finished programs.
//!
//! The formulas are OpenGL ES 1.1's; Apple's effect gave the same colors in every measured case.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fmt::Write;
use std::sync::Mutex;

use super::math::{Matrix3, Matrix4};
use crate::apple::graphics::{eagl, opengl};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

opengl::system! {
    glBindAttribLocation(program: u32, index: u32, name: *const libc::c_char);
    glVertexAttrib4fv(index: u32, values: *const f32);
}

/// The attribute numbers games use (`GLKVertexAttrib`), with their names in the shaders.
const ATTRIBUTES: [&str; 5] = ["place", "normal", "color", "corner0", "corner1"];
const COLOR_ATTRIBUTE: u32 = 2;
const TEXTURE_CUBE_MAP: u32 = 0x8513;
const CUBE_UNIT: u32 = 2;

/// Where each value is in the shaders' one list, in groups of four numbers.
const WHOLE_MATRIX: usize = 0;
const MODELVIEW: usize = 4;
const NORMALS: usize = 8;
const REFLECTION: usize = 11;
const SCENE_AMBIENT: usize = 14;
const MATERIAL: usize = 15;
const SHININESS_AND_FOG: usize = 19;
const FOG_COLOR: usize = 20;
const LIGHTS: usize = 21;
const GROUPS_PER_LIGHT: usize = 6;
const MOST_LIGHTS: usize = 3;
const GROUPS: usize = LIGHTS + GROUPS_PER_LIGHT * MOST_LIGHTS;

/// One texture of an effect: its OpenGL name, target, and how it mixes with the color so far.
#[derive(Clone, Copy)]
pub(super) struct Picture {
    pub(super) name: u32,
    pub(super) target: u32,
    pub(super) mode: i32,
}

/// Everything an effect is set to when a game is about to draw.
pub(super) struct Look {
    pub(super) modelview: Matrix4,
    /// Projection times modelview.
    pub(super) whole: Matrix4,
    pub(super) normals: Matrix3,
    pub(super) lights: Vec<[f32; 24]>,
    pub(super) per_pixel: bool,
    pub(super) two_sided: bool,
    pub(super) color_is_material: bool,
    pub(super) scene_ambient: [f32; 4],
    pub(super) material: [[f32; 4]; 4],
    pub(super) shininess: f32,
    /// The color of everything whose corners have none, unless the game turned that off.
    pub(super) constant_color: Option<[f32; 4]>,
    pub(super) pictures: [Option<Picture>; 2],
    pub(super) second_goes_first: bool,
    pub(super) cube: Option<Picture>,
    pub(super) reflection: Matrix3,
    pub(super) fog: Option<(i32, [f32; 4], [f32; 3])>,
}

/// Puts the shader for `look` to use, with its values and textures.
pub(super) fn prepare(look: &Look) {
    if eagl::current_egl_context() == 0 || eagl::current_is_es1() {
        return;
    }
    let (corners, pixels) = (corner_shader(look), pixel_shader(look));
    let Some(program) = program_for(&corners, &pixels) else {
        return;
    };
    let values = values(look);
    unsafe {
        opengl::glUseProgram(program.name);
        opengl::glUniform4fv(program.values, GROUPS as i32, values.as_ptr().cast());
        if let Some(color) = look.constant_color {
            // An enabled color list of the game's wins over this, as on the iPhone.
            glVertexAttrib4fv(COLOR_ATTRIBUTE, color.as_ptr());
        }
        let mut unit = 0;
        opengl::glGetIntegerv(opengl::ACTIVE_TEXTURE, &mut unit);
        for (index, picture) in look.pictures.iter().chain([&look.cube]).enumerate() {
            if let Some(picture) = picture {
                opengl::glActiveTexture(opengl::TEXTURE0 + index as u32);
                opengl::glBindTexture(picture.target, picture.name);
            }
        }
        opengl::glActiveTexture(unit as u32);
    }
}

fn values(look: &Look) -> [[f32; 4]; GROUPS] {
    let mut all = [[0.0; 4]; GROUPS];
    for column in 0..4 {
        all[WHOLE_MATRIX + column].copy_from_slice(&look.whole.values[column * 4..column * 4 + 4]);
        all[MODELVIEW + column].copy_from_slice(&look.modelview.values[column * 4..column * 4 + 4]);
        all[MATERIAL + column] = look.material[column];
    }
    for column in 0..3 {
        all[NORMALS + column][..3].copy_from_slice(&look.normals.values[column * 3..column * 3 + 3]);
        all[REFLECTION + column][..3].copy_from_slice(&look.reflection.values[column * 3..column * 3 + 3]);
    }
    all[SCENE_AMBIENT] = look.scene_ambient;
    all[SHININESS_AND_FOG][0] = look.shininess;
    if let Some((_, color, reach)) = look.fog {
        all[SHININESS_AND_FOG][1..].copy_from_slice(&reach);
        all[FOG_COLOR] = color;
    }
    for (index, light) in look.lights.iter().take(MOST_LIGHTS).enumerate() {
        for (group, numbers) in light.chunks_exact(4).enumerate() {
            all[LIGHTS + index * GROUPS_PER_LIGHT + group].copy_from_slice(numbers);
        }
    }
    all
}

/// What both shaders start with: the values, and what goes from the corners to the pixels.
fn shared_text(look: &Look) -> String {
    let mut text = String::from("precision highp float;\n");
    let _ = writeln!(text, "uniform highp vec4 values[{GROUPS}];");
    text.push_str("varying vec4 shown;\n");
    if !look.lights.is_empty() && look.two_sided && !look.per_pixel {
        text.push_str("varying vec4 behind;\n");
    }
    if needs_normals_per_pixel(look) {
        text.push_str("varying vec3 facing;\n");
    }
    if needs_normals_per_pixel(look) || look.fog.is_some() {
        text.push_str("varying vec3 seen;\n");
    }
    for (index, _) in look
        .pictures
        .iter()
        .enumerate()
        .filter(|(_, picture)| picture.is_some())
    {
        let _ = writeln!(text, "varying vec2 spot{index};");
    }
    text
}

fn needs_normals_per_pixel(look: &Look) -> bool {
    (!look.lights.is_empty() && look.per_pixel) || look.cube.is_some()
}

/// `vec4 lit(vec3 normal, vec3 at, vec4 tint)`: the color of a point, from the lights that are on.
fn light_text(look: &Look) -> String {
    let [ambient, diffuse] = if look.color_is_material {
        ["tint".to_string(), "tint".to_string()]
    } else {
        [1, 2].map(|part| format!("values[{}]", MATERIAL + part))
    };
    let (emissive, specular) = (MATERIAL, MATERIAL + 3);
    let mut text = format!(
        "vec4 lit(vec3 normal, vec3 at, vec4 tint) {{\n\
         vec4 ambient = {ambient}; vec4 diffuse = {diffuse};\n\
         vec3 sum = values[{emissive}].rgb + values[{SCENE_AMBIENT}].rgb * ambient.rgb;\n"
    );
    for index in 0..look.lights.len().min(MOST_LIGHTS) {
        let first = LIGHTS + index * GROUPS_PER_LIGHT;
        let [place, glow, color, shine, spot, loss] = std::array::from_fn(|group| first + group);
        let _ = write!(
            text,
            "{{ vec3 way = values[{place}].xyz; float power = 1.0;\n\
             if (values[{place}].w != 0.0) {{\n\
             way = way / values[{place}].w - at; float far = length(way); way = way / max(far, 1e-6);\n\
             power = 1.0 / (values[{loss}].x + values[{loss}].y * far + values[{loss}].z * far * far);\n\
             if (values[{spot}].w > -1.5) {{\n\
             float inside = dot(-way, normalize(values[{spot}].xyz));\n\
             power = inside < values[{spot}].w ? 0.0 : power * (values[{loss}].w == 0.0 ? 1.0 : \
             pow(max(inside, 0.0), values[{loss}].w)); }}\n\
             }} else {{ way = normalize(way); }}\n\
             float toward = max(dot(normal, way), 0.0);\n\
             vec3 part = values[{glow}].rgb * ambient.rgb + toward * values[{color}].rgb * diffuse.rgb;\n\
             if (toward > 0.0) {{\n\
             float straight = max(dot(normal, normalize(way + vec3(0.0, 0.0, 1.0))), 0.0);\n\
             float bright = values[{SHININESS_AND_FOG}].x == 0.0 ? 1.0 : \
             pow(max(straight, 1e-6), values[{SHININESS_AND_FOG}].x);\n\
             part += bright * values[{shine}].rgb * values[{specular}].rgb; }}\n\
             sum += power * part; }}\n"
        );
    }
    text.push_str("return clamp(vec4(sum, diffuse.a), 0.0, 1.0); }\n");
    text
}

fn corner_shader(look: &Look) -> String {
    let mut text = shared_text(look);
    text.push_str(
        "attribute vec4 place; attribute vec3 normal; attribute vec4 color;\n\
         attribute vec2 corner0; attribute vec2 corner1;\n",
    );
    let lit_here = !look.lights.is_empty() && !look.per_pixel;
    if lit_here {
        text.push_str(&light_text(look));
    }
    let (whole, model, turn) = (WHOLE_MATRIX, MODELVIEW, NORMALS);
    let _ = write!(
        text,
        "void main() {{\n\
         gl_Position = mat4(values[{whole}], values[{}], values[{}], values[{}]) * place;\n\
         vec3 at = (mat4(values[{model}], values[{}], values[{}], values[{}]) * place).xyz;\n\
         shown = color;\n",
        whole + 1,
        whole + 2,
        whole + 3,
        model + 1,
        model + 2,
        model + 3,
    );
    if !look.lights.is_empty() || look.cube.is_some() {
        let _ = writeln!(
            text,
            "vec3 out_of = normalize(mat3(values[{turn}].xyz, values[{}].xyz, values[{}].xyz) * normal);",
            turn + 1,
            turn + 2
        );
    }
    if lit_here {
        text.push_str("shown = lit(out_of, at, color);\n");
        if look.two_sided {
            text.push_str("behind = lit(-out_of, at, color);\n");
        }
    }
    if needs_normals_per_pixel(look) {
        text.push_str("facing = out_of;\n");
    }
    if needs_normals_per_pixel(look) || look.fog.is_some() {
        text.push_str("seen = at;\n");
    }
    for (index, _) in look
        .pictures
        .iter()
        .enumerate()
        .filter(|(_, picture)| picture.is_some())
    {
        let _ = writeln!(text, "spot{index} = corner{index};");
    }
    text.push_str("}\n");
    text
}

/// The line that mixes a texture's color `from` into `result` (`GLKTextureEnvMode`).
fn mix_text(from: &str, mode: i32) -> String {
    match mode {
        0 => format!("result = {from};\n"),
        2 => format!("{{ vec4 over = {from}; result.rgb = mix(result.rgb, over.rgb, over.a); }}\n"),
        _ => format!("result *= {from};\n"),
    }
}

fn pixel_shader(look: &Look) -> String {
    let mut text = shared_text(look);
    let lit_here = !look.lights.is_empty() && look.per_pixel;
    if lit_here {
        text.push_str(&light_text(look));
    }
    for (index, _) in look
        .pictures
        .iter()
        .enumerate()
        .filter(|(_, picture)| picture.is_some())
    {
        let _ = writeln!(text, "uniform sampler2D picture{index};");
    }
    if look.cube.is_some() {
        text.push_str("uniform samplerCube around;\n");
    }
    text.push_str("void main() {\nvec4 result = shown;\n");
    if lit_here {
        let side = if look.two_sided {
            "(gl_FrontFacing ? 1.0 : -1.0)"
        } else {
            "1.0"
        };
        let _ = writeln!(text, "result = lit(normalize(facing) * {side}, seen, shown);");
    } else if !look.lights.is_empty() && look.two_sided {
        text.push_str("result = mix(behind, shown, gl_FrontFacing ? 1.0 : 0.0);\n");
    }
    let order = if look.second_goes_first { [1, 0] } else { [0, 1] };
    for index in order {
        if let Some(picture) = &look.pictures[index] {
            text.push_str(&mix_text(
                &format!("texture2D(picture{index}, spot{index})"),
                picture.mode,
            ));
        }
    }
    if let Some(cube) = &look.cube {
        let _ = writeln!(
            text,
            "vec3 back = mat3(values[{REFLECTION}].xyz, values[{}].xyz, values[{}].xyz) * \
             reflect(normalize(seen), normalize(facing));",
            REFLECTION + 1,
            REFLECTION + 2
        );
        text.push_str(&mix_text("textureCube(around, back)", cube.mode));
    }
    if let Some((mode, _, _)) = look.fog {
        let reach = format!("values[{SHININESS_AND_FOG}]");
        let clear = match mode {
            0 => format!("exp(-{reach}.y * far)"),
            1 => format!("exp(-{reach}.y * far * {reach}.y * far)"),
            _ => format!("({reach}.w - far) / ({reach}.w - {reach}.z)"),
        };
        let _ = write!(
            text,
            "float far = abs(seen.z);\n\
             result = mix(values[{FOG_COLOR}], result, clamp({clear}, 0.0, 1.0));\n"
        );
    }
    text.push_str("gl_FragColor = result;\n}\n");
    text
}

/// A finished program and the place of its values.
#[derive(Clone, Copy)]
pub(super) struct Program {
    pub(super) name: u32,
    pub(super) values: i32,
}

/// Finished programs, by share group and shader texts. Contexts of one group have the same programs.
type Programs = BTreeMap<(Id, String, String), Option<Program>>;

static PROGRAMS: Mutex<Programs> = Mutex::new(BTreeMap::new());

/// The program of these shaders in the current context, made on first use; `None` when it can't be made.
pub(super) fn program_for(corners: &str, pixels: &str) -> Option<Program> {
    let context = runtime::send(runtime::class_named("EAGLContext"), "currentContext", &[]);
    let group = runtime::send(context, "sharegroup", &[]);
    let key = (group, corners.to_string(), pixels.to_string());
    let mut programs = PROGRAMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&found) = programs.get(&key) {
        return found;
    }
    if !programs.keys().any(|(known, _, _)| *known == group) {
        // Kept, so that no later group gets the same address and finds programs it doesn't have.
        counted::retain(group);
    }
    let made = unsafe { make_program(corners, pixels) };
    programs.insert(key, made);
    made
}

unsafe fn make_program(corners: &str, pixels: &str) -> Option<Program> {
    let name = opengl::glCreateProgram();
    for (kind, text) in [(opengl::VERTEX_SHADER, corners), (opengl::FRAGMENT_SHADER, pixels)] {
        let shader = opengl::glCreateShader(kind);
        let (start, length) = (text.as_ptr(), text.len() as i32);
        opengl::glShaderSource(shader, 1, &start, &length);
        opengl::glCompileShader(shader);
        let mut good = 0;
        opengl::glGetShaderiv(shader, opengl::COMPILE_STATUS, &mut good);
        if good == 0 {
            let mut told = [0u8; 512];
            let mut told_length = 0;
            opengl::glGetShaderInfoLog(shader, told.len() as i32, &mut told_length, told.as_mut_ptr());
            let told = String::from_utf8_lossy(&told[..told_length.clamp(0, 512) as usize]);
            crate::log!("GLKit: an effect's shader can't be built: {told}\n{text}");
            return None;
        }
        opengl::glAttachShader(name, shader);
        opengl::glDeleteShader(shader);
    }
    for (index, attribute) in ATTRIBUTES.iter().enumerate() {
        let attribute = CString::new(*attribute).expect("no zero byte");
        glBindAttribLocation(name, index as u32, attribute.as_ptr());
    }
    opengl::glLinkProgram(name);
    let mut good = 0;
    opengl::glGetProgramiv(name, opengl::LINK_STATUS, &mut good);
    if good == 0 {
        crate::log!("GLKit: an effect's shaders don't go together");
        return None;
    }
    let mut before = 0;
    opengl::glGetIntegerv(opengl::CURRENT_PROGRAM, &mut before);
    opengl::glUseProgram(name);
    for (sampler, unit) in [(c"picture0", 0), (c"picture1", 1), (c"around", CUBE_UNIT as i32)] {
        let place = opengl::glGetUniformLocation(name, sampler.as_ptr());
        if place >= 0 {
            opengl::glUniform1i(place, unit);
        }
    }
    opengl::glUseProgram(before as u32);
    let values = opengl::glGetUniformLocation(name, c"values".as_ptr());
    Some(Program { name, values })
}

/// Puts a cube texture where the shaders look for it, and leaves the game's texture unit chosen.
pub(super) fn put_cube(name: u32) {
    unsafe {
        let mut unit = 0;
        opengl::glGetIntegerv(opengl::ACTIVE_TEXTURE, &mut unit);
        opengl::glActiveTexture(opengl::TEXTURE0 + CUBE_UNIT);
        opengl::glBindTexture(TEXTURE_CUBE_MAP, name);
        opengl::glActiveTexture(unit as u32);
    }
}
