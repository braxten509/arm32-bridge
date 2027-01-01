//! Draws that leave the encoder's state as they found it.
//!
//! Metal's prerecorded commands set their own pipeline and buffers, and the scenes drawn into a
//! pass set nearly everything; the game's next draw must not notice. OpenGL keeps some of a
//! pass's settings itself, so the last of each is remembered here to be set again.
//!
//! Used by `super::gles_draw`, which replays `RenderAction::Group`. Uses `super::backend`.
//! Main parts, in order: `Settings`, its start, taking notes, and `again`.

use super::backend::RenderAction;
use super::constants::{CULL_NONE, WINDING_CLOCKWISE};
use super::{MetalScissorRect, MetalViewport};

/// The settings of a pass that only OpenGL keeps, as the last actions set them.
#[derive(Clone)]
pub(super) struct Settings {
    viewports: Vec<MetalViewport>,
    scissors: Vec<MetalScissorRect>,
    cull_mode: usize,
    winding: usize,
    /// The bias, its slope scale and its clamp.
    depth_bias: [f32; 3],
    depth_clamp: bool,
    blend_color: [f32; 4],
    /// How often anything was set, to see whether a group set something.
    pub(super) changes: usize,
}

impl Settings {
    /// What a pass of this size starts with.
    pub(super) fn new(width: usize, height: usize) -> Self {
        Self {
            viewports: vec![MetalViewport {
                width: width as f64,
                height: height as f64,
                zfar: 1.0,
                ..MetalViewport::default()
            }],
            scissors: vec![MetalScissorRect {
                x: 0,
                y: 0,
                width,
                height,
            }],
            cull_mode: CULL_NONE,
            winding: WINDING_CLOCKWISE,
            depth_bias: [0.0; 3],
            depth_clamp: false,
            blend_color: [0.0; 4],
            changes: 0,
        }
    }

    /// Remembers what an action sets, if it is one of these.
    pub(super) fn note(&mut self, action: &RenderAction) {
        match action {
            RenderAction::SetViewport(viewport) => self.viewports = vec![*viewport],
            RenderAction::SetViewports(viewports) if !viewports.is_empty() => self.viewports = viewports.clone(),
            RenderAction::SetScissor(scissor) => self.scissors = vec![*scissor],
            RenderAction::SetScissors(scissors) if !scissors.is_empty() => self.scissors = scissors.clone(),
            RenderAction::SetCullMode(mode) => self.cull_mode = *mode,
            RenderAction::SetFrontFacing(winding) => self.winding = *winding,
            RenderAction::SetDepthBias {
                bias,
                slope_scale,
                clamp,
            } => self.depth_bias = [*bias, *slope_scale, *clamp],
            RenderAction::SetDepthClamp(wanted) => self.depth_clamp = *wanted,
            RenderAction::SetBlendColor(color) => self.blend_color = *color,
            _ => return,
        }
        self.changes += 1;
    }

    /// The actions that set all of it again.
    pub(super) fn again(&self) -> [RenderAction; 7] {
        let [bias, slope_scale, clamp] = self.depth_bias;
        [
            RenderAction::SetViewports(self.viewports.clone()),
            RenderAction::SetScissors(self.scissors.clone()),
            RenderAction::SetCullMode(self.cull_mode),
            RenderAction::SetFrontFacing(self.winding),
            RenderAction::SetDepthBias {
                bias,
                slope_scale,
                clamp,
            },
            RenderAction::SetDepthClamp(self.depth_clamp),
            RenderAction::SetBlendColor(self.blend_color),
        ]
    }
}
