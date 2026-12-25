//! Surfaces that show what is around them, as polished metal does.
//!
//! Used by `super::{chip, renderer, shading, surface_pictures}`. Uses `super::{material, math, skies,
//! texture}`, `crate::apple::graphics::drawing` and `crate::apple::shared::properties`.
//!
//! All forms of surroundings are turned into the one that covers a ball, so that the shaders need only one.
//!
//! Main parts, in order: `Mirror` with `mirror_of`, what the processor sees in it (`seen_in`), and the picture
//! around a ball made from six others.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, Mutex, Weak};

use super::material::intensity_of;
use super::math::{vector3_dot, vector3_scale, vector3_sub, ScnVector3};
use super::skies::{middle_color, six_sides, SixSides};
use super::texture::{SampledTexture, WRAP_REPEAT};
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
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
    /// Covers a ball.
    pub(super) texture: SampledTexture,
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

/// The surroundings a game gave `property`; `None` for a color or a flat picture. `material` tells how its
/// rim shows them, or is 0.
pub(super) fn mirror_of(property: Id, material: Id) -> Option<Mirror> {
    if property == 0 {
        return None;
    }
    let picture = match six_sides(property)? {
        SixSides::Round(picture) => picture,
        SixSides::Apart(pictures) => rounded(&pictures),
    };
    Some(Mirror {
        texture: SampledTexture {
            wrap_horizontal: WRAP_REPEAT,
            shrinks: true,
            ..SampledTexture::new(picture)
        },
        strength: intensity_of(property),
        rim: property_get(material, "fresnelExponent").map_or(0.0, |bits| f64::from_bits(bits) as f32),
    })
}

// ----- For the processor's drawing -----

/// What a surface is made of where it is looked at.
pub(super) struct Polish {
    pub(super) is_metallic: bool,
    pub(super) metalness: f32,
    pub(super) roughness: f32,
    pub(super) color: [f32; 3],
}

/// The light a mirror adds. `to_eye` and `normal` are one long.
pub(super) fn seen_in(mirror: &Mirror, normal: ScnVector3, to_eye: ScnVector3, polish: &Polish) -> [f32; 3] {
    let facing = vector3_dot(normal, to_eye);
    let away = vector3_sub(vector3_scale(normal, 2.0 * facing), to_eye);
    let across = away.z.atan2(away.x) / (2.0 * PI);
    let down = 0.5 - away.y.clamp(-1.0, 1.0).asin() / PI;
    let clear = mirror.texture.sample(across.rem_euclid(1.0), down);
    let rim = 1.0 - facing.clamp(0.0, 1.0);
    if !polish.is_metallic {
        let share = mirror.strength * if mirror.rim > 0.0 { rim.powf(mirror.rim) } else { 1.0 };
        return [0, 1, 2].map(|part| clear[part] * share);
    }
    let blurred = middle_color(&mirror.texture.bitmap);
    let rise = rim.powi(5);
    [0, 1, 2].map(|part| {
        let straight_on = PLAIN_SHARE + (polish.color[part] - PLAIN_SHARE) * polish.metalness;
        let share = straight_on + ((1.0 - polish.roughness).max(straight_on) - straight_on) * rise;
        let light = clear[part] + (blurred[part] - clear[part]) * polish.roughness;
        light * share * mirror.strength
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
