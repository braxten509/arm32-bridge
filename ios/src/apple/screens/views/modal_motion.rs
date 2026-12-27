//! Modal transition timing, tracking, completion blocks, and cover/flip/curl animations.
//!
//! Used by `super::presentation` and re-exported by `super` (`modal_transition_running`,
//! `complete_after`). Uses `super::{animations, hierarchy, screen, transitions, view, window}`,
//! `controls::presenting`, `core_data::run_loop`, `graphics::{animation, geometry}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: timing constants, active-transition tracking, `modal_transition_running`,
//! `complete_after`, and modal transition animation helpers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::animations::{view_curve, view_timing};
use super::hierarchy::window_of;
use super::screen::{screen_points, window_turn};
use super::transitions::add_view_transition;
use super::view::{view_center, view_layer, view_set_center, view_state};
use super::window::take_out;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation::{self, Value};
use crate::apple::graphics::geometry::{self, Point, IDENTITY};
use crate::apple::screens::controls::presenting;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{self, BlockHeader};

const MODAL_STYLE_COVER_VERTICAL: usize = 0;
const MODAL_STYLE_FLIP_HORIZONTAL: isize = 1;
const MODAL_STYLE_PARTIAL_CURL: isize = 3;
const MODAL_DURATION_DEFAULT: f64 = 0.4;
const MODAL_DURATION_FLIP: f64 = 0.7;
const MODAL_DURATION_CURL: f64 = 0.6;
/// How long a controller drawn over the window (an alert) takes to come or go.
const OVERLAY_SECONDS: f64 = 0.25;

/// A modal transition whose completion callback has not yet fired.
///
/// If a newer transition starts for the same `controller`, the older entry runs first so a late
/// timer never alters what the newer transition placed on screen.
struct ModalEnd {
    controller: Id,
    owner: Id,
    window: Id,
    number: u64,
    end: Box<dyn FnOnce() + Send>,
}

static MODAL_ENDS: Mutex<Vec<ModalEnd>> = Mutex::new(Vec::new());
static MODAL_COUNT: AtomicU64 = AtomicU64::new(0);
static PENDING_MODALS: Mutex<Vec<PendingModal>> = Mutex::new(Vec::new());

/// Returns a fresh non-zero token used to cancel stale deferred presentation starts or finishes.
pub(in crate::apple::screens) fn next_modal_token() -> u64 {
    MODAL_COUNT.fetch_add(1, Ordering::Relaxed) + 1
}

/// A modal presentation or dismissal queued while an earlier transition on the same chain runs.
pub(super) enum PendingModal {
    Present {
        source: Id,
        presenter: Id,
        controller: Id,
        animated: bool,
        copied_completion: usize,
    },
    Dismiss {
        target: Id,
        owner: Id,
        animated: bool,
        copied_completion: usize,
    },
}

/// Copies a completion block for deferred invocation, returning 0 for nil.
pub(super) fn copy_block(block: usize) -> usize {
    if block == 0 {
        0
    } else {
        mach::block_copy(block as *mut _) as usize
    }
}

/// Releases a previously copied completion block without running it.
pub(super) fn release_copied_block(block: usize) {
    if block != 0 {
        mach::block_release(block as *mut _);
    }
}

/// Retains involved controllers and queues a modal action to run once its chain becomes idle.
pub(super) fn enqueue_pending_modal(action: PendingModal) {
    match &action {
        PendingModal::Present {
            source,
            presenter,
            controller,
            ..
        } => {
            counted::retain(*source);
            counted::retain(*presenter);
            counted::retain(*controller);
        }
        PendingModal::Dismiss { target, owner, .. } => {
            counted::retain(*target);
            counted::retain(*owner);
        }
    }
    PENDING_MODALS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(action);
}

/// Walks down `presenting` links from `start` so queued work on ancestors or descendants is found.
fn presenting_chain(start: Id, extra: Id) -> Vec<Id> {
    let mut chain = Vec::new();
    for mut current in [start, extra] {
        for _ in 0..64 {
            if current == 0 || chain.contains(&current) {
                break;
            }
            chain.push(current);
            current = property_get(current, "presenting").unwrap_or(0) as Id;
        }
    }
    chain
}

fn action_matches(action: &PendingModal, chain: &[Id]) -> bool {
    match action {
        PendingModal::Present {
            presenter, controller, ..
        } => chain.contains(presenter) || chain.contains(controller),
        PendingModal::Dismiss { target, owner, .. } => chain.contains(owner) || chain.contains(target),
    }
}

/// Takes the oldest queued modal action targeting `controller`, `owner`, or an ancestor presenter.
pub(super) fn take_pending_modal(controller: Id, owner: Id) -> Option<PendingModal> {
    let chain = presenting_chain(controller, owner);
    let mut queue = PENDING_MODALS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let index = queue.iter().position(|action| action_matches(action, &chain))?;
    Some(queue.remove(index))
}

/// Takes a queued dismissal targeting `controller`, `owner`, or an ancestor presenter, if any.
pub(super) fn take_pending_dismiss(controller: Id, owner: Id) -> Option<PendingModal> {
    let chain = presenting_chain(controller, owner);
    let mut queue = PENDING_MODALS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let index = queue
        .iter()
        .position(|action| matches!(action, PendingModal::Dismiss { .. }) && action_matches(action, &chain))?;
    Some(queue.remove(index))
}

/// Drops any queued modal actions associated with `controllers` (e.g. when tearing down a window).
pub(super) fn cancel_pending_modals(controllers: &[Id]) {
    let dropped: Vec<PendingModal> = {
        let mut queue = PENDING_MODALS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (drop_list, keep_list) = std::mem::take(&mut *queue)
            .into_iter()
            .partition(|action| action_matches(action, controllers));
        *queue = keep_list;
        drop_list
    };
    for action in dropped {
        release_pending_modal(action);
    }
}

/// Releases retained controllers and any uninvoked completion block held by a dropped queued action.
pub(super) fn release_pending_modal(action: PendingModal) {
    match action {
        PendingModal::Present {
            source,
            presenter,
            controller,
            copied_completion,
            ..
        } => {
            release_copied_block(copied_completion);
            counted::release(controller);
            counted::release(presenter);
            counted::release(source);
        }
        PendingModal::Dismiss {
            target,
            owner,
            copied_completion,
            ..
        } => {
            release_copied_block(copied_completion);
            counted::release(owner);
            counted::release(target);
        }
    }
}

/// Reports whether a modal presentation or dismissal animation is active in `window`.
///
/// While active, UIKit's transition view blocks new touches in that window.
pub fn modal_transition_running(window: Id) -> bool {
    let is_running = MODAL_ENDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|end| end.window == window);
    is_running || presenting::blocks_touches(window)
}

/// Schedules a zero-argument completion block after `seconds` (or next run-loop turn if `0`).
pub(in crate::apple::screens) fn complete_after(seconds: f64, completion: usize) {
    if completion == 0 {
        return;
    }
    let block = mach::block_copy(completion as *mut _) as usize;
    if seconds > 0.0 {
        run_loop::post_after(
            seconds,
            Box::new(move || {
                let header = block as *const BlockHeader;
                let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*header).invoke) };
                invoke(block);
                mach::block_release(block as *mut _);
            }),
        );
    } else {
        // A main-queue block; our copy goes once it ran (UIViewControllerAction's copy + autorelease).
        run_loop::post(run_loop::Work::Queue(Box::new(move || {
            unsafe { mach::call_block(block) };
            mach::block_release(block as *mut _);
        })));
    }
}

/// Runs a copied zero-argument completion block and releases the copy.
pub(super) fn call_copied_block(block: usize) {
    if block != 0 {
        unsafe { mach::call_block(block) };
        mach::block_release(block as *mut _);
    }
}

/// Completes any still-running modal transition for `controller` before a new one starts.
pub(super) fn modal_begin(controller: Id) {
    let older: Vec<ModalEnd> = {
        let mut ends = MODAL_ENDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (older, rest) = std::mem::take(&mut *ends)
            .into_iter()
            .partition(|end| end.controller == controller);
        *ends = rest;
        older
    };
    for older in older {
        (older.end)();
    }
}

/// Schedules `end` to run after `seconds` while marking `owner` busy and blocking `window` touches.
pub(super) fn modal_end_after(controller: Id, owner: Id, window: Id, seconds: f64, end: Box<dyn FnOnce() + Send>) {
    let number = MODAL_COUNT.fetch_add(1, Ordering::Relaxed);
    MODAL_ENDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(ModalEnd {
            controller,
            owner,
            window,
            number,
            end,
        });
    run_loop::post_after(
        seconds,
        Box::new(move || {
            let end = {
                let mut ends = MODAL_ENDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                ends.iter()
                    .position(|end| end.number == number)
                    .map(|index| ends.remove(index).end)
            };
            if let Some(end) = end {
                end();
            }
        }),
    );
}

pub(super) fn modal_busy(owner: Id) -> bool {
    MODAL_ENDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|end| end.owner == owner)
}

/// Returns UIKit's default modal transition duration for `controller`'s `modalTransitionStyle`.
pub(super) fn modal_seconds(controller: Id) -> f64 {
    match runtime::send(controller, "modalTransitionStyle", &[]) as isize {
        MODAL_STYLE_FLIP_HORIZONTAL => MODAL_DURATION_FLIP,
        MODAL_STYLE_PARTIAL_CURL => MODAL_DURATION_CURL,
        _ => MODAL_DURATION_DEFAULT,
    }
}

/// Runs the entry or exit animation for a presented view according to `modalTransitionStyle`.
///
/// Cover-vertical slides the view to or from one screen height below; flip, cross-dissolve,
/// and partial curl attach a `CATransition` to the enclosing window's layer.
pub(super) fn modal_motion(controller: Id, view: Id, seconds: f64, off: bool) {
    let style = runtime::send(controller, "modalTransitionStyle", &[]);
    if style != MODAL_STYLE_COVER_VERTICAL {
        let transition = match (style, off) {
            (1, false) => 2,
            (1, true) => 1,
            (3, false) => 3,
            (3, true) => 4,
            _ => 5,
        };
        let window = window_of(view);
        if window != 0 {
            add_view_transition(view_layer(window, 0), transition, seconds, view_curve(0));
        }
        if off && view_state(view).superview != 0 {
            take_out(view);
        }
        return;
    }
    // One screen height down on screen, in window points (an old app's window is turned).
    let (_, high, _) = screen_points();
    let back = window_turn().and_then(geometry::invert).unwrap_or(IDENTITY);
    let (start_x, start_y) = geometry::apply(back, 0.0, 0.0);
    let (end_x, end_y) = geometry::apply(back, 0.0, high);
    let center = view_center(view, 0);
    let below = Point {
        x: center.x + end_x - start_x,
        y: center.y + end_y - start_y,
    };
    let from = if off {
        view_set_center(view, 0, below);
        center
    } else {
        below
    };
    let layer = view_layer(view, 0);
    animation::animate_view_change(
        layer,
        "position",
        Value::Point(from),
        view_timing(seconds, 0.0, 0).timing,
    );
}

pub(super) fn overlay_seconds(animated: bool) -> f64 {
    if animated {
        OVERLAY_SECONDS
    } else {
        0.0
    }
}
