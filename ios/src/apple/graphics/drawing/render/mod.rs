//! Renders a `CALayer` tree into a Core Graphics context (`-[CALayer renderInContext:]`).
//!
//! Used by `crate::apple::graphics::layers` (via `drawing::render_layer`) and by `compose`
//! (via `content_rect`) to place layer contents, views, shapes, gradients, and labels into
//! a bitmap context in the layer's own coordinate space.
//!
//! Uses `crate::apple::graphics::layers`, `crate::apple::screens::views`, `crate::apple::core_data::workers`,
//! `crate::apple_objects::runtime`, and `super` drawing helpers.
//!
//! Main parts, in order: job submodules (`draw`, `gather`, `snapshot_cache`), companion tests,
//! `content_rect` re-export, public `render_layer`, and per-thread CPU timing helper.

mod control_pieces;
mod draw;
mod gather;
mod snapshot_cache;

#[cfg(feature = "own_tests")]
mod render_tests;

use std::time::{Duration, Instant};

use super::{canvas, context_restore_gstate, context_save_gstate, draw_log};
use crate::apple::core_data::workers;
use crate::apple::graphics::layers;
use crate::apple::screens::views;
use crate::apple_objects::runtime::{self, lock, Id};

pub(super) use draw::content_rect;

/// Draws `layer` and its sublayer tree into `context` in the layer's own coordinate space.
///
/// Lays out and displays any attached `UIView` first, checks the kept-snapshot cache for an
/// identical blank-canvas draw, and otherwise paints the tree and stores the result when safe.
pub fn render_layer(context: Id, layer: Id) {
    if layer == 0 || canvas("-[CALayer renderInContext:]", context).is_none() {
        return;
    }
    // Core Animation lays the tree out first: a view never shown (a card
    // made just for its picture) adds its parts in -layoutSubviews.
    let view = layers::view_of(layer);
    if view != 0 {
        runtime::send(view, "layoutIfNeeded", &[]);
        views::display_tree(view);
    }
    let began = Instant::now();
    let (cpu_began, waited_before) = (thread_cpu(), workers::WAITED.with(|wait_cell| wait_cell.get()));
    let plan = snapshot_cache::keep_plan(context, layer);
    let how = if matches!(&plan, Ok((key, print)) if snapshot_cache::take_kept(context, key, print)) {
        "kept picture used".to_string()
    } else {
        context_save_gstate(context);
        draw::draw_layer(context, layer, 0);
        context_restore_gstate(context);
        match plan {
            Ok((key, print)) => snapshot_cache::keep(context, layer, key, print),
            Err(why) => format!("drawn, not kept: {why}"),
        }
    };
    // IOS_DRAW_LOG=1: what each snapshot drew and how long it took.
    if draw_log() {
        let class = {
            let runtime_state = lock();
            runtime_state.class_name(runtime_state.class_of(if view != 0 { view } else { layer }))
        };
        let size = canvas("-[CALayer renderInContext:]", context)
            .map(|canvas_guard| (canvas_guard.width, canvas_guard.height));
        let waited = workers::WAITED.with(|wait_cell| wait_cell.get()) - waited_before;
        crate::log!(
            "snapshot of {class} {:?} into {size:?} in {:.1} ms ({:.1} ms working here, {:.1} ms waiting for other cores; {how})",
            layers::bounds(layer),
            began.elapsed().as_secs_f64() * 1000.0,
            (thread_cpu() - cpu_began).as_secs_f64() * 1000.0,
            waited.as_secs_f64() * 1000.0
        );
    }
}

/// Returns this thread's own CPU time so far (`IOS_DRAW_LOG`: work versus waiting).
fn thread_cpu() -> Duration {
    let mut timespec = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut timespec) };
    Duration::new(timespec.tv_sec as u64, timespec.tv_nsec as u32)
}
