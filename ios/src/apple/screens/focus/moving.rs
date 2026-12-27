//! Changing which item has the focus: what is asked, what is told, the ring, and choosing.
//!
//! Used by `super::{key, system}`. Uses `super::items`, `screens::{controls, views}`, `graphics`,
//! `core_data::{collections, foundation}`, `shared`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: the state, a key press, the update, asking and telling, the ring, scrolling,
//! and choosing.

use std::sync::{Mutex, MutexGuard};

use super::items::{self, holder, is_kind, Item};
use super::Press;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::surfaces::corners::rounded_path;
use crate::apple::screens::views::{first_responder_for, key_window, next_responder};
use crate::apple::shared::asking::ask;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

/// How long what is animated with a focus change takes.
pub(super) const SECONDS: f64 = 0.2;
const RING_WIDTH: f64 = 3.0;
/// How far outside its item the ring is drawn.
const RING_OUTSET: f64 = 2.0;
const DEEPEST: usize = 64;
/// `UIControlEventTouchUpInside` and `UIControlEventPrimaryActionTriggered`.
const CHOSEN_EVENTS: usize = 1 << 6 | 1 << 13;

#[derive(Default)]
struct State {
    /// The focused view, held.
    focused: Id,
    /// The ring's layer, held.
    ring: Id,
    /// A key has been pressed, so there is a focus system.
    used: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    focused: 0,
    ring: 0,
    used: false,
});

/// The blocks a focus change's listeners asked to have animated with it, and those for after.
#[derive(Default)]
pub(super) struct Asked {
    /// Each with whether it takes the animation's context.
    pub(super) animations: Vec<(usize, bool)>,
    pub(super) completions: Vec<usize>,
}

pub(super) static ASKED: Mutex<Asked> = Mutex::new(Asked {
    animations: Vec::new(),
    completions: Vec::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn used() -> bool {
    state().used
}

/// The focused view, forgotten once it has left the screen.
pub(super) fn focused() -> Id {
    let view = state().focused;
    if view != 0 && runtime::send(view, "window", &[]) == 0 {
        drop_focus();
        return 0;
    }
    view
}

fn drop_focus() {
    let mut state = state();
    let (view, ring) = (std::mem::take(&mut state.focused), std::mem::take(&mut state.ring));
    drop(state);
    if ring != 0 {
        runtime::send(ring, "removeFromSuperlayer", &[]);
        runtime::send(ring, "release", &[]);
    }
    if view != 0 {
        runtime::send(view, "release", &[]);
    }
}

// ----- A key press -----

fn is_text(view: Id) -> bool {
    view != 0 && (is_kind(view, "UITextField") || is_kind(view, "UITextView"))
}

fn heading(press: Press) -> usize {
    match press {
        Press::Up => 1,
        Press::Down => 1 << 1,
        Press::Left => 1 << 2,
        Press::Right => 1 << 3,
        Press::Next => 1 << 4,
        Press::Previous => 1 << 5,
        Press::Select => 0,
    }
}

/// The view a focus guide leads to.
fn through(guide: Id) -> Id {
    let list = runtime::send(guide, "preferredFocusEnvironments", &[]);
    if list != 0 {
        for environment in collections::array_items(list) {
            let found = items::preferred_in(environment, 0);
            if found != 0 {
                return found;
            }
        }
    }
    items::preferred_in(runtime::send(guide, "preferredFocusedView", &[]), 0)
}

pub(super) fn pressed(press: Press) {
    state().used = true;
    let found = items::all_in(items::top_view());
    let mut now = focused();
    if now != 0 && !found.iter().any(|item| item.view == now) {
        drop_focus();
        now = 0;
    }
    if press == Press::Select {
        if now != 0 {
            choose(now);
        }
        return;
    }
    // While text is being typed the arrows move through the text.
    let arrow = !matches!(press, Press::Next | Press::Previous);
    if arrow && is_text(first_responder_for(key_window()).0) {
        return;
    }
    if now == 0 {
        let root = runtime::send(key_window(), "rootViewController", &[]);
        let first = match items::preferred_in(root, 0) {
            0 => found.iter().find(|item| item.view != 0).map_or(0, |item| item.view),
            view => view,
        };
        update(first, heading(press));
        return;
    }
    let Some(from) = found.iter().find(|item| item.view == now).map(|item| item.place) else {
        return;
    };
    let others: Vec<Item> = found.iter().filter(|item| item.view != now).copied().collect();
    let next = match press {
        Press::Next | Press::Previous => items::next_group(&found, now, press),
        _ => items::beyond(&others, from, press),
    };
    match next {
        Some(item) if item.guide != 0 => update(through(item.guide), heading(press)),
        Some(item) => update(item.view, heading(press)),
        None => tell_failure(now, heading(press)),
    }
}

// ----- The update -----

fn context(previous: Id, next: Id, heading: usize) -> Id {
    let around = holder(next).or_else(|| holder(previous));
    let class = match around {
        Some((_, _, true)) => "UITableViewFocusUpdateContext",
        Some((_, _, false)) => "UICollectionViewFocusUpdateContext",
        None => "UIFocusUpdateContext",
    };
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    for (key, value) in [
        ("previouslyFocusedItem", previous),
        ("previouslyFocusedView", previous),
        ("nextFocusedItem", next),
        ("nextFocusedView", next),
    ] {
        property_set(made, key, value as u64);
    }
    property_set(made, "focusHeading", heading as u64);
    for (key, view) in [("previouslyFocusedIndexPath", previous), ("nextFocusedIndexPath", next)] {
        if let Some((_, path, _)) = holder(view) {
            property_set_object(made, key, path);
        }
    }
    runtime::send(made, "autorelease", &[])
}

/// A view and everything that answers for it, out to the application's delegate.
fn chain(view: Id) -> Vec<Id> {
    let mut found = Vec::new();
    let mut current = view;
    while current != 0 && found.len() < DEEPEST && !found.contains(&current) {
        found.push(current);
        current = next_responder(current);
    }
    found
}

fn around_both(previous: Id, next: Id) -> Vec<Id> {
    let mut all = chain(next);
    for other in chain(previous) {
        if !all.contains(&other) {
            all.push(other);
        }
    }
    all
}

/// The delegate of a list whose rows the focus is on or leaves, with the list's message.
fn list_delegates(previous: Id, next: Id, message: &str) -> Vec<(Id, Id, String)> {
    let mut found: Vec<(Id, Id, String)> = Vec::new();
    for view in [next, previous] {
        let Some((around, _, table)) = holder(view) else {
            continue;
        };
        let delegate = runtime::send(around, "delegate", &[]);
        let asks = format!("{}:{message}", if table { "tableView" } else { "collectionView" });
        let known = found.iter().any(|(list, _, _)| *list == around);
        if !known && delegate != 0 && runtime::responds(delegate, &asks) {
            found.push((around, delegate, asks));
        }
    }
    found
}

fn agreed(previous: Id, next: Id, context: Id) -> bool {
    let message = "shouldUpdateFocusInContext:";
    let views = around_both(previous, next)
        .into_iter()
        .filter(|&object| runtime::responds(object, message))
        .all(|object| runtime::send(object, message, &[context]) & 0xFF != 0);
    views
        && list_delegates(previous, next, message)
            .into_iter()
            .all(|(list, delegate, asks)| runtime::send(delegate, &asks, &[list, context]) & 0xFF != 0)
}

/// Moves the focus to `next`, when everything around agrees.
pub(super) fn update(next: Id, heading: usize) {
    let previous = focused();
    if next == 0 || next == previous {
        return;
    }
    let context = context(previous, next, heading);
    if !agreed(previous, next, context) {
        return;
    }
    runtime::send(next, "retain", &[]);
    runtime::send(previous, "retain", &[]);
    drop_focus();
    state().focused = next;
    if is_text(previous) && first_responder_for(key_window()).0 == previous {
        runtime::send(previous, "resignFirstResponder", &[]);
    }
    draw_ring(next);
    tell(previous, next, context);
    scroll_to_show(next);
    follow_with_selection(next);
    runtime::send(previous, "release", &[]);
}

fn notify(name: &str, context: Id, coordinator: Id) {
    let mut pairs = vec![(string::hand_out("UIFocusUpdateContextKey"), context)];
    if coordinator != 0 {
        pairs.push((string::hand_out("UIFocusUpdateAnimationCoordinatorKey"), coordinator));
    }
    let info = collections::dictionary_from(&pairs);
    let system = runtime::send(
        runtime::class_named("UIFocusSystem"),
        "focusSystemForEnvironment:",
        &[0],
    );
    foundation::post(name, system, info);
}

fn tell_failure(now: Id, heading: usize) {
    notify("UIFocusMovementDidFailNotification", context(now, 0, heading), 0);
}

fn tell(previous: Id, next: Id, context: Id) {
    let coordinator = runtime::send(runtime::class_named("UIFocusAnimationCoordinator"), "alloc", &[]);
    let coordinator = runtime::send(coordinator, "init", &[]);
    let message = "didUpdateFocusInContext:withAnimationCoordinator:";
    for object in around_both(previous, next) {
        if runtime::responds(object, message) {
            runtime::send(object, message, &[context, coordinator]);
        }
    }
    for (list, delegate, asks) in list_delegates(previous, next, message) {
        runtime::send(delegate, &asks, &[list, context, coordinator]);
    }
    notify("UIFocusDidUpdateNotification", context, coordinator);
    animate(coordinator);
}

fn run_block(block: usize, argument: Id) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, argument);
    mach::block_release(block as *mut BlockHeader);
}

fn animate(coordinator: Id) {
    let Asked {
        animations,
        completions,
    } = std::mem::take(&mut *ASKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    if !animations.is_empty() {
        let together = mach::closure_block(Box::new(move || {
            for (block, takes_context) in animations {
                run_block(block, if takes_context { coordinator } else { 0 });
            }
        }));
        let class = runtime::class_named("UIView");
        let selector = runtime::sel("animateWithDuration:animations:");
        if let Some(found) = runtime::imp_for(class, selector) {
            let animate: extern "C" fn(Id, Sel, f64, usize) = unsafe { std::mem::transmute(found) };
            animate(class, selector, SECONDS, together);
        }
        mach::block_release(together as *mut BlockHeader);
    }
    crate::apple::core_data::run_loop::post_after(
        SECONDS,
        Box::new(move || {
            for block in completions {
                run_block(block, 0);
            }
            runtime::send(coordinator, "release", &[]);
        }),
    );
}

// ----- The ring -----

/// Draws the focus halo round a view, unless the program gave it no effect.
pub(super) fn draw_ring(view: Id) {
    let mut held = state();
    let old = std::mem::take(&mut held.ring);
    drop(held);
    if old != 0 {
        runtime::send(old, "removeFromSuperlayer", &[]);
        runtime::send(old, "release", &[]);
    }
    let effect = property_get(view, "focusEffect");
    if effect == Some(0) {
        return;
    }
    let ring = runtime::send(runtime::class_named("CAShapeLayer"), "alloc", &[]);
    let ring = runtime::send(ring, "init", &[]);
    let path = match effect.map(|effect| property_get(effect as Id, "haloPath").unwrap_or(0) as Id) {
        Some(path) if path != 0 => path,
        _ => {
            let bounds = ask::<Rect>(view, "bounds");
            let layer = runtime::send(view, "layer", &[]);
            let radius = ask::<f64>(layer, "cornerRadius") + RING_OUTSET + RING_WIDTH / 2.0;
            let outset = RING_OUTSET + RING_WIDTH / 2.0;
            let around = Rect::new(
                bounds.origin.x - outset,
                bounds.origin.y - outset,
                bounds.size.width + 2.0 * outset,
                bounds.size.height + 2.0 * outset,
            );
            rounded_path(around, [radius; 4])
        }
    };
    let tint = runtime::send(view, "tintColor", &[]);
    runtime::send(ring, "setPath:", &[runtime::send(path, "CGPath", &[])]);
    runtime::send(ring, "setFillColor:", &[0]);
    runtime::send(ring, "setStrokeColor:", &[runtime::send(tint, "CGColor", &[])]);
    send_struct(ring, "setLineWidth:", RING_WIDTH);
    send_struct(ring, "setZPosition:", 1000.0_f64);
    runtime::send(runtime::send(view, "layer", &[]), "addSublayer:", &[ring]);
    state().ring = ring;
}

// ----- Scrolling and choosing -----

fn scroll_to_show(view: Id) {
    let mut current = runtime::send(view, "superview", &[]);
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        if is_kind(current, "UIScrollView") {
            let place = items::rect_in(view, ask::<Rect>(view, "bounds"), current);
            let selector = runtime::sel("scrollRectToVisible:animated:");
            if let Some(found) = runtime::imp_for(current, selector) {
                let scroll: extern "C" fn(Id, Sel, Rect, u8) = unsafe { std::mem::transmute(found) };
                scroll(current, selector, place, 1);
            }
        }
        current = runtime::send(current, "superview", &[]);
    }
}

fn follow_with_selection(view: Id) {
    let Some((around, path, table)) = holder(view) else {
        return;
    };
    let mut follows = runtime::send(around, "selectionFollowsFocus", &[]) & 0xFF != 0;
    let delegate = runtime::send(around, "delegate", &[]);
    let asks = if table {
        "tableView:selectionFollowsFocusForRowAtIndexPath:"
    } else {
        "collectionView:selectionFollowsFocusForItemAtIndexPath:"
    };
    if delegate != 0 && runtime::responds(delegate, asks) {
        follows = runtime::send(delegate, asks, &[around, path]) & 0xFF != 0;
    }
    if follows {
        runtime::send(around, "_chooseFocused:", &[path]);
    }
}

/// What Return or a controller's A button does to the focused item.
fn choose(view: Id) {
    if let Some((around, path, _)) = holder(view) {
        runtime::send(around, "_chooseFocused:", &[path]);
    } else if is_text(view) {
        runtime::send(view, "becomeFirstResponder", &[]);
    } else if is_kind(view, "UIControl") {
        runtime::send(view, "sendActionsForControlEvents:", &[CHOSEN_EVENTS]);
    } else {
        runtime::send(view, "accessibilityActivate", &[]);
    }
}
