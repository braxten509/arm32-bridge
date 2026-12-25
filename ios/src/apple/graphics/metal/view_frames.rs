//! The frames of views whose scenes this project draws on the graphics chip, and how they reach the screen.
//!
//! Used by `crate::apple::graphics::sprite_kit`. Uses `super::chip_pictures`,
//! `crate::apple::graphics::{drawing, geometry, layers}`, `crate::apple::screens::views` and
//! `crate::apple::shared::counted`.
//!
//! Main parts, in order: `ViewFrame` and `present_view`, `owned_picture`, `forget_view`, and `fills_window`.
//!
//! A view that covers the whole window has its frames shown there straight from the chip. The frames of any
//! other view are read back and become the contents of its layer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::chip_pictures::{forget_old_copies, show_in_window, stop_showing, ChipPicture, Targets};
use crate::apple::graphics::geometry::Size;
use crate::apple::graphics::{drawing, layers};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The longest side of a frame.
const MOST_PIXELS: f64 = 4096.0;
/// Frames take turns, so that one can still be on its way to the screen while the next is drawn.
const FRAMES_IN_TURN: usize = 2;
/// How far, in points, a view may miss the window's edges and still count as covering it.
const EDGE_TOLERANCE: f64 = 0.5;

/// What a view keeps from frame to frame.
#[derive(Default)]
struct Kept {
    in_turn: Vec<ChipPicture>,
    next: usize,
    targets: Targets,
    /// The view's layer while its frames go straight to the window.
    layer_in_window: Id,
}

type KeptViews = Option<HashMap<Id, Kept>>;

static VIEWS: Mutex<KeptViews> = Mutex::new(None);

fn kept_views() -> MutexGuard<'static, KeptViews> {
    VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The view a frame is for.
#[derive(Clone, Copy)]
pub(crate) struct ViewFrame {
    pub(crate) view: Id,
    pub(crate) layer: Id,
    /// In points.
    pub(crate) size: Size,
    pub(crate) scale: f64,
    /// Whether what lies behind the view may show through.
    pub(crate) see_through: bool,
}

/// Has `draw` fill a view's next frame and shows it; `false` if it could not, with nothing changed.
pub(crate) fn present_view(frame: &ViewFrame, draw: impl FnOnce(&ChipPicture, &mut Targets) -> bool) -> bool {
    // Taken out while drawing, so that no lock is held.
    let mut kept = kept_views()
        .get_or_insert_with(HashMap::new)
        .remove(&frame.view)
        .unwrap_or_default();
    let target = next_target(frame, &mut kept).filter(|target| draw(target, &mut kept.targets));
    if let Some(picture) = &target {
        show(frame, &mut kept, picture);
    }
    kept.targets.next_frame();
    forget_old_copies();
    kept_views().get_or_insert_with(HashMap::new).insert(frame.view, kept);
    target.is_some()
}

/// Has `draw` fill the next frame of something that is no view; `None` if it could not.
///
/// The picture stays as it is until the owner's frame after next.
pub(crate) fn owned_picture(
    owner: Id,
    size: (usize, usize),
    draw: impl FnOnce(&ChipPicture, &mut Targets) -> bool,
) -> Option<ChipPicture> {
    let mut kept = kept_views()
        .get_or_insert_with(HashMap::new)
        .remove(&owner)
        .unwrap_or_default();
    let made = next_of_size(size, &mut kept).filter(|target| draw(target, &mut kept.targets));
    kept.targets.next_frame();
    forget_old_copies();
    kept_views().get_or_insert_with(HashMap::new).insert(owner, kept);
    made
}

fn next_target(frame: &ViewFrame, kept: &mut Kept) -> Option<ChipPicture> {
    let side = |length: f64| (length * frame.scale).round().clamp(1.0, MOST_PIXELS) as usize;
    next_of_size((side(frame.size.width), side(frame.size.height)), kept)
}

fn next_of_size(size: (usize, usize), kept: &mut Kept) -> Option<ChipPicture> {
    let fits = |target: &ChipPicture| (target.width(), target.height()) == size;
    if !kept.in_turn.first().is_some_and(fits) {
        kept.in_turn = (0..FRAMES_IN_TURN)
            .map(|_| ChipPicture::blank(size.0, size.1))
            .collect::<Option<_>>()?;
    }
    kept.next = (kept.next + 1) % FRAMES_IN_TURN;
    Some(kept.in_turn[kept.next].clone())
}

fn show(frame: &ViewFrame, kept: &mut Kept, picture: &ChipPicture) {
    if !frame.see_through && fills_window(frame.layer) {
        let is_new = kept.layer_in_window != frame.layer;
        if is_new {
            stop_showing(kept.layer_in_window);
            kept.layer_in_window = frame.layer;
        }
        show_in_window(frame.layer, picture);
        if is_new {
            runtime::send(frame.layer, "setContents:", &[0]);
        }
    } else {
        stop_showing(std::mem::replace(&mut kept.layer_in_window, 0));
        let bitmap = if frame.see_through {
            picture.bitmap()
        } else {
            picture.solid_bitmap()
        };
        let image = drawing::make_image_shared(Arc::new(bitmap));
        runtime::send(frame.layer, "setContents:", &[image]);
        counted::release(image);
    }
}

/// Lets go of what a view that is gone kept.
pub(crate) fn forget_view(view: Id) {
    let gone = kept_views().as_mut().and_then(|views| views.remove(&view));
    if let Some(kept) = gone {
        stop_showing(kept.layer_in_window);
    }
}

/// Reports whether `layer` covers the whole window with nothing see-through on the way up.
fn fills_window(layer: Id) -> bool {
    let mut top = layer;
    loop {
        if layers::hidden(top) || layers::opacity(top) < 1.0 || layers::looks(top).mask != 0 {
            return false;
        }
        match layers::parent_of(top) {
            0 => break,
            parent => top = parent,
        }
    }
    let window = layers::bounds(top);
    let covered = views::convert_rect(layers::to_root(layer), layers::bounds(layer));
    let (wide, high, _) = views::screen_points();
    let near = |one: f64, other: f64| (one - other).abs() <= EDGE_TOLERANCE;
    let same = |size: Size, width: f64, height: f64| near(size.width, width) && near(size.height, height);
    // An older game's window stays upright and is turned as a whole.
    (same(window.size, wide, high) || same(window.size, high, wide))
        && same(covered.size, window.size.width, window.size.height)
        && near(covered.origin.x, window.origin.x)
        && near(covered.origin.y, window.origin.y)
}
