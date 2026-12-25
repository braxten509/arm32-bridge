//! Skies: backgrounds that lie all around a scene and turn with the camera, and the light they give.
//!
//! Used by `super::renderer` for both ways of drawing, by `super::mirrors`, and by `super::saved_shapes` for skies of scene files. Uses
//! `super::{contents, geometry_buffers, material, renderer, texture}`.
//!
//! Apple's page of `SCNMaterialProperty.contents` names the forms: six square pictures (+X, -X, +Y, -Y, +Z, -Z), a
//! strip of them, or a picture twice as wide as high that covers a ball. How the pictures join follows from the marks
//! in that page's examples. The first look is towards +Z of the pictures, so that nothing appears mirrored.
//!
//! Main parts, in order: `sky_around`, the shapes that carry the pictures, the light of the surroundings, and a sky
//! that is worked out from numbers.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, Mutex, Weak};

use super::contents::picture_in;
use super::geometry_buffers::DecodedMesh;
use super::material::{
    intensity_of, property_contents, resolve_property_contents, ResolvedMaterial, LIGHTING_MODEL_CONSTANT,
};
use super::math::{ScnMatrix4, ScnVector3, MATRIX4_IDENTITY};
use super::texture::{SampledTexture, WRAP_CLAMP};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple_objects::runtime::Id;

/// How the pictures of a sky lie on what carries them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Form {
    /// A picture for each side of a cube.
    Six,
    /// The six sides in one picture, from top to bottom or from left to right, each this many dots wide.
    Down(usize),
    Across(usize),
    /// One picture around a ball.
    Ball,
}

/// How near a sky may come; what carries it is 1 away.
const NEAREST: f32 = 0.001;

/// What carries a sky, with the pictures on it.
pub(super) struct Sky {
    pub(super) mesh: Arc<DecodedMesh>,
    pub(super) materials: Vec<ResolvedMaterial>,
    /// Turns directions from the camera into what it shows, always between its nearest and farthest place.
    pub(super) view_projection: ScnMatrix4,
}

fn pictures_of(property: Id) -> Option<(Form, Vec<Arc<Bitmap>>)> {
    let contents = property_contents(property);
    if collections::is_array(contents) {
        let pictures: Vec<_> = collections::array_items(contents)
            .into_iter()
            .filter_map(picture_in)
            .collect();
        return (pictures.len() == 6).then_some((Form::Six, pictures));
    }
    let picture = picture_in(contents)?;
    let form = match (picture.width, picture.height) {
        (0, _) | (_, 0) => return None,
        (width, height) if height == 6 * width => Form::Down(width),
        (width, height) if width == 6 * height => Form::Across(height),
        (width, height) if width == 2 * height => Form::Ball,
        _ => return None,
    };
    Some((form, vec![picture]))
}

/// Surroundings in a form that tells the color in every direction.
pub(super) enum SixSides {
    /// One picture around a ball.
    Round(Arc<Bitmap>),
    /// A picture for each side of a cube.
    Apart(Box<[SampledTexture; 6]>),
}

/// The surroundings in a material's part; `None` for a color or a flat picture.
pub(super) fn six_sides(property: Id) -> Option<SixSides> {
    let (form, pictures) = pictures_of(property)?;
    let first = pictures.first()?.clone();
    let sixth = |side: usize, scale_at: usize, start_at: usize| {
        let mut transform = MATRIX4_IDENTITY;
        transform.values[scale_at] = 1.0 / 6.0;
        transform.values[start_at] = side as f32 / 6.0;
        SampledTexture {
            transform,
            ..SampledTexture::new(first.clone())
        }
    };
    Some(match form {
        Form::Ball => SixSides::Round(first),
        Form::Six => SixSides::Apart(
            pictures
                .into_iter()
                .map(SampledTexture::new)
                .collect::<Vec<_>>()
                .try_into()
                .ok()?,
        ),
        Form::Across(_) => SixSides::Apart(Box::new([0, 1, 2, 3, 4, 5].map(|side| sixth(side, 0, 12)))),
        Form::Down(_) => SixSides::Apart(Box::new([0, 1, 2, 3, 4, 5].map(|side| sixth(side, 5, 13)))),
    })
}

/// The sky a scene's background is; `None` for a color or a flat picture.
pub(super) fn sky_around(property: Id, view_projection: ScnMatrix4) -> Option<Sky> {
    let mut view_projection = view_projection;
    let values = &mut view_projection.values;
    // A camera without perspective looks the same way everywhere.
    if property == 0 || [3, 7, 11].iter().all(|&place| values[place] == 0.0) {
        return None;
    }
    // The sky moves with the camera, so where that is does not matter, however far out.
    for row in 0..3 {
        values[row * 4 + 2] = values[row * 4 + 3];
    }
    values[12..].copy_from_slice(&[0.0, 0.0, -2.0 * NEAREST, 0.0]);
    let (form, pictures) = pictures_of(property)?;
    let (_, own) = resolve_property_contents(property, [1.0; 4]);
    let intensity = intensity_of(property);
    let materials = pictures.into_iter().map(|picture| ResolvedMaterial {
        diffuse_color: [intensity, intensity, intensity, 1.0],
        diffuse_texture: Some(SampledTexture {
            wrap_horizontal: own.as_ref().map_or(WRAP_CLAMP, |own| own.wrap_horizontal),
            wrap_vertical: own.as_ref().map_or(WRAP_CLAMP, |own| own.wrap_vertical),
            transform: match &own {
                Some(own) if form == Form::Ball => own.transform,
                _ => MATRIX4_IDENTITY,
            },
            smooth: true,
            shrinks: false,
            ..SampledTexture::new(picture)
        }),
        lighting_model: LIGHTING_MODEL_CONSTANT.to_string(),
        double_sided: true,
        writes_depth: false,
        reads_depth: false,
        ..ResolvedMaterial::default()
    });
    Some(Sky {
        mesh: mesh_of(form),
        materials: materials.collect(),
        view_projection,
    })
}

// ----- What carries the pictures -----

fn mesh_of(form: Form) -> Arc<DecodedMesh> {
    static KNOWN: Mutex<Option<HashMap<Form, Arc<DecodedMesh>>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    let make = || Arc::new(if form == Form::Ball { ball() } else { cube(form) });
    known.entry(form).or_insert_with(make).clone()
}

fn cube(form: Form) -> DecodedMesh {
    let mut mesh = DecodedMesh::default();
    for side in 0..6 {
        let first = mesh.positions.len();
        for (across, down) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (right, below) = (across * 2.0 - 1.0, down * 2.0 - 1.0);
            // Where a dot of each picture lies, as graphics chips have it.
            let (x, y, z) = match side {
                0 => (1.0, -below, -right),
                1 => (-1.0, -below, right),
                2 => (right, 1.0, below),
                3 => (right, -1.0, -below),
                4 => (right, -below, 1.0),
                _ => (-right, -below, -1.0),
            };
            mesh.positions.push(ScnVector3 { x, y, z: -z });
            // Half a dot in from the edge, the next picture of a strip does not shine through.
            let inside = |place: f32, size: usize| {
                let edge = 0.5 / size.max(1) as f32;
                (side as f32 + place.clamp(edge, 1.0 - edge)) / 6.0
            };
            mesh.texcoords.push(match form {
                Form::Down(size) => [across, inside(down, size)],
                Form::Across(size) => [inside(across, size), down],
                _ => [across, down],
            });
        }
        mesh.element_triangles
            .push(vec![[first, first + 1, first + 2], [first + 2, first + 1, first + 3]]);
    }
    finished(mesh)
}

fn ball() -> DecodedMesh {
    const COLUMNS: usize = 64;
    const ROWS: usize = 32;
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for row in 0..=ROWS {
        for column in 0..=COLUMNS {
            let (across, down) = (column as f32 / COLUMNS as f32, row as f32 / ROWS as f32);
            let (around, up) = (across * 2.0 * PI, (0.5 - down) * PI);
            mesh.positions.push(ScnVector3 {
                x: around.cos() * up.cos(),
                y: up.sin(),
                z: around.sin() * up.cos(),
            });
            mesh.texcoords.push([across, down]);
            if row < ROWS && column < COLUMNS {
                let first = row * (COLUMNS + 1) + column;
                let below = first + COLUMNS + 1;
                triangles.extend([[first, first + 1, below], [below, first + 1, below + 1]]);
            }
        }
    }
    mesh.element_triangles.push(triangles);
    finished(mesh)
}

fn finished(mut mesh: DecodedMesh) -> DecodedMesh {
    mesh.normals = vec![ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }; mesh.positions.len()];
    mesh
}

// ----- Light of the surroundings -----

/// The middle color of a picture, by its address, while that picture lives.
type MiddleColors = HashMap<usize, (Weak<Bitmap>, [f32; 3])>;

/// How bright and of what color the surroundings of a scene are, all taken together.
pub(super) fn surrounding_light(property: Id) -> Option<[f32; 3]> {
    if property == 0 || property_contents(property) == 0 {
        return None;
    }
    let intensity = intensity_of(property);
    let Some((_, pictures)) = pictures_of(property) else {
        let (color, picture) = resolve_property_contents(property, [0.0; 4]);
        let shown = picture.map_or([1.0; 3], |picture| middle_color(&picture.bitmap));
        return Some([0, 1, 2].map(|part| color[part] * shown[part]));
    };
    let share = intensity / pictures.len() as f32;
    let colors = pictures.iter().map(middle_color);
    Some(colors.fold([0.0; 3], |sum, color| {
        [0, 1, 2].map(|part| sum[part] + color[part] * share)
    }))
}

pub(super) fn middle_color(picture: &Arc<Bitmap>) -> [f32; 3] {
    /// Places looked at along each side.
    const PLACES: usize = 16;
    static KNOWN: Mutex<Option<MiddleColors>> = Mutex::new(None);
    let address = Arc::as_ptr(picture) as usize;
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if let Some((source, color)) = known.get(&address) {
        if source.strong_count() > 0 {
            return *color;
        }
    }
    let texture = SampledTexture::new(picture.clone());
    let mut sum = [0.0; 3];
    for place in 0..PLACES * PLACES {
        let [across, down] = [place % PLACES, place / PLACES].map(|at| (at as f32 + 0.5) / PLACES as f32);
        let found = texture.sample(across, down);
        sum = [0, 1, 2].map(|part| sum[part] + found[part] * found[3]);
    }
    let color = sum.map(|part| part / (PLACES * PLACES) as f32);
    known.retain(|_, (source, _)| source.strong_count() > 0);
    known.insert(address, (Arc::downgrade(picture), color));
    color
}

// ----- A sky from numbers -----

/// The numbers Apple's editor keeps of a sky it works out itself.
pub(super) struct SkyNumbers {
    /// -1 and less leaves only grays.
    pub(super) saturation: f64,
    /// 0 is sunrise, 0.5 noon, 1 sunset.
    pub(super) sun: f64,
    pub(super) ground: [f64; 4],
}

/// A picture around a ball with a sky like the one that Apple works out; the exact colors are our own.
pub(super) fn computed_sky(numbers: &SkyNumbers) -> Bitmap {
    const HEIGHT: usize = 128;
    const TOP: [f64; 3] = [0.24, 0.44, 0.74];
    const HORIZON: [f64; 3] = [0.80, 0.88, 0.95];
    let day = 0.35 + 0.65 * (numbers.sun.clamp(0.0, 1.0) * std::f64::consts::PI).sin();
    let colorful = (1.0 + numbers.saturation).clamp(0.0, 1.0);
    let mut data = Vec::with_capacity(HEIGHT * HEIGHT * 2 * 4);
    for row in 0..HEIGHT {
        let up = 1.0 - (row as f64 + 0.5) / (HEIGHT / 2) as f64;
        let color = if up < 0.0 {
            [numbers.ground[0], numbers.ground[1], numbers.ground[2]]
        } else {
            let height = up.sqrt();
            let sky = [0, 1, 2].map(|part| (HORIZON[part] + (TOP[part] - HORIZON[part]) * height) * day);
            let gray = sky[0] * 0.3 + sky[1] * 0.59 + sky[2] * 0.11;
            sky.map(|part| gray + (part - gray) * colorful)
        };
        let [red, green, blue] = color.map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
        data.extend([red, green, blue, u8::MAX].repeat(HEIGHT * 2));
    }
    Bitmap {
        width: HEIGHT * 2,
        height: HEIGHT,
        bits_per_pixel: 32,
        bytes_per_row: HEIGHT * 2 * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    }
}
