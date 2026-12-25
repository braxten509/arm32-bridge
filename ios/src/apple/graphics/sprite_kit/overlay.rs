//! A 2D scene shown over a 3D one: stepped, drawn and touched on behalf of `SceneKit`'s views.
//!
//! Used by `crate::apple::graphics::scene_kit`. Uses `super::{chip, node, scene, touches, view}`,
//! `crate::apple::graphics::{geometry, metal}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `change_overlay`, `step_overlay`, `draw_overlay` and `touch_overlay`.

use super::chip::draw_scene_over;
use super::node::read_node;
use super::scene::{scene_view, set_scene_view};
use super::touches::forward_touches;
use super::view::{resize_scene_to_view, run_scene_frame};
use crate::apple::graphics::geometry::Size;
use crate::apple::graphics::metal::{ChipPicture, Targets};
use crate::apple_objects::runtime::{self, Id};

/// Tells the scenes over a view or renderer that one took the other's place.
pub(crate) fn change_overlay(owner: Id, old: Id, new: Id) {
    if old != 0 && scene_view(old) == owner {
        set_scene_view(old, 0);
    }
    // A renderer has no size of its own for the scene to follow.
    if new != 0 && runtime::is_kind_of(owner, runtime::class_named("UIView")) {
        set_scene_view(new, owner);
    }
}

/// Moves the scene on by `seconds`.
pub(crate) fn step_overlay(scene: Id, time: f64, seconds: f64) {
    let view = scene_view(scene);
    if view != 0 {
        resize_scene_to_view(scene, view);
    }
    run_scene_frame(scene, time, seconds);
}

/// Draws the scene over what `target` shows, whose whole is `size` points large.
pub(crate) fn draw_overlay(scene: Id, size: Size, target: &ChipPicture, targets: &mut Targets) -> bool {
    draw_scene_over(scene, size, target, targets)
}

/// Gives a view's touches to the nodes that want them, or to the view's own next in line.
pub(crate) fn touch_overlay(view: Id, scene: Id, message: &'static str, touches: Id, event: Id) {
    let wanted = scene != 0 && read_node(scene, |state| state.user_interaction_enabled, false);
    forward_touches(view, if wanted { scene } else { 0 }, message, touches, event);
}
