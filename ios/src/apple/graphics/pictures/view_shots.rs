//! Pictures of a view as the screen shows it, for a game that asks for one.
//!
//! Used by `screens::controls` (`-[UIView drawViewHierarchyInRect:afterScreenUpdates:]` and
//! `-snapshotViewAfterScreenUpdates:`). Uses `super::{cache, resolve, snapshot, types, walk}`, `graphics::{drawing,
//! eagl, geometry}`, and `screens::views`.
//!
//! Main parts, in order: the picture of a view, and a game's own drawing inside it.
//!
//! Unlike `renderInContext:` such a picture has masks, filters, turns in 3D and what a game drew itself.

use std::sync::Arc;

use super::cache::Classes;
use super::resolve::{compose_groups, resolve, CG_IMAGE_PREFIX};
use super::schedule::gl_layers;
use super::snapshot::snapshot;
use super::types::{with_gl_contents, Node, Picture};
use super::walk::walk_alone;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::{drawing, eagl};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// The `CGImage` of all that `view` shows inside its bounds, `scale` pixels per point (0: it has no area).
///
/// The view is shown whole, whatever covers or turns it on the screen. The caller releases the image.
pub fn view_image(view: Id, updated: bool, scale: f64) -> Id {
    if updated {
        views::display_pass();
    }
    let node = snapshot(view, &Classes::find(), 0);
    let size = node.pose(0).bounds.size;
    let pictures = shown_pictures(&node, size);
    let area = Rect::new(0.0, 0.0, size.width, size.height);
    drawing::image_of_pictures(&pictures, area, scale)
}

/// What `node` shows, back to front, from its own top left corner.
fn shown_pictures(node: &Arc<Node>, size: Size) -> Vec<Picture> {
    let area = Rect::new(0.0, 0.0, size.width, size.height);
    let walked = || compose_groups(resolve(walk_alone(node, area)));
    let shown = eagl::shown_frame_layer().filter(|layer| gl_layers(std::slice::from_ref(node)).contains(layer));
    let Some((layer, image)) = shown.and_then(|layer| Some((layer, eagl::last_frame_image(layer)?))) else {
        return walked();
    };
    let pictures = with_gl_contents(Some((layer, format!("{CG_IMAGE_PREFIX}{image:x}"))), walked);
    counted::release(image);
    pictures
}
