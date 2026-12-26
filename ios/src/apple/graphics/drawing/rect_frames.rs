//! UIKit's plain drawing of frames, clips, and mixed fills: `UIRectFrame` and its companions.
//!
//! Used by `super::register`. Uses `super::{context_calls, context_extras, shapes}` and
//! `crate::apple::graphics::geometry::Rect`.
//!
//! Main parts, in order: `register` and the C functions, which all work on the current context.

use super::context_calls::{
    context_fill_rect, context_restore_gstate, context_save_gstate, graphics_get_current_context, ui_rect_fill,
};
use super::context_extras::context_clip_to_rects;
use super::shapes::set_blend_mode;
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Points a frame is thick.
const FRAME_THICKNESS: f64 = 1.0;

/// Registers the `UIRect*` functions besides `UIRectFill`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("UIRectFrame", rect_frame as usize);
    registry.function("UIRectFrameUsingBlendMode", rect_frame_mixed as usize);
    registry.function("UIRectFillUsingBlendMode", rect_fill_mixed as usize);
    registry.function("UIRectClip", rect_clip as usize);
}

/// The four sides of a frame inside `rect`, without covering a corner twice.
fn sides(rect: Rect) -> [Rect; 4] {
    let rect = rect.standard();
    let (x, y, width, height) = (rect.origin.x, rect.origin.y, rect.size.width, rect.size.height);
    let across = FRAME_THICKNESS.min(width);
    let down = FRAME_THICKNESS.min(height);
    let between = (height - 2.0 * down).max(0.0);
    [
        Rect::new(x, y, width, down),
        Rect::new(x, y + height - down, width, down),
        Rect::new(x, y + down, across, between),
        Rect::new(x + width - across, y + down, across, between),
    ]
}

fn mixed(mode: i32, draw: impl FnOnce(Id)) {
    let context = graphics_get_current_context();
    if context == 0 {
        return;
    }
    context_save_gstate(context);
    set_blend_mode(context, mode);
    draw(context);
    context_restore_gstate(context);
}

extern "C" fn rect_frame(rect: Rect) {
    for side in sides(rect) {
        ui_rect_fill(side);
    }
}

extern "C" fn rect_frame_mixed(rect: Rect, mode: i32) {
    mixed(mode, |context| {
        for side in sides(rect) {
            context_fill_rect(context, side);
        }
    });
}

extern "C" fn rect_fill_mixed(rect: Rect, mode: i32) {
    mixed(mode, |context| context_fill_rect(context, rect));
}

extern "C" fn rect_clip(rect: Rect) {
    context_clip_to_rects(graphics_get_current_context(), &rect, 1);
}
