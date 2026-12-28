//! `setVertexAmplificationCount:viewMappings:`, which draws each vertex into several layers.
//!
//! Used by `super::render_encoder`, whose class gets the method here; Metal 4's encoder inherits it.
//! The Vulkan way draws the views at once through multiview; over OpenGL ES one view is all there is.
//!
//! Main parts, in order: `register`, `ViewMapping` and the method.

use super::backend::RenderAction;
use super::render_encoder::push_action;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// `MTLVertexAmplificationViewMapping`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ViewMapping {
    viewport_array_index_offset: u32,
    render_target_array_index_offset: u32,
}

/// Gives `MTLRenderCommandEncoder` the method.
pub(super) fn register(encoder: Class) {
    methods(
        encoder,
        &[("setVertexAmplificationCount:viewMappings:", set_amplification as usize)],
    );
}

/// Views go into layers one after another from the first mapping's on; without mappings, from 0.
extern "C" fn set_amplification(this: Id, _: Sel, count: usize, mappings: *const ViewMapping) {
    let count = count.clamp(1, 8);
    let given: Vec<ViewMapping> = if mappings.is_null() {
        Vec::new()
    } else {
        // SAFETY: the game gives one mapping for each view.
        (0..count)
            .map(|view| unsafe { mappings.add(view).read_unaligned() })
            .collect()
    };
    let first = given
        .first()
        .map_or(0, |mapping| mapping.render_target_array_index_offset);
    let straight = given.iter().enumerate().all(|(view, mapping)| {
        mapping.viewport_array_index_offset == 0 && mapping.render_target_array_index_offset == first + view as u32
    });
    let action = if straight {
        RenderAction::SetAmplification {
            views: count as u32,
            first,
        }
    } else {
        RenderAction::Fail("Vulkan: views mapped to viewports or to layers out of order are not supported".to_string())
    };
    push_action(this, action);
}
