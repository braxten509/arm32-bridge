//! A depth texture and a stencil texture that one pass draws into, kept in one OpenGL texture.
//!
//! Used by `super::gles_draw` before each pass, by `super::gles_state` to attach the pair, by
//! `super::gles_blit` to copy such depth, and by `super::gles_backend` when textures go. Uses
//! `super::{backend, constants, gles_shaders, gles_symbols, gles_textures, gles_views}` and `opengl`.
//!
//! Metal takes the two from separate textures. OpenGL ES lets a chip refuse that, and most do. The
//! depth texture then moves into one that has room for a stencil as well, and passes that name the
//! stencil texture draw into that room. Only depth that a game shares with a mirror stays as it was.
//!
//! A depth texture has room for one stencil. When a game pairs either texture with another one, the
//! stencil is carried over, bit by bit, since OpenGL ES cannot write a whole stencil from a shader.
//!
//! Main parts, in order: `DepthPairs`, `join_depth_and_stencil`, `give_back_stencils`,
//! `copy_joined_depth`, making the joined texture, `carry_stencil`, and drawing between textures.

use std::collections::HashMap;

use super::backend::{RenderAttachmentSpec, RenderPassSpec, TextureSpec};
use super::constants::{
    pixel_format_info, LOAD_ACTION_LOAD, PIXEL_FORMAT_DEPTH16_UNORM, PIXEL_FORMAT_DEPTH24_UNORM_STENCIL8,
    PIXEL_FORMAT_DEPTH32_FLOAT_STENCIL8,
};
use super::gles_backend::{GlesState, GlesTexture};
use super::gles_framebuffers::delete_texture;
use super::gles_shaders::compile_and_link_render_program;
use super::gles_symbols::{
    glClearBufferfi, glClearBufferiv, glDeleteTextures, glDepthFunc, glDepthMask, glDepthRangef, glDrawBuffers,
    glStencilFuncSeparate, glStencilMaskSeparate, glStencilOpSeparate, glUniform4iv, GL_TEXTURE_MULTISAMPLE,
    GL_TEXTURE_MULTISAMPLE_ARRAY, GL_TEXTURE_TWO_DIMENSIONAL, GL_TEXTURE_TWO_DIMENSIONAL_ARRAY,
};
use super::gles_textures::{allocate_gl_texture, attach_texture_raw, describe_texture};
use super::gles_views;
use super::{MetalOrigin, MetalSize};
use crate::apple::graphics::opengl::{self, Enum};

const GL_DEPTH_STENCIL: Enum = 0x84F9;
const GL_DEPTH_ATTACHMENT: Enum = 0x8D00;
const GL_STENCIL_ATTACHMENT: Enum = 0x8D20;
const GL_DEPTH_STENCIL_ATTACHMENT: Enum = 0x821A;
const GL_STENCIL: Enum = 0x1802;
const GL_STENCIL_INDEX: Enum = 0x1901;
const GL_DEPTH_COMPONENT: Enum = 0x1902;
const GL_DEPTH_STENCIL_TEXTURE_MODE: Enum = 0x90EA;
const GL_NONE: Enum = 0;
const GL_KEEP: Enum = 0x1E00;
const GL_REPLACE: Enum = 0x1E01;
const STENCIL_BITS: u32 = 8;
const GL_ALWAYS: Enum = 0x0207;
const GL_FRONT_AND_BACK: Enum = 0x0408;
const GL_TRIANGLES: Enum = 0x0004;
const GL_DEPTH24_STENCIL8: Enum = 0x88F0;
const GL_DEPTH32_FLOAT_STENCIL8: Enum = 0x8CAD;

const COPY_VERTEX: &str = "void main() {\n\
    vec2 corner = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);\n\
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);\n}\n";

/// What a drawing between textures carries.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Depth,
    Stencil,
}

/// The program that reads one part out of one kind of texture.
#[derive(Clone, Copy)]
struct Copier {
    program: u32,
    /// Where the source's first pixel lies from the target's, then the level and slice.
    place: i32,
    /// The bit of the stencil that is drawn.
    bit: i32,
}

/// Which depth texture holds the stencil of each stencil texture, and what copies between them.
#[derive(Default)]
pub(super) struct DepthPairs {
    /// Both by the texture that owns the storage.
    holders: HashMap<u64, u64>,
    /// Whether the chip draws into separate depth and stencil textures; unknown until a pass wants it.
    separate: Option<bool>,
    /// `None` for a kind of texture this chip has no program for.
    copiers: HashMap<(Part, Enum), Option<Copier>>,
    vertex_array: u32,
    /// Never has a color, whose number of samples would have to match.
    framebuffer: u32,
}

impl DepthPairs {
    /// The depth texture that holds what a stencil texture should.
    pub(super) fn holder(&self, stencil: u64) -> Option<u64> {
        self.holders.get(&stencil).copied()
    }

    /// The stencil texture whose contents a depth texture holds.
    fn held_by(&self, depth: u64) -> Option<u64> {
        let mut pairs = self.holders.iter();
        pairs.find(|(_, holder)| **holder == depth).map(|(stencil, _)| *stencil)
    }
}

/// Whether a texture's storage has depth and stencil together.
pub(super) fn holds_both(texture: &GlesTexture) -> bool {
    matches!(texture.stored_internal, GL_DEPTH24_STENCIL8 | GL_DEPTH32_FLOAT_STENCIL8)
}

/// Whether a texture that is only depth to the game has a stencil beside it.
pub(super) fn is_joined(texture: &GlesTexture) -> bool {
    holds_both(texture) && !pixel_format_info(texture.spec.pixel_format).is_stencil
}

/// The description of a depth texture with room for a stencil.
pub(super) fn joined_spec(spec: &TextureSpec) -> TextureSpec {
    TextureSpec {
        pixel_format: match spec.pixel_format {
            PIXEL_FORMAT_DEPTH16_UNORM => PIXEL_FORMAT_DEPTH24_UNORM_STENCIL8,
            _ => PIXEL_FORMAT_DEPTH32_FLOAT_STENCIL8,
        },
        ..spec.clone()
    }
}

/// Readies a pass whose depth and stencil are two textures, when the chip wants them in one.
pub(super) fn join_depth_and_stencil(state: &mut GlesState, pass: &RenderPassSpec) {
    let (Some(depth), Some(stencil)) = (&pass.depth_attachment, &pass.stencil_attachment) else {
        return;
    };
    if depth.texture_handle == stencil.texture_handle {
        return;
    }
    let Some(shown) = state.textures.get(&depth.texture_handle) else {
        return;
    };
    if !holds_both(shown) {
        if takes_separate(state, depth, stencil) {
            return;
        }
        let owner = state.views.owner(depth.texture_handle);
        if state.views.has_mirror(owner) || !make_joined(state, owner, depth.load_action == LOAD_ACTION_LOAD) {
            return;
        }
    }
    let holder = state.views.owner(depth.texture_handle);
    let wanted = state.views.owner(stencil.texture_handle);
    let before = state.depth_pairs.holder(wanted);
    if before == Some(holder) {
        return;
    }
    if let Some(other) = state.depth_pairs.held_by(holder) {
        carry_stencil(state, holder, other);
        state.depth_pairs.holders.remove(&other);
    }
    // A pass that clears the only level and slice wants nothing of what was there.
    let whole = state
        .textures
        .get(&wanted)
        .is_some_and(|texture| texture.levels == 1 && gles_views::layers(&texture.spec, texture.target) == 1);
    if stencil.load_action == LOAD_ACTION_LOAD || !whole {
        carry_stencil(state, before.unwrap_or(wanted), holder);
    }
    state.depth_pairs.holders.insert(wanted, holder);
}

/// Before a texture goes: puts the stencil it holds for another texture back into that one.
pub(super) fn give_back_stencils(state: &mut GlesState, handle: u64) {
    state.depth_pairs.holders.remove(&handle);
    if let Some(stencil) = state.depth_pairs.held_by(handle) {
        carry_stencil(state, handle, stencil);
        state.depth_pairs.holders.remove(&stencil);
    }
}

/// Copies depth when either texture has a stencil beside it, which stays as it is.
///
/// The answer is `false` when neither has, so the usual ways of copying do.
pub(super) fn copy_joined_depth(
    state: &mut GlesState,
    from: (u64, usize, usize, MetalOrigin),
    to: (u64, usize, usize, MetalOrigin),
    size: MetalSize,
) -> bool {
    let (Some(source), Some(target)) = (state.textures.get(&from.0), state.textures.get(&to.0)) else {
        return false;
    };
    if !is_joined(source) && !is_joined(target) || !pixel_format_info(target.spec.pixel_format).is_depth {
        return false;
    }
    let (source, target) = ((source.gl_name, source.target), (target.gl_name, target.target));
    let start = [to.3.x, to.3.y].map(|at| at as i32);
    let shift = [from.3.x as i32 - start[0], from.3.y as i32 - start[1]];
    let area = [start[0], start[1], size.width as i32, size.height as i32];
    draw_part(
        state,
        Part::Depth,
        (source, from.1, from.2, shift),
        (target, to.1, to.2, area),
    )
}

/// Whether the chip draws into separate depth and stencil textures, tried once with the first pair.
fn takes_separate(state: &mut GlesState, depth: &RenderAttachmentSpec, stencil: &RenderAttachmentSpec) -> bool {
    if let Some(known) = state.depth_pairs.separate {
        return known;
    }
    let mut status = 0;
    if let (Some(first), Some(second)) = (
        state.textures.get(&depth.texture_handle),
        state.textures.get(&stencil.texture_handle),
    ) {
        enter_framebuffer(&mut state.depth_pairs);
        for (texture, point, end) in [
            (first, GL_DEPTH_ATTACHMENT, depth),
            (second, GL_STENCIL_ATTACHMENT, stencil),
        ] {
            attach_texture_raw(
                opengl::FRAMEBUFFER,
                point,
                texture.gl_name,
                texture.target,
                end.level,
                end.slice,
            );
        }
        status = unsafe { opengl::glCheckFramebufferStatus(opengl::FRAMEBUFFER) };
        leave_framebuffer();
    }
    let takes = status == opengl::FRAMEBUFFER_COMPLETE;
    if !takes {
        crate::log!("Metal: this chip wants depth and stencil in one texture ({status:#x}), so pairs are joined");
    }
    state.depth_pairs.separate = Some(takes);
    takes
}

/// Moves a depth texture into one with room for a stencil, with its depth when that may be wanted.
fn make_joined(state: &mut GlesState, handle: u64, loads: bool) -> bool {
    let Some(old) = state.textures.get(&handle) else {
        return false;
    };
    let (source, spec) = ((old.gl_name, old.target), old.spec.clone());
    let joined = joined_spec(&spec);
    let (gl_name, target) = allocate_gl_texture(&joined, (state.gles_major, state.gles_minor));
    let levels = spec.mipmap_level_count.max(1);
    let slices = gles_views::layers(&spec, target);
    // A pass that clears the only level and slice leaves nothing to keep.
    let keeps = loads || levels > 1 || slices > 1;
    for level in 0..levels {
        for slice in 0..slices {
            if !clear_new(state, (gl_name, target), level, slice) {
                unsafe { glDeleteTextures(1, &gl_name) };
                return false;
            }
            if keeps {
                let side = |full: usize| (full >> level).max(1) as i32;
                let area = [0, 0, side(spec.width), side(spec.height)];
                let to = ((gl_name, target), level, slice, area);
                draw_part(state, Part::Depth, (source, level, slice, [0, 0]), to);
            }
        }
    }
    let mut texture = describe_texture(gl_name, target, &joined);
    texture.spec = spec;
    state.textures.insert(handle, texture);
    gles_views::remake_shared(state, handle);
    delete_texture(state, source.0);
    true
}

/// Gives one level and slice of a new texture the farthest depth and an empty stencil.
///
/// The answer is `false` when the chip cannot draw into it.
fn clear_new(state: &mut GlesState, (gl_name, target): (u32, Enum), level: usize, slice: usize) -> bool {
    enter_framebuffer(&mut state.depth_pairs);
    attach_texture_raw(
        opengl::FRAMEBUFFER,
        GL_DEPTH_STENCIL_ATTACHMENT,
        gl_name,
        target,
        level,
        slice,
    );
    let complete = unsafe {
        opengl::glDisable(opengl::SCISSOR_TEST);
        opengl::glDisable(opengl::RASTERIZER_DISCARD);
        glDepthMask(1);
        glStencilMaskSeparate(GL_FRONT_AND_BACK, u32::MAX);
        glClearBufferfi(GL_DEPTH_STENCIL, 0, 1.0, 0);
        opengl::glCheckFramebufferStatus(opengl::FRAMEBUFFER) == opengl::FRAMEBUFFER_COMPLETE
    };
    leave_framebuffer();
    complete
}

/// Copies every level and slice of a stencil from the storage of one texture to another's.
fn carry_stencil(state: &mut GlesState, from: u64, to: u64) {
    let (Some(source), Some(target)) = (state.textures.get(&from), state.textures.get(&to)) else {
        return;
    };
    let (small, both) = (&source.spec, holds_both(source));
    let levels = source.levels.min(target.levels) as usize;
    let slices = gles_views::layers(small, source.target).min(gles_views::layers(&target.spec, target.target));
    let sides = [small.width.min(target.spec.width), small.height.min(target.spec.height)];
    let (source, target) = ((source.gl_name, source.target), (target.gl_name, target.target));
    let look = |part: Enum| unsafe {
        opengl::glBindTexture(source.1, source.0);
        opengl::glTexParameteri(source.1, GL_DEPTH_STENCIL_TEXTURE_MODE, part as i32);
        opengl::glBindTexture(source.1, 0);
    };
    if both {
        look(GL_STENCIL_INDEX);
    }
    for level in 0..levels {
        let [width, height] = sides.map(|full| (full >> level).max(1) as i32);
        for slice in 0..slices {
            let to = (target, level, slice, [0, 0, width, height]);
            draw_part(state, Part::Stencil, (source, level, slice, [0, 0]), to);
        }
    }
    if both {
        look(GL_DEPTH_COMPONENT);
    }
}

/// Draws into this file's own framebuffer from now on.
fn enter_framebuffer(pairs: &mut DepthPairs) {
    unsafe {
        let new = pairs.framebuffer == 0;
        if new {
            opengl::glGenFramebuffers(1, &mut pairs.framebuffer);
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, pairs.framebuffer);
        if new {
            glDrawBuffers(1, &GL_NONE);
        }
    }
}

/// Takes the depth and stencil off this file's framebuffer and lets go of it.
fn leave_framebuffer() {
    unsafe {
        for attachment in [GL_DEPTH_ATTACHMENT, GL_STENCIL_ATTACHMENT] {
            opengl::glFramebufferTexture2D(opengl::FRAMEBUFFER, attachment, GL_TEXTURE_TWO_DIMENSIONAL, 0, 0);
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
    }
}

/// The program that reads a part out of textures of `target`'s kind, made when first needed.
fn copier(state: &mut GlesState, part: Part, target: Enum) -> Option<Copier> {
    if let Some(known) = state.depth_pairs.copiers.get(&(part, target)) {
        return *known;
    }
    let made = copier_source(part, target).and_then(|(vertex, fragment)| {
        let program = compile_and_link_render_program(&vertex, &fragment)?;
        Ok(Copier {
            program,
            place: unsafe { opengl::glGetUniformLocation(program, c"place".as_ptr()) },
            bit: unsafe { opengl::glGetUniformLocation(program, c"bit".as_ptr()) },
        })
    });
    if let Err(reason) = &made {
        crate::log!("Metal: depth or stencil of textures of kind {target:#x} cannot be copied: {reason}");
    }
    let copier = made.ok();
    state.depth_pairs.copiers.insert((part, target), copier);
    copier
}

/// The vertex and fragment shader that read a part out of textures of `target`'s kind.
fn copier_source(part: Part, target: Enum) -> Result<(String, String), String> {
    let at = "ivec2(gl_FragCoord.xy) + place.xy";
    let (version, kind, fetch) = match target {
        GL_TEXTURE_TWO_DIMENSIONAL => ("300", "2D", format!("{at}, place.z")),
        GL_TEXTURE_TWO_DIMENSIONAL_ARRAY => ("300", "2DArray", format!("ivec3({at}, place.w), place.z")),
        GL_TEXTURE_MULTISAMPLE => ("320", "2DMS", format!("{at}, gl_SampleID")),
        GL_TEXTURE_MULTISAMPLE_ARRAY => ("320", "2DMSArray", format!("ivec3({at}, place.w), gl_SampleID")),
        _ => return Err("no such kind of texture is read this way".to_string()),
    };
    let (numbers, body) = match part {
        Part::Depth => ("sampler", format!("gl_FragDepth = texelFetch(source, {fetch}).r;")),
        Part::Stencil => (
            "usampler",
            format!("if ((texelFetch(source, {fetch}).r & uint(bit)) == 0u) discard;"),
        ),
    };
    let fragment = format!(
        "#version {version} es\nprecision highp float;\nprecision highp int;\nuniform highp {numbers}{kind} source;\n\
         uniform ivec4 place;\nuniform int bit;\nvoid main() {{\n    {body}\n}}\n"
    );
    Ok((format!("#version {version} es\n{COPY_VERTEX}"), fragment))
}

/// Draws depth or stencil from one texture into `area` of another, and leaves the other part there alone.
///
/// Each end names its texture and kind, a level and a slice. `shift` leads from a pixel of the
/// target to the source's.
fn draw_part(
    state: &mut GlesState,
    part: Part,
    (source, from_level, from_slice, shift): ((u32, Enum), usize, usize, [i32; 2]),
    (target, to_level, to_slice, area): ((u32, Enum), usize, usize, [i32; 4]),
) -> bool {
    let Some(copier) = copier(state, part, source.1) else {
        return false;
    };
    let point = match part {
        Part::Depth => GL_DEPTH_ATTACHMENT,
        Part::Stencil => GL_STENCIL_ATTACHMENT,
    };
    enter_framebuffer(&mut state.depth_pairs);
    attach_texture_raw(opengl::FRAMEBUFFER, point, target.0, target.1, to_level, to_slice);
    unsafe {
        if state.depth_pairs.vertex_array == 0 {
            opengl::glGenVertexArrays(1, &mut state.depth_pairs.vertex_array);
        }
        for capability in [
            opengl::BLEND,
            opengl::CULL_FACE,
            opengl::SCISSOR_TEST,
            opengl::DEPTH_TEST,
            opengl::STENCIL_TEST,
            opengl::SAMPLE_ALPHA_TO_COVERAGE,
            opengl::POLYGON_OFFSET_FILL,
            opengl::RASTERIZER_DISCARD,
        ] {
            opengl::glDisable(capability);
        }
        glDepthRangef(0.0, 1.0);
        let [left, top, width, height] = area;
        opengl::glViewport(left, top, width, height);
        opengl::glUseProgram(copier.program);
        let place = [shift[0], shift[1], from_level as i32, from_slice as i32];
        glUniform4iv(copier.place, 1, place.as_ptr());
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(source.1, source.0);
        opengl::glBindSampler(0, 0);
        opengl::glBindVertexArray(state.depth_pairs.vertex_array);
        match part {
            Part::Depth => {
                // Depth is only written while it is tested.
                opengl::glEnable(opengl::DEPTH_TEST);
                glDepthFunc(GL_ALWAYS);
                glDepthMask(1);
                opengl::glDrawArrays(GL_TRIANGLES, 0, 3);
                opengl::glDisable(opengl::DEPTH_TEST);
            }
            Part::Stencil => draw_stencil_bits(copier.bit),
        }
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        opengl::glBindTexture(source.1, 0);
    }
    leave_framebuffer();
    true
}

/// Empties the attached stencil, then sets each of its bits where the program in use finds it set.
unsafe fn draw_stencil_bits(bit_place: i32) {
    glStencilMaskSeparate(GL_FRONT_AND_BACK, u32::MAX);
    glClearBufferiv(GL_STENCIL, 0, &0);
    opengl::glEnable(opengl::STENCIL_TEST);
    glStencilFuncSeparate(GL_FRONT_AND_BACK, GL_ALWAYS, i32::from(u8::MAX), u32::MAX);
    glStencilOpSeparate(GL_FRONT_AND_BACK, GL_KEEP, GL_KEEP, GL_REPLACE);
    for bit in 0..STENCIL_BITS {
        glStencilMaskSeparate(GL_FRONT_AND_BACK, 1 << bit);
        opengl::glUniform1i(bit_place, 1 << bit);
        opengl::glDrawArrays(GL_TRIANGLES, 0, 3);
    }
    glStencilMaskSeparate(GL_FRONT_AND_BACK, u32::MAX);
    opengl::glDisable(opengl::STENCIL_TEST);
}
