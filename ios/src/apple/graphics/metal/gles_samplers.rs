//! Samplers on OpenGL: the sampler objects behind each way a shader looks at a texture.
//!
//! Metal lets one sampler serve every texture, and lets shaders write samplers of their own.
//! OpenGL is stricter: depth, whole-number and full-float textures must not be smoothed, and a
//! sampler either compares depths or reads them. So each sampler is made once per way it is used.
//!
//! Used by `gles_backend.rs` (keeping the game's samplers), `gles_draw.rs` and `gles_compute.rs`
//! (binding). Uses `backend::SamplerSpec`, `gles_symbols` and `metal_shaders::SamplerChoice`.
//!
//! Main parts, in order: `Samplers` and its keys, `PixelFlag`, where a program wants a sampler's
//! levels, `bind_texture`, making a GL sampler, and reading the settings of a sampler written in a
//! shader.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::backend::SamplerSpec;
use super::constants::{
    COMPARE_ALWAYS, COMPARE_EQUAL, COMPARE_GREATER, COMPARE_GREATER_EQUAL, COMPARE_LESS, COMPARE_LESS_EQUAL,
    COMPARE_NEVER, COMPARE_NOT_EQUAL, SAMPLER_ADDRESS_CLAMP_TO_BORDER, SAMPLER_ADDRESS_CLAMP_TO_EDGE,
    SAMPLER_ADDRESS_CLAMP_TO_ZERO, SAMPLER_ADDRESS_MIRROR_CLAMP_TO_EDGE, SAMPLER_ADDRESS_MIRROR_REPEAT,
    SAMPLER_ADDRESS_REPEAT, SAMPLER_BORDER_OPAQUE_BLACK, SAMPLER_BORDER_OPAQUE_WHITE, SAMPLER_FILTER_LINEAR,
    SAMPLER_MIP_LINEAR, SAMPLER_MIP_NEAREST,
};
use super::gles_backend::{BoundTextureInfo, GlesState};
use super::gles_shaders::uniform_location;
use super::gles_symbols::{
    glDeleteSamplers, glGenSamplers, glSamplerParameterf, glSamplerParameterfv, glSamplerParameteri, glUniform2f,
    gl_compare_func, GL_CLAMP_TO_EDGE, GL_COMPARE_REF_TO_TEXTURE, GL_LINEAR, GL_LINEAR_MIPMAP_LINEAR,
    GL_LINEAR_MIPMAP_NEAREST, GL_MIRRORED_REPEAT, GL_NEAREST, GL_NEAREST_MIPMAP_LINEAR, GL_NEAREST_MIPMAP_NEAREST,
    GL_REPEAT, GL_TEXTURE_COMPARE_FUNC, GL_TEXTURE_COMPARE_MODE, GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MAX_LOD,
    GL_TEXTURE_MIN_FILTER, GL_TEXTURE_MIN_LOD, GL_TEXTURE_MULTISAMPLE, GL_TEXTURE_MULTISAMPLE_ARRAY,
    GL_TEXTURE_WRAP_DEPTH, GL_TEXTURE_WRAP_HORIZONTAL, GL_TEXTURE_WRAP_VERTICAL,
};
use super::gles_values::float_from_half;
use super::gles_views::refresh;
use crate::apple::graphics::metal_shaders::{stage_prefix, SamplerChoice, ShaderStage, LEVEL_BOUNDS};
use crate::apple::graphics::opengl;

const GL_CLAMP_TO_BORDER: i32 = 0x812D;
const GL_MIRROR_CLAMP_TO_EDGE: i32 = 0x8743;
const GL_TEXTURE_BORDER_COLOR: u32 = 0x1004;
const GL_TEXTURE_MAX_ANISOTROPY: u32 = 0x84FE;
const GL_MAX_TEXTURE_MAX_ANISOTROPY: u32 = 0x84FF;
/// OpenGL's own starting limits for levels, far beyond any texture's.
const FARTHEST_LEVEL: f32 = 1000.0;

/// Where a sampler's settings come from.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    /// A sampler the game made, by its handle.
    Given(u64),
    /// One written in a shader, by its packed settings.
    Written(u64),
    /// None: the shader reads single pixels.
    SinglePixels,
}

/// How the texture may be looked at.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Look {
    AsAsked,
    /// Without smoothing, for textures OpenGL cannot smooth.
    Unsmoothed,
    ComparingDepths,
}

/// A program's uniform that says whether a sampler counts pixels, and what it was last told. A
/// program starts with 0 there, so one only looked at with ordinary samplers is never written.
pub(super) struct PixelFlag {
    location: i32,
    /// Shared by every texture of the program that names the same sampler.
    told: Arc<AtomicBool>,
}

impl PixelFlag {
    /// The flag at a location, none when the program has no such uniform.
    pub(super) fn of(location: i32, others: &[BoundTextureInfo]) -> Option<Self> {
        if location < 0 {
            return None;
        }
        let same = others.iter().filter_map(|other| other.pixels.as_ref());
        let told = same
            .filter(|flag| flag.location == location)
            .map(|flag| flag.told.clone())
            .next()
            .unwrap_or_default();
        Some(Self { location, told })
    }
}

/// What the graphics chip offers beyond plain OpenGL ES 3.0.
#[derive(Clone, Copy)]
struct Abilities {
    border: bool,
    mirror_clamp: bool,
    most_anisotropy: f32,
}

/// Every sampler the game made, and the GL objects made from them so far.
#[derive(Default)]
pub(super) struct Samplers {
    given: HashMap<u64, SamplerSpec>,
    made: HashMap<(Source, Look), u32>,
    abilities: Option<Abilities>,
}

impl Samplers {
    pub(super) fn add(&mut self, handle: u64, spec: SamplerSpec) {
        self.given.insert(handle, spec);
    }

    /// Forgets a sampler; Metal's context must be current.
    pub(super) fn remove(&mut self, handle: u64) {
        self.given.remove(&handle);
        self.made.retain(|(source, _), name| {
            let gone = *source == Source::Given(handle);
            if gone {
                unsafe { glDeleteSamplers(1, name) };
            }
            !gone
        });
    }

    /// The lowest and highest level a sampler the game made allows.
    fn level_bounds(&self, handle: u64) -> (f32, f32) {
        let bounds = self
            .given
            .get(&handle)
            .map(|spec| (spec.lod_min_clamp, spec.lod_max_clamp));
        bounds.map_or((0.0, FARTHEST_LEVEL), |(lowest, highest)| {
            (level_limit(lowest), level_limit(highest))
        })
    }

    /// Whether a sampler the game made takes its coordinates in pixels.
    fn counts_pixels(&self, handle: u64) -> bool {
        self.given.get(&handle).is_some_and(|spec| !spec.normalized_coordinates)
    }

    fn object(&mut self, source: Source, look: Look, version: (i32, i32)) -> u32 {
        if let Some(&name) = self.made.get(&(source, look)) {
            return name;
        }
        let spec = match source {
            Source::Given(handle) => match self.given.get(&handle) {
                Some(spec) => spec.clone(),
                None => return 0,
            },
            Source::Written(packed) => written_settings(packed),
            Source::SinglePixels => SamplerSpec {
                mip_filter: SAMPLER_MIP_NEAREST,
                ..SamplerSpec::default()
            },
        };
        let abilities = *self.abilities.get_or_insert_with(|| find_abilities(version));
        let name = make_sampler(&spec, look, abilities);
        self.made.insert((source, look), name);
        name
    }
}

/// Where a program wants to know the levels its bound samplers allow: each sampler's number and place.
pub(super) fn level_bound_places(program: u32, stage: ShaderStage, source: &str) -> Vec<(u32, i32)> {
    let start = format!("{}{LEVEL_BOUNDS}", stage_prefix(stage));
    let after = source.split(&start).skip(1);
    let slots: BTreeSet<u32> = after
        .filter_map(|rest| rest.split(|letter: char| !letter.is_ascii_digit()).next()?.parse().ok())
        .collect();
    slots
        .into_iter()
        .map(|slot| (slot, uniform_location(program, &format!("{start}{slot}"))))
        .filter(|&(_, location)| location >= 0)
        .collect()
}

/// Binds the texture a shader names, with the sampler it is looked at with, to its unit.
///
/// The program must be in use, since the shader may also want to know the number of levels.
pub(super) fn bind_texture(
    state: &mut GlesState,
    item: &BoundTextureInfo,
    textures: &HashMap<usize, (u64, usize)>,
    samplers: &HashMap<usize, u64>,
) {
    if let Some((handle, _)) = textures.get(&item.metal_index) {
        refresh(state, *handle);
    }
    let texture = textures
        .get(&item.metal_index)
        .and_then(|(handle, _)| state.textures.get(handle));
    let (name, target, smoothable, count) = match texture {
        Some(texture) => {
            // A texture with several samples per pixel has one level; the shader asks it for its samples.
            let count = match texture.target {
                GL_TEXTURE_MULTISAMPLE | GL_TEXTURE_MULTISAMPLE_ARRAY => texture.spec.sample_count as i32,
                _ => texture.levels,
            };
            (texture.gl_name, texture.target, texture.smoothable, count)
        }
        None => (0, item.default_target, true, 1),
    };
    let source = match item.sampler {
        SamplerChoice::Slot(slot) => samplers
            .get(&(slot as usize))
            .or_else(|| samplers.get(&0))
            .map(|&handle| Source::Given(handle)),
        SamplerChoice::Fixed(packed) => Some(Source::Written(packed)),
        SamplerChoice::Unsampled => Some(Source::SinglePixels),
    };
    let look = match (item.compares, smoothable) {
        (true, _) => Look::ComparingDepths,
        (false, true) => Look::AsAsked,
        (false, false) => Look::Unsmoothed,
    };
    let version = (state.gles_major, state.gles_minor);
    let sampler = source.map_or(0, |source| state.samplers.object(source, look, version));
    unsafe {
        opengl::glActiveTexture(opengl::TEXTURE0 + item.texture_unit);
        opengl::glBindTexture(target, name);
        opengl::glBindSampler(item.texture_unit, sampler);
        if item.levels_location >= 0 {
            opengl::glUniform1i(item.levels_location, count);
        }
        for &(slot, location) in &item.level_bounds {
            let given = samplers.get(&(slot as usize)).or_else(|| samplers.get(&0));
            let (lowest, highest) = given.map_or((0.0, FARTHEST_LEVEL), |&handle| state.samplers.level_bounds(handle));
            glUniform2f(location, lowest, highest);
        }
        if let Some(flag) = &item.pixels {
            let pixels = matches!(source, Some(Source::Given(handle)) if state.samplers.counts_pixels(handle));
            // The program keeps what it was last told, so most draws tell it nothing.
            if flag.told.swap(pixels, Ordering::Relaxed) != pixels {
                opengl::glUniform1f(flag.location, f32::from(u8::from(pixels)));
            }
        }
    }
}

fn find_abilities(version: (i32, i32)) -> Abilities {
    let has = opengl::system_has_extension;
    let mut most_anisotropy = 1;
    if has("GL_EXT_texture_filter_anisotropic") {
        unsafe { opengl::glGetIntegerv(GL_MAX_TEXTURE_MAX_ANISOTROPY, &mut most_anisotropy) };
    }
    Abilities {
        border: version >= (3, 2) || has("GL_EXT_texture_border_clamp") || has("GL_OES_texture_border_clamp"),
        mirror_clamp: has("GL_EXT_texture_mirror_clamp_to_edge"),
        most_anisotropy: most_anisotropy as f32,
    }
}

fn make_sampler(spec: &SamplerSpec, look: Look, abilities: Abilities) -> u32 {
    let smooth = look != Look::Unsmoothed;
    let min_smooth = smooth && spec.min_filter == SAMPLER_FILTER_LINEAR;
    let mag_smooth = smooth && spec.mag_filter == SAMPLER_FILTER_LINEAR;
    let min_filter = match (min_smooth, spec.mip_filter) {
        (true, SAMPLER_MIP_LINEAR) => GL_LINEAR_MIPMAP_LINEAR,
        (true, SAMPLER_MIP_NEAREST) => GL_LINEAR_MIPMAP_NEAREST,
        (true, _) => GL_LINEAR,
        (false, SAMPLER_MIP_LINEAR) if smooth => GL_NEAREST_MIPMAP_LINEAR,
        (false, SAMPLER_MIP_LINEAR | SAMPLER_MIP_NEAREST) => GL_NEAREST_MIPMAP_NEAREST,
        (false, _) => GL_NEAREST,
    };
    let mag_filter = if mag_smooth { GL_LINEAR } else { GL_NEAREST };
    let mut name = 0;
    unsafe {
        glGenSamplers(1, &mut name);
        glSamplerParameteri(name, GL_TEXTURE_MIN_FILTER, min_filter);
        glSamplerParameteri(name, GL_TEXTURE_MAG_FILTER, mag_filter);
        for (side, mode) in [
            (GL_TEXTURE_WRAP_HORIZONTAL, spec.address_s),
            (GL_TEXTURE_WRAP_VERTICAL, spec.address_t),
            (GL_TEXTURE_WRAP_DEPTH, spec.address_r),
        ] {
            glSamplerParameteri(name, side, address_mode(mode, abilities));
        }
        if abilities.border {
            glSamplerParameterfv(name, GL_TEXTURE_BORDER_COLOR, border_color(spec).as_ptr());
        }
        glSamplerParameterf(name, GL_TEXTURE_MIN_LOD, level_limit(spec.lod_min_clamp));
        glSamplerParameterf(name, GL_TEXTURE_MAX_LOD, level_limit(spec.lod_max_clamp));
        let anisotropy = (spec.max_anisotropy as f32).min(abilities.most_anisotropy);
        if anisotropy > 1.0 && smooth {
            glSamplerParameterf(name, GL_TEXTURE_MAX_ANISOTROPY, anisotropy);
        }
        if look == Look::ComparingDepths {
            glSamplerParameteri(name, GL_TEXTURE_COMPARE_MODE, GL_COMPARE_REF_TO_TEXTURE);
            let comparison = gl_compare_func(spec.compare_function) as i32;
            glSamplerParameteri(name, GL_TEXTURE_COMPARE_FUNC, comparison);
        }
    }
    name
}

/// A level limit OpenGL accepts: "no limit" is infinite in Metal, which OpenGL leaves undefined.
fn level_limit(level: f32) -> f32 {
    level.clamp(-FARTHEST_LEVEL, FARTHEST_LEVEL)
}

fn address_mode(mode: usize, abilities: Abilities) -> i32 {
    match mode {
        SAMPLER_ADDRESS_REPEAT => GL_REPEAT,
        SAMPLER_ADDRESS_MIRROR_REPEAT => GL_MIRRORED_REPEAT,
        SAMPLER_ADDRESS_MIRROR_CLAMP_TO_EDGE if abilities.mirror_clamp => GL_MIRROR_CLAMP_TO_EDGE,
        SAMPLER_ADDRESS_CLAMP_TO_ZERO | SAMPLER_ADDRESS_CLAMP_TO_BORDER if abilities.border => GL_CLAMP_TO_BORDER,
        _ => GL_CLAMP_TO_EDGE,
    }
}

/// The color outside the texture; clamping to zero ignores the color the game chose.
fn border_color(spec: &SamplerSpec) -> [f32; 4] {
    let sides = [spec.address_s, spec.address_t, spec.address_r];
    if !sides.contains(&SAMPLER_ADDRESS_CLAMP_TO_BORDER) {
        return [0.0; 4];
    }
    match spec.border_color {
        SAMPLER_BORDER_OPAQUE_BLACK => [0.0, 0.0, 0.0, 1.0],
        SAMPLER_BORDER_OPAQUE_WHITE => [1.0; 4],
        _ => [0.0; 4],
    }
}

/// The lowest and highest level a sampler written in a shader allows.
pub(crate) fn written_level_bounds(packed: u64) -> (f32, f32) {
    let spec = written_settings(packed);
    (spec.lod_min_clamp, spec.lod_max_clamp)
}

/// Reads the settings Apple's shader compiler packs into one number.
pub(super) fn written_settings(packed: u64) -> SamplerSpec {
    let bits = |from: u32, count: u32| ((packed >> from) & ((1 << count) - 1)) as usize;
    let address = |from: u32| match bits(from, 3) {
        0 => SAMPLER_ADDRESS_CLAMP_TO_ZERO,
        2 => SAMPLER_ADDRESS_REPEAT,
        3 => SAMPLER_ADDRESS_MIRROR_REPEAT,
        _ => SAMPLER_ADDRESS_CLAMP_TO_EDGE,
    };
    SamplerSpec {
        address_s: address(0),
        address_t: address(3),
        address_r: address(6),
        mag_filter: bits(9, 2),
        min_filter: bits(11, 2),
        mip_filter: bits(13, 2),
        compare_function: match bits(16, 4) {
            1 => COMPARE_LESS,
            2 => COMPARE_LESS_EQUAL,
            3 => COMPARE_GREATER,
            4 => COMPARE_GREATER_EQUAL,
            5 => COMPARE_EQUAL,
            6 => COMPARE_NOT_EQUAL,
            7 => COMPARE_ALWAYS,
            _ => COMPARE_NEVER,
        },
        max_anisotropy: bits(20, 4) + 1,
        lod_min_clamp: float_from_half(bits(24, 16) as u16),
        lod_max_clamp: float_from_half(bits(40, 16) as u16),
        ..SamplerSpec::default()
    }
}
