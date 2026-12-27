//! Surfaces that show what is around them, as polished metal does.
//!
//! Used by `super::{chip, renderer, shading, surface_pictures}`. Uses `super::{contents, material, math, skies,
//! texture}`, `crate::apple::graphics::drawing` and `crate::apple::shared::properties`.
//!
//! All forms of surroundings are turned into the one that covers a ball. Only a square picture stays what it is: what
//! a small polished ball in front of the camera shows.
//!
//! Main parts, in order: `Mirror` with `mirror_of`, `light_around`, what the processor sees in a mirror (`seen_in`),
//! and the picture around a ball made from six others.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, Mutex, Weak};

use super::contents::picture_in;
use super::material::{intensity_of, property_contents};
use super::math::{vector3_add, vector3_cross, vector3_dot, vector3_scale, vector3_sub, ScnVector3};
use super::skies::{six_sides, SixSides};
use super::texture::{SampledTexture, WRAP_CLAMP, WRAP_REPEAT};
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// The highest picture around a ball that is made here.
const MOST_ROWS: usize = 512;
/// The smallest copy that still tells light from dark sides is this many times smaller than a halving to nothing.
const SMALLEST_KEPT: f32 = 2.0;
/// How much a surface that is no metal mirrors when looked at straight on.
const PLAIN_SHARE: f32 = 0.04;

/// What a surface shows of its surroundings.
#[derive(Clone)]
pub struct Mirror {
    /// Covers a ball, or is what a small polished ball shows when `eye` is there.
    pub(super) texture: SampledTexture,
    /// The camera's directions to its right and up, for a picture that turns with it.
    pub(super) eye: Option<[ScnVector3; 2]>,
    pub(super) strength: f32,
    /// How much more is seen at the rim than in the middle; 0 for the same everywhere.
    pub(super) rim: f32,
}

impl Mirror {
    /// How many halvings lie between a clear and a fully rough mirror.
    pub(super) fn halvings(&self) -> f32 {
        ((self.texture.width.max(1) as f32).log2() - SMALLEST_KEPT).max(0.0)
    }
}

/// The surroundings a game gave `property` of `material`, which also tells how its rim shows them. For the scene's
/// own surroundings `material` is 0; then a color or a flat picture is `None`, as on Apple's system.
pub(super) fn mirror_of(property: Id, material: Id) -> Option<Mirror> {
    if property == 0 {
        return None;
    }
    let (picture, eye) = match six_sides(property) {
        Some(SixSides::Round(picture)) => (picture, None),
        Some(SixSides::Apart(pictures)) => (rounded(&pictures), None),
        None if material == 0 => return None,
        None => flat_mirror(property)?,
    };
    Some(Mirror {
        eye,
        texture: SampledTexture {
            wrap_horizontal: if eye.is_some() { WRAP_CLAMP } else { WRAP_REPEAT },
            shrinks: true,
            ..SampledTexture::of_colors(picture)
        },
        strength: intensity_of(property),
        rim: property_get(material, "fresnelExponent").map_or(0.0, |bits| f64::from_bits(bits) as f32),
    })
}

/// A uniform room mirror for physically based surfaces under automatic default lighting.
pub(super) fn default_room_mirror() -> Mirror {
    Mirror {
        eye: None,
        texture: SampledTexture {
            wrap_horizontal: WRAP_REPEAT,
            shrinks: true,
            ..SampledTexture::of_colors(one_color([160, 160, 160]))
        },
        strength: 1.0,
        rim: 0.0,
    }
}
fn flat_mirror(property: Id) -> Option<(Arc<Bitmap>, Option<[ScnVector3; 2]>)> {
    let contents = property_contents(property);
    if let Some(picture) = picture_in(contents) {
        let right = ScnVector3 { x: 1.0, y: 0.0, z: 0.0 };
        let up = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
        return Some((picture, Some([right, up])));
    }
    let [red, green, blue, _] = drawing::rgba_if_color(contents)?;
    let color = [red, green, blue].map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
    (color != [0; 3]).then(|| (one_color(color), None))
}

fn one_color([red, green, blue]: [u8; 3]) -> Arc<Bitmap> {
    /// Forgotten when there are more, as when a game changes the color all the time.
    const MOST: usize = 64;
    static KNOWN: Mutex<Option<HashMap<[u8; 3], Arc<Bitmap>>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if known.len() > MOST {
        known.clear();
    }
    let make = || {
        Arc::new(Bitmap {
            width: 1,
            height: 1,
            bits_per_pixel: 32,
            bytes_per_row: 4,
            info: PREMULTIPLIED_LAST,
            space: Space::Rgb,
            data: vec![red, green, blue, u8::MAX],
        })
    };
    known.entry([red, green, blue]).or_insert_with(make).clone()
}

// ----- The light of the surroundings -----

/// The light that reaches a surface from all around: in the middle, and how much more of red, green and blue comes
/// to one that faces a direction.
#[derive(Clone, Copy, Default)]
pub(super) struct LightAround {
    pub(super) middle: [f32; 3],
    pub(super) slopes: [ScnVector3; 3],
}

/// The light of a picture, by its address, while that picture lives.
type KnownLights = HashMap<usize, (Weak<Bitmap>, LightAround)>;

pub(super) fn light_around(mirror: &Mirror) -> LightAround {
    static KNOWN: Mutex<Option<KnownLights>> = Mutex::new(None);
    let picture = &mirror.texture.bitmap;
    let address = Arc::as_ptr(picture) as usize;
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    let fresh = known.get(&address).filter(|(source, _)| source.strong_count() > 0);
    let light = fresh.map(|(_, light)| *light).unwrap_or_else(|| {
        let light = gathered_light(&mirror.texture);
        known.retain(|_, (source, _)| source.strong_count() > 0);
        known.insert(address, (Arc::downgrade(picture), light));
        light
    });
    LightAround {
        middle: light.middle.map(|part| part * mirror.strength),
        slopes: light.slopes.map(|slope| vector3_scale(slope, mirror.strength)),
    }
}

/// Adds up the light from everywhere, as far as it changes evenly from one side to the other.
fn gathered_light(texture: &SampledTexture) -> LightAround {
    const ROWS: usize = 16;
    const COLUMNS: usize = 32;
    let mut light = LightAround::default();
    let mut whole = 0.0;
    for row in 0..ROWS {
        let down = (row as f32 + 0.5) / ROWS as f32;
        let up = (0.5 - down) * PI;
        for column in 0..COLUMNS {
            let across = (column as f32 + 0.5) / COLUMNS as f32;
            let around = across * 2.0 * PI;
            let from = ScnVector3 {
                x: around.cos() * up.cos(),
                y: up.sin(),
                z: around.sin() * up.cos(),
            };
            let share = up.cos();
            whole += share;
            let found = texture.sample(across, down);
            for (part, color) in found.iter().take(3).enumerate() {
                light.middle[part] += color * share;
                light.slopes[part] = vector3_add(light.slopes[part], vector3_scale(from, 2.0 * color * share));
            }
        }
    }
    LightAround {
        middle: light.middle.map(|part| part / whole),
        slopes: light.slopes.map(|slope| vector3_scale(slope, 1.0 / whole)),
    }
}

/// The light of surroundings on a surface that faces `normal`.
pub(super) fn light_towards(middle: [f32; 3], slopes: &[ScnVector3; 3], normal: ScnVector3) -> [f32; 3] {
    [0, 1, 2].map(|part| (middle[part] + vector3_dot(slopes[part], normal)).max(0.0))
}

// ----- For the processor's drawing -----

/// What a surface is made of where it is looked at.
pub(super) struct Polish {
    pub(super) is_metallic: bool,
    pub(super) metalness: f32,
    pub(super) roughness: f32,
    pub(super) color: [f32; 3],
}

/// How much of the surroundings a surface mirrors when it is rough, measured on Apple's.
pub(super) fn mirrored_share(roughness: f32) -> f32 {
    1.0 / (1.0 + 5.3 * roughness.powi(4))
}

/// The light a mirror adds. `to_eye` and `normal` are one long.
pub(super) fn seen_in(mirror: &Mirror, normal: ScnVector3, to_eye: ScnVector3, polish: &Polish) -> [f32; 3] {
    let facing = vector3_dot(normal, to_eye);
    let away = vector3_sub(vector3_scale(normal, 2.0 * facing), to_eye);
    let clear = if let Some([right, up]) = mirror.eye {
        let back = vector3_cross(right, up);
        let (x, y) = (vector3_dot(away, right), vector3_dot(away, up));
        let z = vector3_dot(away, back) + 1.0;
        let spread = 2.0 * (x * x + y * y + z * z).sqrt().max(f32::MIN_POSITIVE);
        mirror.texture.sample(0.5 + x / spread, 0.5 - y / spread)
    } else {
        let across = away.z.atan2(away.x) / (2.0 * PI);
        let down = 0.5 - away.y.clamp(-1.0, 1.0).asin() / PI;
        mirror.texture.sample(across.rem_euclid(1.0), down)
    };
    let rim = 1.0 - facing.clamp(0.0, 1.0);
    if !polish.is_metallic {
        let share = mirror.strength * if mirror.rim > 0.0 { rim.powf(mirror.rim) } else { 1.0 };
        return [0, 1, 2].map(|part| clear[part] * share);
    }
    let blurred = light_around(mirror)
        .middle
        .map(|part| part / mirror.strength.max(f32::MIN_POSITIVE));
    let rise = rim.powi(5);
    [0, 1, 2].map(|part| {
        let straight_on = PLAIN_SHARE + (polish.color[part] - PLAIN_SHARE) * polish.metalness;
        let share = straight_on + ((1.0 - polish.roughness).max(straight_on) - straight_on) * rise;
        let light = clear[part] + (blurred[part] - clear[part]) * polish.roughness;
        light * share * mirrored_share(polish.roughness) * mirror.strength
    })
}

// ----- Six pictures around a ball -----

/// The picture made from six sides, by the addresses of all and where they lie, while they live.
type Rounded = HashMap<([usize; 6], [u32; 4]), ([Weak<Bitmap>; 6], Arc<Bitmap>)>;

fn rounded(sides: &[SampledTexture; 6]) -> Arc<Bitmap> {
    static KNOWN: Mutex<Option<Rounded>> = Mutex::new(None);
    let addresses = [0, 1, 2, 3, 4, 5].map(|side| Arc::as_ptr(&sides[side].bitmap) as usize);
    let lies = [0, 5, 12, 13].map(|place| sides[1].transform.values[place].to_bits());
    let key = (addresses, lies);
    let all_live = |sources: &[Weak<Bitmap>; 6]| sources.iter().all(|source| source.strong_count() > 0);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if let Some((_, picture)) = known.get(&key).filter(|(sources, _)| all_live(sources)) {
        return picture.clone();
    }
    let picture = Arc::new(painted_around(sides));
    known.retain(|_, (sources, _)| all_live(sources));
    let sources = [0, 1, 2, 3, 4, 5].map(|side| Arc::downgrade(&sides[side].bitmap));
    known.insert(key, (sources, picture.clone()));
    picture
}

fn painted_around(sides: &[SampledTexture; 6]) -> Bitmap {
    let side = sides[0].width.min(sides[0].height).max(1);
    let rows = (2 * side).next_power_of_two().clamp(2, MOST_ROWS);
    let columns = 2 * rows;
    // Half a dot in from the edge, the next picture of a strip does not shine through.
    let edge = 0.5 / side as f32;
    let inside = |place: f32| place.clamp(edge, 1.0 - edge);
    let mut data = Vec::with_capacity(rows * columns * 4);
    for row in 0..rows {
        let up = (0.5 - (row as f32 + 0.5) / rows as f32) * PI;
        for column in 0..columns {
            let around = (column as f32 + 0.5) / columns as f32 * 2.0 * PI;
            let (which, across, down) = place_on_sides(around.cos() * up.cos(), up.sin(), around.sin() * up.cos());
            let [red, green, blue, alpha] = sides[which].sample(inside(across), inside(down));
            data.extend([red * alpha, green * alpha, blue * alpha, alpha].map(|part| (part * 255.0).round() as u8));
        }
    }
    Bitmap {
        width: columns,
        height: rows,
        bits_per_pixel: 32,
        bytes_per_row: columns * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    }
}

/// Which of the six pictures lies in a direction of the world, and where on it; the reverse of `skies::cube`.
fn place_on_sides(x: f32, y: f32, world_z: f32) -> (usize, f32, f32) {
    let z = -world_z;
    let (wide, high, deep) = (x.abs(), y.abs(), z.abs());
    let (which, right, below, far) = if wide >= high && wide >= deep {
        if x > 0.0 {
            (0, -z, -y, wide)
        } else {
            (1, z, -y, wide)
        }
    } else if high >= deep {
        if y > 0.0 {
            (2, x, z, high)
        } else {
            (3, x, -z, high)
        }
    } else if z > 0.0 {
        (4, x, -y, deep)
    } else {
        (5, -x, -y, deep)
    };
    let far = far.max(f32::MIN_POSITIVE);
    (which, (right / far + 1.0) / 2.0, (below / far + 1.0) / 2.0)
}
