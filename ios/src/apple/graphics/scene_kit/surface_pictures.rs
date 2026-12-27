//! What a surface is like from spot to spot.
//!
//! Pictures say where it glows, shines, is metal, lies in a corner, lets something through or has bumps.
//!
//! Used by `super::{chip, material, renderer, shading}`. Uses `super::{material, math, mirrors, texture}`,
//! `crate::apple::shared::properties` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Part` and `SurfacePicture`, `Surface` with `surface_of`, `picture_for`, `Spot` with
//! `spot_of`, and the bumps (`sides_of` and `bumped`).

use super::light_space::is_linear;
use super::material::{number_of_gray, resolve_color_contents, resolve_property_contents, ResolvedMaterial};
use super::math::{
    matrix4_transform_point, vector3_add, vector3_dot, vector3_normalize, vector3_scale, vector3_sub, ScnVector3,
};
use super::mirrors::{mirror_of, Mirror};
use super::texture::SampledTexture;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// `SCNColorMask` for red, green, blue and alpha.
const COLOR_MASKS: [usize; 4] = [8, 4, 2, 1];
const ALL_COLORS: usize = 15;
/// `SCNTransparencyModeRGBZero`: black is solid and white is clear.
const DARK_IS_SOLID: usize = 1;
/// How much each color adds to how light something looks.
const LIGHTNESS: [f32; 4] = [0.2126, 0.7152, 0.0722, 0.0];
const ONLY_RED: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
const ONLY_ALPHA: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// How rough a new material is.
const NEW_ROUGHNESS: f32 = 0.2;
/// Triangles whose corners lie on one line of the picture have no sides.
const NO_SPREAD: f32 = 1e-12;

/// The parts of a surface that a picture can tell, in the order the chip's shaders know them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Multiply,
    Transparent,
    Specular,
    Emission,
    Metalness,
    Roughness,
    Occlusion,
    Bumps,
}
pub(super) const PARTS: usize = 8;

/// A picture that tells a part of a surface.
#[derive(Clone)]
pub struct SurfacePicture {
    pub(super) part: Part,
    pub(super) texture: SampledTexture,
    /// How much of its red, green, blue and alpha makes up a part that is a single number.
    pub(super) shares: [f32; 4],
    /// Whether the number is one less what the picture says.
    pub(super) reversed: bool,
    /// How high the bumps are.
    pub(super) height: f32,
}

impl SurfacePicture {
    fn number(&self, found: [f32; 4]) -> f32 {
        let sum: f32 = found.iter().zip(self.shares).map(|(color, share)| color * share).sum();
        if self.reversed {
            1.0 - sum
        } else {
            sum
        }
    }

    /// Whether something behind the surface can be seen because of this picture.
    pub(super) fn shows_through(&self) -> bool {
        self.part == Part::Transparent && (self.reversed || self.texture.shows_through())
    }
}

/// The parts of a material beside its own color. Where a part has a picture, its value here is only how
/// strong the picture is.
#[derive(Clone)]
pub struct Surface {
    /// Colors everything that comes out in the end.
    pub multiply: [f32; 3],
    pub specular: [f32; 3],
    pub emission: [f32; 3],
    /// Light that falls on it by itself, and whether the picture of the glow belongs to that instead.
    pub own_light: [f32; 3],
    pub own_light_has_picture: bool,
    pub metalness: f32,
    pub roughness: f32,
    /// How much light from all around reaches the surface.
    pub occlusion: f32,
    /// How solid the material's `transparent` part makes it.
    pub solidity: f32,
    /// Per-channel solidity when `SCNTransparencyModeRGBZero` uses a colored `transparent` value.
    pub solidity_rgb: Option<[f32; 3]>,
    pub pictures: Vec<SurfacePicture>,
    pub mirror: Option<Mirror>,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            multiply: [1.0; 3],
            specular: [0.0; 3],
            emission: [0.0; 3],
            own_light: [0.0; 3],
            own_light_has_picture: false,
            metalness: 0.0,
            roughness: NEW_ROUGHNESS,
            occlusion: 1.0,
            solidity: 1.0,
            solidity_rgb: None,
            pictures: Vec::new(),
            mirror: None,
        }
    }
}

impl Surface {
    pub(super) fn has(&self, part: Part) -> bool {
        self.pictures.iter().any(|picture| picture.part == part)
    }
}

/// What a game gave the parts of `material`.
pub(super) fn surface_of(material: Id) -> Surface {
    let mode = runtime::send(material, "transparencyMode", &[]);
    let mut pictures = Vec::new();
    let mut color_of = |key: &'static str, part: Part, first: [f32; 3]| {
        let property = property_get(material, key).unwrap_or(0) as Id;
        if property == 0 {
            return [first[0], first[1], first[2], 1.0];
        }
        let first_color = [first[0], first[1], first[2], 1.0];
        let (color, texture) = match part {
            Part::Multiply | Part::Specular | Part::Emission => resolve_color_contents(property, first_color),
            _ => resolve_property_contents(property, first_color),
        };
        let Some(texture) = texture else {
            return color;
        };
        // Only two sets of spots are known, and a picture laid out by others would be all wrong.
        if runtime::send(property, "mappingChannel", &[]) as isize > 1 {
            return [first[0], first[1], first[2], 1.0];
        }
        pictures.push(SurfacePicture {
            part,
            texture,
            shares: match part {
                Part::Transparent if mode == DARK_IS_SOLID => LIGHTNESS,
                Part::Transparent => ONLY_ALPHA,
                _ => shares_in(runtime::send(property, "textureComponents", &[])),
            },
            reversed: part == Part::Transparent && mode == DARK_IS_SOLID,
            height: color[0],
        });
        color
    };
    let rgb = |[red, green, blue, _]: [f32; 4]| [red, green, blue];
    let multiply = rgb(color_of("scnMatMultiply", Part::Multiply, [1.0; 3]));
    let transparent = color_of("scnMatTransparent", Part::Transparent, [1.0; 3]);
    let specular = rgb(color_of("scnMatSpecular", Part::Specular, [0.0; 3]));
    let metalness = color_of("scnMatMetalness", Part::Metalness, [0.0; 3])[0];
    let roughness = number_of_gray(color_of("scnMatRoughness", Part::Roughness, [NEW_ROUGHNESS; 3])[0]);
    let corners = color_of("scnMatAmbientOcclusion", Part::Occlusion, [1.0; 3])[0];
    color_of("scnMatNormal", Part::Bumps, [1.0; 3]);
    // In old games light that falls on the surface by itself stands in for the glow once it is set; in newer ones
    // both are there. Only one of them can have a picture.
    let own = property_get(material, "scnMatSelfIllumination").unwrap_or(0) as Id;
    let (own_plain, own_picture) = resolve_color_contents(own, [0.0; 4]);
    let own_light = rgb(own_plain);
    let has_own_light = own_light != [0.0; 3];
    let emission = match has_own_light {
        true if !is_linear() || own_picture.is_some() => [0.0; 3],
        _ => rgb(color_of("scnMatEmission", Part::Emission, [0.0; 3])),
    };
    let own_light_has_picture = has_own_light && own_picture.is_some();
    if own_light_has_picture {
        color_of("scnMatSelfIllumination", Part::Emission, [0.0; 3]);
    }
    // A plain color for the corners changes nothing on Apple's system.
    let is_clear_by_picture = pictures.iter().any(|picture| picture.part == Part::Transparent);
    let has_corners = pictures.iter().any(|picture| picture.part == Part::Occlusion);
    let solidity_rgb = if mode == DARK_IS_SOLID && !is_clear_by_picture {
        let channels = [
            (1.0 - transparent[0]).clamp(0.0, 1.0),
            (1.0 - transparent[1]).clamp(0.0, 1.0),
            (1.0 - transparent[2]).clamp(0.0, 1.0),
        ];
        ((channels[0] - channels[1]).abs() > 1e-4 || (channels[1] - channels[2]).abs() > 1e-4).then_some(channels)
    } else {
        None
    };
    Surface {
        multiply,
        specular,
        emission,
        own_light,
        own_light_has_picture,
        metalness: metalness.clamp(0.0, 1.0),
        roughness: usable_roughness(roughness),
        occlusion: if has_corners { corners.clamp(0.0, 1.0) } else { 1.0 },
        solidity: match mode {
            DARK_IS_SOLID if is_clear_by_picture || solidity_rgb.is_some() => 1.0,
            DARK_IS_SOLID => 1.0 - lightness_of(transparent),
            _ => transparent[3],
        },
        solidity_rgb,
        pictures,
        mirror: mirror_of(property_get(material, "scnMatReflective").unwrap_or(0) as Id, material),
    }
}

fn lightness_of(color: [f32; 4]) -> f32 {
    let shares = color.iter().zip(LIGHTNESS);
    shares.map(|(part, share)| part * share).sum::<f32>().clamp(0.0, 1.0)
}

/// The first of the colors a game picked for a number; red when it picked them all.
fn shares_in(mask: usize) -> [f32; 4] {
    if mask == ALL_COLORS {
        return ONLY_RED;
    }
    let picked = COLOR_MASKS.iter().position(|color| mask & color != 0).unwrap_or(0);
    let mut shares = [0.0; 4];
    shares[picked] = 1.0;
    shares
}

// ----- One spot, for the processor's drawing -----

/// What a surface is like at one spot.
pub(super) struct Spot {
    pub(super) multiply: [f32; 3],
    pub(super) specular: [f32; 3],
    pub(super) emission: [f32; 3],
    pub(super) own_light: [f32; 3],
    pub(super) metalness: f32,
    pub(super) roughness: f32,
    pub(super) occlusion: f32,
    pub(super) solidity: f32,
}

pub(super) fn spot_of(material: &ResolvedMaterial, spots: [f32; 4]) -> Spot {
    let surface = &material.surface;
    let mut spot = Spot {
        multiply: surface.multiply,
        specular: surface.specular,
        emission: surface.emission,
        own_light: surface.own_light,
        metalness: surface.metalness,
        roughness: surface.roughness,
        occlusion: surface.occlusion,
        solidity: surface.solidity,
    };
    let dye = |color: &mut [f32; 3], found: [f32; 4]| {
        for (part, share) in color.iter_mut().zip(found) {
            *part *= share;
        }
    };
    for picture in &surface.pictures {
        let found = match picture.part {
            Part::Bumps => continue,
            _ => picture.texture.sample_on(spots),
        };
        match picture.part {
            Part::Multiply => dye(&mut spot.multiply, found),
            Part::Specular => dye(&mut spot.specular, found),
            Part::Emission if surface.own_light_has_picture => dye(&mut spot.own_light, found),
            Part::Emission => dye(&mut spot.emission, found),
            Part::Transparent => spot.solidity *= picture.number(found),
            Part::Metalness => spot.metalness *= picture.number(found),
            Part::Roughness => spot.roughness = usable_roughness(spot.roughness * picture.number(found)),
            Part::Occlusion => spot.occlusion *= picture.number(found),
            Part::Bumps => {}
        }
    }
    spot
}

// ----- Bumps -----

/// Which ways the picture of a material's bumps runs across and down over a triangle in the world.
pub(super) fn sides_of(
    material: &ResolvedMaterial,
    places: [ScnVector3; 3],
    spots: [[f32; 4]; 3],
) -> Option<[ScnVector3; 2]> {
    let bumps = material
        .surface
        .pictures
        .iter()
        .find(|picture| picture.part == Part::Bumps)?;
    let [first, second, third] = spots.map(|corner| {
        let [x, y] = bumps.texture.spot_in(corner);
        matrix4_transform_point(bumps.texture.transform, ScnVector3 { x, y, z: 0.0 })
    });
    let (one, other) = (vector3_sub(places[1], places[0]), vector3_sub(places[2], places[0]));
    let (one_spot, other_spot) = (vector3_sub(second, first), vector3_sub(third, first));
    let spread = one_spot.x * other_spot.y - other_spot.x * one_spot.y;
    if spread.abs() < NO_SPREAD {
        return None;
    }
    let mixed = |of_one: f32, of_other: f32| {
        vector3_normalize(vector3_add(
            vector3_scale(one, of_one / spread),
            vector3_scale(other, of_other / spread),
        ))
    };
    Some([mixed(other_spot.y, -one_spot.y), mixed(-other_spot.x, one_spot.x)])
}

/// `normal` leaned the way the picture of the bumps says for this spot. Its green points up the picture.
pub(super) fn bumped(
    material: &ResolvedMaterial,
    normal: ScnVector3,
    spots: [f32; 4],
    sides: Option<[ScnVector3; 2]>,
) -> ScnVector3 {
    let bumps = material
        .surface
        .pictures
        .iter()
        .find(|picture| picture.part == Part::Bumps);
    let (Some(bumps), Some([right, below])) = (bumps, sides) else {
        return normal;
    };
    let [red, green, blue, _] = bumps.texture.sample_on(spots);
    let flat =
        |side: ScnVector3| vector3_normalize(vector3_sub(side, vector3_scale(normal, vector3_dot(side, normal))));
    let leaned = vector3_add(
        vector3_add(
            vector3_scale(flat(right), (red * 2.0 - 1.0) * bumps.height),
            vector3_scale(flat(below), (1.0 - green * 2.0) * bumps.height),
        ),
        vector3_scale(normal, blue * 2.0 - 1.0),
    );
    vector3_normalize(leaned)
}

/// A perfect mirror stays one; any other surface is rough enough for its glints to be seen.
fn usable_roughness(roughness: f32) -> f32 {
    if roughness <= 0.0 {
        0.0
    } else {
        roughness.clamp(0.05, 1.0)
    }
}
