//! Views of textures: a texture that shows some levels and slices of another one, often as another format.
//!
//! Where the chip can share storage between two textures, a view is just one more texture. Where
//! it cannot, a view gets storage of its own, a mirror: it is brought up to date before it is
//! read, and what is written to it is copied back.
//!
//! Used by `super::gles_backend` to make views, and by it and `super::{gles_blit, gles_compute,
//! gles_draw, gles_samplers}` around every use of a texture. Uses `super::{backend, constants,
//! gles_backend, gles_state, gles_textures}` and `opengl`.
//!
//! Main parts, in order: `ViewPlace`, `Views` and `Mirror`, `make_view`, `refresh`, `written`, and
//! the copying between a mirror and what it shows.

use std::collections::HashMap;

use super::backend::{TextureSpec, OWN_CHANNELS};
use super::constants::pixel_format_info;
use super::gles_backend::{GlesState, GlesTexture};
use super::gles_compute::{GL_FRAMEBUFFER_BARRIER_BIT, GL_TEXTURE_FETCH_BARRIER_BIT, GL_TEXTURE_UPDATE_BARRIER_BIT};
use super::gles_framebuffers::delete_texture;
use super::gles_joined_depth::{is_joined, joined_spec};
use super::gles_state::extension_function;
use super::gles_symbols::{
    texture_target_for, GL_TEXTURE_CUBE_MAP, GL_TEXTURE_CUBE_MAP_ARRAY, GL_TEXTURE_MULTISAMPLE,
    GL_TEXTURE_MULTISAMPLE_ARRAY, GL_TEXTURE_TWO_DIMENSIONAL_ARRAY,
};
use super::gles_textures::{allocate_gl_texture, describe_texture, set_first_look, stored_format_for};
use super::MetalRegion;
use crate::apple::graphics::opengl::{self, Enum};

const CUBE_FACES: usize = 6;
/// How deep views of views are followed.
const DEEPEST: usize = 8;

type TextureView = unsafe extern "C" fn(u32, Enum, u32, Enum, u32, u32, u32, u32);

/// Which part of a texture a view shows.
#[derive(Clone, Copy, Debug)]
pub(super) struct ViewPlace {
    pub(super) parent: u64,
    pub(super) level: usize,
    pub(super) slice: usize,
}

/// A view with storage of its own.
struct Mirror {
    place: ViewPlace,
    spec: TextureSpec,
    /// The count of changes its parent had when the two were last alike.
    seen: u64,
}

/// A view that shares its storage with the texture it shows.
struct Shared {
    place: ViewPlace,
    spec: TextureSpec,
}

/// The views that are mirrors, and how often each texture changed since there are any.
#[derive(Default)]
pub(super) struct Views {
    mirrors: HashMap<u64, Mirror>,
    changes: HashMap<u64, u64>,
    /// The views that share their storage, and the texture they show.
    shared: HashMap<u64, Shared>,
}

impl Views {
    pub(super) fn forget(&mut self, handle: u64) {
        self.mirrors.remove(&handle);
        self.shared.remove(&handle);
        self.changes.remove(&handle);
        if self.mirrors.is_empty() {
            self.changes.clear();
        }
    }

    /// The texture that owns the storage `handle` shows.
    pub(super) fn owner(&self, handle: u64) -> u64 {
        self.owner_place(handle, 0, 0).0
    }

    /// Translates `(handle, level, slice)` through any shared texture views to the owning storage.
    pub(super) fn owner_place(&self, handle: u64, mut level: usize, mut slice: usize) -> (u64, usize, usize) {
        let mut owner = handle;
        let mut steps = 0;
        while let Some(view) = self.shared.get(&owner) {
            level = level.saturating_add(view.place.level);
            slice = slice.saturating_add(view.place.slice);
            owner = view.place.parent;
            steps += 1;
            if steps >= DEEPEST {
                break;
            }
        }
        (owner, level, slice)
    }

    /// Whether the storage `owner` has is a mirror, or some mirror repeats it.
    pub(super) fn has_mirror(&self, owner: u64) -> bool {
        let repeats = |handle: &u64| *handle == owner || self.mirrored(*handle) == Some(owner);
        self.mirrors.keys().any(repeats)
    }

    /// The owner of the storage that a mirror repeats.
    fn mirrored(&self, handle: u64) -> Option<u64> {
        let mirror = self.mirrors.get(&handle)?;
        Some(self.owner(mirror.place.parent))
    }

    fn changes_of(&self, handle: u64) -> u64 {
        self.changes.get(&handle).copied().unwrap_or(0)
    }
}

/// How many layers OpenGL counts in a view.
pub(super) fn layers(spec: &TextureSpec, target: Enum) -> usize {
    match target {
        GL_TEXTURE_CUBE_MAP => CUBE_FACES,
        GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_MULTISAMPLE_ARRAY => spec.array_length.max(1),
        GL_TEXTURE_CUBE_MAP_ARRAY => spec.array_length.max(1) * CUBE_FACES,
        _ => 1,
    }
}

/// Makes a texture that shows a part of another; `spec` describes the view itself.
///
/// The answer also says whether it is a mirror. It is `None` when the chip can neither share storage nor copy between textures.
pub(super) fn make_view(state: &mut GlesState, spec: &TextureSpec, place: ViewPlace) -> Option<(GlesTexture, bool)> {
    let shown = state.textures.get(&place.parent)?;
    let (parent, parent_target) = (shown.gl_name, shown.target);
    // Seen in the other order of red and blue than the parent's, the view swaps them as it looks.
    let mut spec = spec.clone();
    if pixel_format_info(spec.pixel_format).is_bgra != shown.bgra {
        let [red, _, blue, _] = OWN_CHANNELS;
        for channel in &mut spec.channels {
            if *channel == red {
                *channel = blue;
            } else if *channel == blue {
                *channel = red;
            }
        }
    }
    // Depth that was given room for a stencil can only be shared as what it is now.
    let asked = spec.clone();
    if is_joined(shown) && !pixel_format_info(spec.pixel_format).is_stencil {
        spec = joined_spec(&spec);
    }
    let described = |gl_name, target, spec: &TextureSpec| GlesTexture {
        spec: asked.clone(),
        ..describe_texture(gl_name, target, spec)
    };
    let spec = &spec;
    let version = (state.gles_major, state.gles_minor);
    if let Some(address) = extension_function("glTextureView", "texture_view") {
        let share: TextureView = unsafe { std::mem::transmute(address) };
        let target = if matches!(parent_target, GL_TEXTURE_MULTISAMPLE | GL_TEXTURE_MULTISAMPLE_ARRAY) {
            parent_target
        } else {
            texture_target_for(spec.texture_type)
        };
        let format = pixel_format_info(spec.pixel_format);
        let mut gl_name = 0;
        let shared = unsafe {
            while opengl::glGetError() != 0 {}
            opengl::glGenTextures(1, &mut gl_name);
            share(
                gl_name,
                target,
                parent,
                stored_format_for(spec, &format),
                place.level as u32,
                spec.mipmap_level_count.max(1) as u32,
                place.slice as u32,
                layers(spec, target) as u32,
            );
            opengl::glGetError() == 0
        };
        if shared {
            set_first_look(gl_name, target, spec);
            return Some((described(gl_name, target, spec), false));
        }
        unsafe { super::gles_symbols::glDeleteTextures(1, &gl_name) };
    }
    state.draw_abilities.copy_image?;
    let (gl_name, target) = allocate_gl_texture(spec, version);
    Some((described(gl_name, target, spec), true))
}

/// Remembers a new view that got storage of its own, and fills it.
pub(super) fn add_mirror(state: &mut GlesState, handle: u64, spec: &TextureSpec, place: ViewPlace) {
    let mirror = Mirror {
        place,
        spec: spec.clone(),
        // No count is this high, so the first look copies everything.
        seen: u64::MAX,
    };
    state.views.mirrors.insert(handle, mirror);
}

/// Remembers a new view that shares the storage of what it shows.
pub(super) fn add_shared(state: &mut GlesState, handle: u64, spec: &TextureSpec, place: ViewPlace) {
    let spec = spec.clone();
    state.views.shared.insert(handle, Shared { place, spec });
}

/// Makes the views of a texture again, and theirs, after its storage was replaced.
pub(super) fn remake_shared(state: &mut GlesState, parent: u64) {
    let of_parent = state
        .views
        .shared
        .iter()
        .filter(|(_, view)| view.place.parent == parent);
    let views: Vec<_> = of_parent
        .map(|(handle, view)| (*handle, view.spec.clone(), view.place))
        .collect();
    for (handle, spec, place) in views {
        if let Some((texture, _)) = make_view(state, &spec, place) {
            if let Some(old) = state.textures.insert(handle, texture) {
                delete_texture(state, old.gl_name);
            }
            remake_shared(state, handle);
        }
    }
}

/// Brings a texture up to date before it is read, if it is a mirror.
pub(super) fn refresh(state: &mut GlesState, handle: u64) {
    refresh_within(state, handle, 0);
}

fn refresh_within(state: &mut GlesState, handle: u64, depth: usize) {
    let handle = state.views.owner(handle);
    let Some(parent) = state.views.mirrored(handle) else {
        return;
    };
    if depth < DEEPEST {
        refresh_within(state, parent, depth + 1);
    }
    let now = state.views.changes_of(parent);
    let Some(mirror) = state.views.mirrors.get_mut(&handle).filter(|mirror| mirror.seen != now) else {
        return;
    };
    mirror.seen = now;
    state.sync_writes(GL_FRAMEBUFFER_BARRIER_BIT | GL_TEXTURE_FETCH_BARRIER_BIT | GL_TEXTURE_UPDATE_BARRIER_BIT);
    copy(state, handle, false);
    *state.views.changes.entry(handle).or_default() += 1;
}

/// Notes that a texture was written, and passes that on to what it is a mirror of.
pub(super) fn written(state: &mut GlesState, handle: u64) {
    if state.views.mirrors.is_empty() {
        return;
    }
    let mut current = state.views.owner(handle);
    for _ in 0..DEEPEST {
        *state.views.changes.entry(current).or_default() += 1;
        let Some(parent) = state.views.mirrored(current) else {
            return;
        };
        // The parent may be behind on what this view does not show.
        refresh(state, parent);
        state.sync_writes(GL_FRAMEBUFFER_BARRIER_BIT | GL_TEXTURE_FETCH_BARRIER_BIT | GL_TEXTURE_UPDATE_BARRIER_BIT);
        copy(state, current, true);
        let after = state.views.changes_of(parent) + 1;
        if let Some(mirror) = state.views.mirrors.get_mut(&current) {
            mirror.seen = after;
        }
        current = parent;
    }
}

/// Records uploaded compressed block bytes under the owning storage coordinates of `handle`.
#[allow(clippy::too_many_arguments)]
pub(super) fn keep_compressed_blocks(
    state: &mut GlesState,
    handle: u64,
    spec: &TextureSpec,
    region: MetalRegion,
    level: usize,
    slice: usize,
    bytes: &[u8],
    bytes_per_row: usize,
    bytes_per_image: usize,
) {
    let (owner, owner_level, owner_slice) = state.views.owner_place(handle, level, slice);
    let owner_spec = state
        .textures
        .get(&owner)
        .map(|texture| texture.spec.clone())
        .unwrap_or_else(|| spec.clone());
    state.compressed_blocks.keep(
        owner,
        &owner_spec,
        region,
        owner_level,
        owner_slice,
        bytes,
        bytes_per_row,
        bytes_per_image,
    );
}

/// Copies every level between a mirror and the part of its parent that it shows.
fn copy(state: &GlesState, handle: u64, to_parent: bool) {
    let Some(copy_image) = state.draw_abilities.copy_image else {
        return;
    };
    let Some(mirror) = state.views.mirrors.get(&handle) else {
        return;
    };
    let (Some(own), Some(parent)) = (state.textures.get(&handle), state.textures.get(&mirror.place.parent)) else {
        return;
    };
    let spec = &mirror.spec;
    for level in 0..spec.mipmap_level_count.max(1) {
        let side = |full: usize| (full >> level).max(1) as i32;
        let deep = side(spec.depth).max(layers(spec, own.target) as i32);
        let own_end = (own.gl_name, own.target, level as i32, 0);
        let parent_level = (mirror.place.level + level) as i32;
        let parent_end = (parent.gl_name, parent.target, parent_level, mirror.place.slice as i32);
        let (from, to) = if to_parent {
            (own_end, parent_end)
        } else {
            (parent_end, own_end)
        };
        unsafe {
            copy_image(
                from.0,
                from.1,
                from.2,
                0,
                0,
                from.3,
                to.0,
                to.1,
                to.2,
                0,
                0,
                to.3,
                side(spec.width),
                side(spec.height),
                deep,
            );
        }
    }
}
