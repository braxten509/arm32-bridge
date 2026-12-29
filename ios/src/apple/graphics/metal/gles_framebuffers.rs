//! The framebuffers that Metal passes draw into over OpenGL ES 3, one kept for each set of targets.
//!
//! Used by `super::gles_draw` and `super::gles_draw_layers`, which bind a pass's targets here, and by
//! whatever deletes a texture that a pass may have drawn into. Uses `super::{gles_backend,
//! gles_joined_depth, gles_textures}` and `crate::apple::graphics::opengl`.
//!
//! A chip that draws in tiles keeps its working memory with the framebuffer. One framebuffer that is
//! given other targets for every pass loses that memory each time the size changes, and making it
//! again costs more than the pass's draws. So each set of targets keeps its own framebuffer.
//!
//! Main parts, in order: `Target`, `Framebuffers`, `bind_targets`, `delete_texture`, and what works out
//! the targets of a pass.

use std::collections::HashMap;

use super::backend::{RenderAttachmentSpec, RenderPassSpec};
use super::gles_backend::GlesState;
use super::gles_joined_depth::{holds_both, is_joined};
use super::gles_symbols::{glDeleteTextures, glDrawBuffers};
use super::gles_textures::attach_texture_raw;
use crate::apple::graphics::opengl::{self, Enum};

/// More sets of targets than a frame of a busy game draws into.
const MOST_KEPT: usize = 64;
const GL_NONE: Enum = 0;
const GL_DEPTH_ATTACHMENT: Enum = 0x8D00;
const GL_STENCIL_ATTACHMENT: Enum = 0x8D20;
const GL_DEPTH_STENCIL_ATTACHMENT: Enum = 0x821A;

/// One level and slice of a texture, and where it hangs in the framebuffer.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Target {
    point: Enum,
    gl_name: u32,
    kind: Enum,
    level: usize,
    slice: usize,
}

struct Kept {
    gl_name: u32,
    last_turn: u64,
}

/// The framebuffers of the sets of targets that passes drew into last.
#[derive(Default)]
pub(super) struct Framebuffers {
    kept: HashMap<Vec<Target>, Kept>,
    turn: u64,
    /// The one that the running pass draws into.
    pub(super) current: u32,
}

impl Framebuffers {
    /// Lets go of the framebuffer that was not drawn into for the longest time.
    fn make_room(&mut self) {
        let oldest = self.kept.iter().min_by_key(|(_, kept)| kept.last_turn);
        let Some(targets) = oldest.map(|(targets, _)| targets.clone()) else {
            return;
        };
        if let Some(kept) = self.kept.remove(&targets) {
            unsafe { opengl::glDeleteFramebuffers(1, &kept.gl_name) };
        }
    }

    /// Lets go of every framebuffer that holds this texture.
    fn forget_texture(&mut self, gl_name: u32) {
        self.kept.retain(|targets, kept| {
            let holds = targets.iter().any(|target| target.gl_name == gl_name);
            if holds {
                unsafe { opengl::glDeleteFramebuffers(1, &kept.gl_name) };
            }
            !holds
        });
    }
}

/// Binds the framebuffer with the targets of `pass`, `layer_offset` slices further on.
///
/// The error is the chip's status for targets it refuses; no framebuffer is bound then.
pub(super) fn bind_targets(state: &mut GlesState, pass: &RenderPassSpec, layer_offset: usize) -> Result<(), Enum> {
    let mut targets = color_targets(state, pass, layer_offset);
    targets.extend(depth_stencil_targets(state, pass, layer_offset));
    let framebuffers = &mut state.framebuffers;
    framebuffers.turn += 1;
    if let Some(kept) = framebuffers.kept.get_mut(&targets) {
        kept.last_turn = framebuffers.turn;
        framebuffers.current = kept.gl_name;
        unsafe { opengl::glBindFramebuffer(opengl::FRAMEBUFFER, kept.gl_name) };
        return Ok(());
    }
    if framebuffers.kept.len() >= MOST_KEPT {
        framebuffers.make_room();
    }
    let mut gl_name = 0;
    let status = unsafe {
        opengl::glGenFramebuffers(1, &mut gl_name);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, gl_name);
        for target in &targets {
            attach_texture_raw(
                opengl::FRAMEBUFFER,
                target.point,
                target.gl_name,
                target.kind,
                target.level,
                target.slice,
            );
        }
        let draw_buffers = draw_buffers(&targets);
        glDrawBuffers(draw_buffers.len() as i32, draw_buffers.as_ptr());
        opengl::glCheckFramebufferStatus(opengl::FRAMEBUFFER)
    };
    if status != opengl::FRAMEBUFFER_COMPLETE {
        unsafe {
            opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
            opengl::glDeleteFramebuffers(1, &gl_name);
        }
        framebuffers.current = 0;
        return Err(status);
    }
    let last_turn = framebuffers.turn;
    framebuffers.kept.insert(targets, Kept { gl_name, last_turn });
    framebuffers.current = gl_name;
    Ok(())
}

/// Deletes a texture that passes may have drawn into, and the framebuffers that hold it.
///
/// A framebuffer left behind would keep the texture's memory, and would be taken for that of a new
/// texture that gets the same name.
pub(super) fn delete_texture(state: &mut GlesState, gl_name: u32) {
    state.framebuffers.forget_texture(gl_name);
    unsafe { glDeleteTextures(1, &gl_name) };
}

/// The color slots to draw into, up to the last one in use: some chips take only four entries.
fn draw_buffers(targets: &[Target]) -> Vec<Enum> {
    let slot_of = |target: &Target| target.point.checked_sub(opengl::COLOR_ATTACHMENT0);
    let mut slots = vec![GL_NONE];
    for target in targets {
        let Some(slot) = slot_of(target).map(|slot| slot as usize).filter(|slot| *slot < 8) else {
            continue;
        };
        slots.resize(slots.len().max(slot + 1), GL_NONE);
        slots[slot] = target.point;
    }
    slots
}

fn target_of(state: &GlesState, point: Enum, attachment: &RenderAttachmentSpec, layer_offset: usize) -> Option<Target> {
    let texture = state.textures.get(&attachment.texture_handle)?;
    Some(Target {
        point,
        gl_name: texture.gl_name,
        kind: texture.target,
        level: attachment.level,
        slice: attachment.slice + layer_offset,
    })
}

fn color_targets(state: &GlesState, pass: &RenderPassSpec, layer_offset: usize) -> Vec<Target> {
    let slots = pass.color_attachments.iter().enumerate();
    slots
        .filter_map(|(slot, attachment)| {
            let point = opengl::COLOR_ATTACHMENT0 + slot as Enum;
            target_of(state, point, attachment.as_ref()?, layer_offset)
        })
        .collect()
}

fn depth_stencil_targets(state: &GlesState, pass: &RenderPassSpec, layer_offset: usize) -> Vec<Target> {
    let texture_of = |attachment: &RenderAttachmentSpec| state.textures.get(&attachment.texture_handle);
    let target = |point: Enum, attachment: &RenderAttachmentSpec| target_of(state, point, attachment, layer_offset);
    match (&pass.depth_attachment, &pass.stencil_attachment) {
        (Some(depth), stencil) => {
            // A stencil that another texture's passes left beside this depth is not this pass's.
            let foreign = stencil.is_none() && texture_of(depth).is_some_and(is_joined);
            if !foreign && texture_of(depth).is_some_and(holds_both) {
                return target(GL_DEPTH_STENCIL_ATTACHMENT, depth).into_iter().collect();
            }
            let stencil = stencil
                .as_ref()
                .and_then(|stencil| target(GL_STENCIL_ATTACHMENT, stencil));
            target(GL_DEPTH_ATTACHMENT, depth).into_iter().chain(stencil).collect()
        }
        (None, Some(stencil)) => {
            let mut stencil = stencil.clone();
            if let Some(holder) = state.depth_pairs.holder(state.views.owner(stencil.texture_handle)) {
                stencil.texture_handle = holder;
            }
            target(GL_STENCIL_ATTACHMENT, &stencil).into_iter().collect()
        }
        (None, None) => Vec::new(),
    }
}
