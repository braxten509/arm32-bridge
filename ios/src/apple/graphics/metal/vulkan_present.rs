//! Hands a Vulkan drawable over to OpenGL ES, which puts it on the screen with UIKit's picture.
//!
//! Used by `super::vulkan_backend`. Uses `super::{backend, vulkan_present_android, vulkan_transfer}`.
//!
//! On Android the picture is shared through a hardware buffer, without copies on the processor. Where
//! that cannot be done, as on a PC, it is read back and uploaded into an OpenGL ES texture, which the
//! OpenGL ES way then presents, turned or saved as usual.
//!
//! Main parts, in order: `Presenter`, `present`, and the way through memory.

use std::sync::PoisonError;

use super::backend::{own_backend, MetalBackend, PresentRequest, TextureSpec};
use super::gles_present;
use super::vulkan_backend::{complain, VulkanBackend};
use super::vulkan_present_android::{ShareOutcome, Shared};
use super::vulkan_transfer::{self, Part, Rows};
use super::{texture_spec_2d, MetalRegion};
use crate::apple::graphics::eagl::ReplayOutcome;

/// What presenting keeps from one frame to the next.
#[derive(Default)]
pub(super) struct Presenter {
    /// The OpenGL ES texture frames are uploaded into, with its format and size.
    copy: Option<(u64, TextureSpec)>,
    pub(super) shared: Shared,
}

pub(super) fn present(backend: &VulkanBackend, request: &PresentRequest) -> bool {
    let mut presenter = backend.presenter.lock().unwrap_or_else(PoisonError::into_inner);
    match presenter.shared.present(backend, request) {
        ShareOutcome::Shown => return true,
        ShareOutcome::Dropped => return false,
        ShareOutcome::Unavailable => {}
    }
    match through_memory(backend, &mut presenter, request) {
        Ok(shown) => shown,
        Err(message) => {
            complain("a frame was not shown", &message);
            false
        }
    }
}

/// Replays the last Vulkan-presented frame under `backend.presenter` so Vulkan cannot overwrite it.
pub(super) fn replay_last_frame(backend: &VulkanBackend, expected_generation: u64) -> ReplayOutcome {
    let mut presenter = backend.presenter.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(texture) = own_backend().last_presented_texture() else {
        return ReplayOutcome::Failed;
    };
    if presenter.shared.owns_texture(texture) {
        presenter.shared.replay_last_frame(texture, expected_generation)
    } else {
        own_backend().replay_last_frame(expected_generation).outcome()
    }
}

fn through_memory(
    backend: &VulkanBackend,
    presenter: &mut Presenter,
    request: &PresentRequest,
) -> Result<bool, String> {
    let (spec, pixels) = {
        let mut state = backend.state();
        let Some(texture) = state.textures.get(&request.texture_handle) else {
            return Ok(false);
        };
        let spec = texture_spec_2d(texture.spec.pixel_format, texture.spec.width, texture.spec.height);
        let mut region = MetalRegion::default();
        region.size.width = spec.width;
        region.size.height = spec.height;
        region.size.depth = 1;
        let part = Part {
            level: 0,
            slice: 0,
            region,
        };
        let bytes = vulkan_transfer::Layout::new(spec.pixel_format, part, Rows::default()).tight_bytes();
        let mut pixels = vec![0; bytes];
        vulkan_transfer::read(&mut state, request.texture_handle, part, &mut pixels, Rows::default())?;
        (spec, pixels)
    };
    let gles = own_backend();
    let kept = presenter
        .copy
        .as_ref()
        .filter(|(_, known)| *known == spec)
        .map(|(handle, _)| *handle);
    let handle = match kept {
        Some(handle) => handle,
        None => {
            if let Some((old, _)) = presenter.copy.take() {
                gles.destroy_texture(old);
            }
            let handle = gles.create_texture(&spec);
            presenter.copy = Some((handle, spec.clone()));
            handle
        }
    };
    let mut region = MetalRegion::default();
    region.size.width = spec.width;
    region.size.height = spec.height;
    region.size.depth = 1;
    let row_bytes = pixels.len() / spec.height.max(1);
    // The upload replaces the frame shown last; if this one's swap fails, there is no frame to show again.
    gles_present::texture_will_change(handle);
    gles.upload_texture(handle, &spec, region, 0, 0, &pixels, row_bytes, pixels.len());
    let shown = gles.present_texture(&PresentRequest {
        texture_handle: handle,
        ..*request
    });
    Ok(shown)
}
