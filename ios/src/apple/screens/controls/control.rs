//! `UIControl` target/action dispatch, per-state storage, and touch-tracking lifecycle.
//!
//! Used by `screens::typing` (`control_touches_ended`, `listens_for`, `send_actions`),
//! `screens::pickers`, and sibling modules (`buttons`, `button_layout`, `alerts`, `tables`,
//! `collections`).
//!
//! Uses `super::{helpers, labels}`, `core_data::run_loop`, `graphics::geometry`,
//! `screens::{touch, typing, views}`, `services::extras`, `shared::{counted, object, properties}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: control event constants and state tables, `Target` type, crate-internal
//! action/touch entry points, sibling state/registration helpers, and `UIControl` handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{frame_of, get_flag, get_float, set_float, super_init_frame, view_class};
use super::labels;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::touch;
use crate::apple::screens::views::{first_responder_for, next_responder, pass_touch};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const TOUCH_DOWN: usize = 1;
const TOUCH_DOWN_REPEAT: usize = 1 << 1;
const TOUCH_DRAG_INSIDE: usize = 1 << 2;
const TOUCH_DRAG_OUTSIDE: usize = 1 << 3;
const TOUCH_DRAG_ENTER: usize = 1 << 4;
const TOUCH_DRAG_EXIT: usize = 1 << 5;
pub(super) const TOUCH_UP_INSIDE: usize = 1 << 6;
const TOUCH_UP_OUTSIDE: usize = 1 << 7;
pub(super) const TOUCH_CANCEL: usize = 1 << 8;

/// How far outside its bounds a finger still counts as inside a control (UIKit's margin).
const TOUCH_MARGIN: f64 = 70.0;
/// Minimum visual press duration in seconds so even a quick tap shows as highlighted.
const MIN_PRESS: f64 = 0.12;
const MAX_RESPONDER_DEPTH: usize = 256;
const STATE_HIGHLIGHTED: usize = 1;
const STATE_DISABLED: usize = 2;
const STATE_SELECTED: usize = 4;

static TARGETS: Mutex<Option<HashMap<Id, Vec<Target>>>> = Mutex::new(None);
/// Values a control keeps per state (button titles, images, colours).
static STATE_VALUES: Mutex<Option<HashMap<(Id, &'static str, usize), Id>>> = Mutex::new(None);

/// A registered target/action entry and its subscribed `UIControlEvents` bitmask.
pub(super) struct Target {
    pub(super) target: Id,
    pub(super) action: Sel,
    pub(super) events: usize,
}

/// Reports whether any target on `this` listens for one of `events`.
pub(crate) fn listens_for(this: Id, events: usize) -> bool {
    TARGETS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&this))
        .is_some_and(|list| list.iter().any(|entry| entry.events & events != 0))
}

/// The messages `target` gets from `this` for one of `events`.
pub(super) fn actions_of(this: Id, target: Id, events: usize) -> Vec<Sel> {
    TARGETS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|list| {
            list.iter()
                .filter(|entry| entry.target == target && entry.events & events != 0)
                .map(|entry| entry.action)
                .collect()
        })
        .unwrap_or_default()
}

/// Everything `this` tells its targets: target, message and events, in the order they were added.
pub(super) fn targets_of(this: Id) -> Vec<(Id, Sel, usize)> {
    let table = TARGETS.lock().unwrap();
    let list = table.as_ref().and_then(|table| table.get(&this));
    list.into_iter()
        .flatten()
        .map(|entry| (entry.target, entry.action, entry.events))
        .collect()
}

/// Sends every target/action matching `events` through `-sendAction:to:forEvent:`.
///
/// A menu that opens from the control takes its touches first.
pub(crate) fn send_actions(this: Id, events: usize, event: Id) {
    if super::menus::control_event(this, events, event) && events & (TOUCH_UP_INSIDE | TOUCH_UP_OUTSIDE) != 0 {
        return;
    }
    let calls: Vec<(Id, Sel)> = TARGETS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|list| {
            list.iter()
                .filter(|entry| entry.events & events != 0)
                .map(|entry| (entry.target, entry.action))
                .collect()
        })
        .unwrap_or_default();
    for (target, action) in calls {
        runtime::send(this, "sendAction:to:forEvent:", &[action, target, event]);
    }
}

/// Handles `UIControl`'s `-touchesEnded:withEvent:` in UIKit's exact order.
///
/// Calls `-endTrackingWithTouch:withEvent:`, clears tracking, fires `TouchUpInside`/`Outside`
/// while still pressed, then unhighlights immediately or after `MIN_PRESS` for quick taps.
pub(crate) extern "C" fn control_touches_ended(this: Id, _: Sel, touches: Id, event: Id) {
    if !is_tracking(this) {
        pass_on(this, "touchesEnded:withEvent:", touches, event);
        return;
    }
    let touch_object = runtime::send(touches, "anyObject", &[]);
    let inside = touch_object != 0 && finger_inside(this, touch_object, event);
    let now = run_loop::media_time();
    // When the press counts from: a quick one shows for MIN_PRESS from there.
    let pressed_since = if get_flag(this, "highlighted", false) {
        let down = get_float(this, "downTime", now);
        (now - down < MIN_PRESS).then_some(down)
    } else if inside {
        // Pressed again for the touch's end (a subclass let go of it), shown for MIN_PRESS.
        set_pressed(this, true);
        Some(now)
    } else {
        None
    };
    if get_flag(this, "touchInside", false) != inside {
        property_set(this, "touchInside", inside as u64);
        send_actions(this, if inside { TOUCH_DRAG_ENTER } else { TOUCH_DRAG_EXIT }, event);
    }
    runtime::send(this, "endTrackingWithTouch:withEvent:", &[touch_object, event]);
    runtime::send(this, "setTracking:", &[0]);
    send_actions(this, if inside { TOUCH_UP_INSIDE } else { TOUCH_UP_OUTSIDE }, event);
    match pressed_since {
        Some(since) if now - since < MIN_PRESS => {
            let selector = runtime::sel("performSelector:withObject:afterDelay:");
            if let Some(imp) = runtime::imp_for(this, selector) {
                let function: extern "C" fn(Id, Sel, Sel, Id, f64) = unsafe { std::mem::transmute(imp) };
                function(
                    this,
                    selector,
                    runtime::sel("_unhighlight"),
                    0,
                    MIN_PRESS - (now - since),
                );
            }
        }
        _ => set_pressed(this, false),
    }
}

/// Registers the `UIControl` class and its target/action, state, and tracking methods.
pub(super) fn register() {
    let control = view_class("UIControl", "UIView");
    methods(
        control,
        &[
            ("initWithFrame:", control_init_with_frame as usize),
            ("addTarget:action:forControlEvents:", control_add_target as usize),
            ("removeTarget:action:forControlEvents:", control_remove_target as usize),
            ("allTargets", control_all_targets as usize),
            ("allControlEvents", control_all_events as usize),
            ("sendActionsForControlEvents:", control_send_actions as usize),
            ("sendAction:to:forEvent:", control_send_action as usize),
            ("isEnabled", labels::enabled_getter()),
            ("setEnabled:", control_set_enabled as usize),
            ("isSelected", control_selected as usize),
            ("setSelected:", control_set_selected as usize),
            ("isHighlighted", labels::highlighted_getter()),
            ("setHighlighted:", labels::highlighted_setter()),
            ("state", control_state_method as usize),
            ("isTracking", control_tracking as usize),
            ("setTracking:", control_set_tracking as usize),
            ("isTouchInside", control_touch_inside as usize),
            ("pointMostlyInside:withEvent:", control_point_mostly_inside as usize),
            ("touchesBegan:withEvent:", control_touches_began as usize),
            ("touchesMoved:withEvent:", control_touches_moved as usize),
            ("touchesEnded:withEvent:", control_touches_ended as usize),
            ("touchesCancelled:withEvent:", control_touches_cancelled as usize),
            ("beginTrackingWithTouch:withEvent:", control_begin_tracking as usize),
            ("continueTrackingWithTouch:withEvent:", control_begin_tracking as usize),
            ("endTrackingWithTouch:withEvent:", ignore_two_objects as usize),
            ("cancelTrackingWithEvent:", control_cancel_tracking as usize),
            ("_unhighlight", control_unhighlight as usize),
            ("hitTest:withEvent:", control_hit_test as usize),
            ("contentHorizontalAlignment", control_horizontal as usize),
            ("setContentHorizontalAlignment:", control_set_horizontal as usize),
            ("contentVerticalAlignment", control_vertical as usize),
            ("setContentVerticalAlignment:", control_set_vertical as usize),
        ],
    );
}

/// Stores an unretained per-state value for `this` under `(key, state)`.
pub(super) fn state_set(this: Id, key: &'static str, state: usize, value: Id) {
    STATE_VALUES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert((this, key, state), value);
}

/// Stores a retained per-state object for `this` until replaced or cleared with nil.
pub(super) fn state_set_kept(this: Id, key: &'static str, state: usize, value: Id) {
    counted::retain(value);
    let old = {
        let mut values = STATE_VALUES.lock().unwrap();
        let values = values.get_or_insert_with(HashMap::new);
        if value == 0 {
            values.remove(&(this, key, state))
        } else {
            values.insert((this, key, state), value)
        }
    };
    // Outside the lock: letting go may clean the object up.
    if let Some(old) = old {
        counted::release(old);
    }
}

/// Stores a copied, retained per-state object for `this` until replaced or cleared with nil.
pub(super) fn state_set_copied(this: Id, key: &'static str, state: usize, value: Id) {
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    state_set_kept(this, key, state, copy);
    counted::release(copy);
}

/// Returns the per-state value for `state`, falling back to normal state `0`.
pub(super) fn state_get(this: Id, key: &'static str, state: usize) -> Id {
    let values = STATE_VALUES.lock().unwrap();
    let Some(values) = values.as_ref() else { return 0 };
    values
        .get(&(this, key, state))
        .or_else(|| values.get(&(this, key, 0)))
        .copied()
        .unwrap_or(0)
}

/// Reports whether `control` keeps an object under `key` for any state.
pub(super) fn has_any(control: Id, key: &'static str) -> bool {
    let values = STATE_VALUES.lock().unwrap();
    values
        .iter()
        .flatten()
        .any(|(&(owner, name, _), &value)| owner == control && name == key && value != 0)
}

/// Reports whether `button` keeps its own value under `key` for `state`.
pub(super) fn has_own(button: Id, key: &'static str, state: usize) -> bool {
    STATE_VALUES
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|values| values.contains_key(&(button, key, state)))
}

/// Removes all state entries for `button` and returns any retained per-state objects.
pub(super) fn take_kept_state_values(button: Id) -> Vec<Id> {
    let mut values = STATE_VALUES.lock().unwrap();
    let mut kept = Vec::new();
    if let Some(values) = values.as_mut() {
        values.retain(|&(owner, key, _), &mut value| {
            if owner != button {
                return true;
            }
            if matches!(
                key,
                "image" | "backgroundImage" | "preferredSymbolConfiguration" | "titleColor" | "attributedTitle"
            ) || key.starts_with("slider")
            {
                kept.push(value);
            }
            false
        });
    }
    kept
}

/// Computes `UIControlState` bitmask from highlighted, enabled, and selected flags.
pub(super) fn control_state(this: Id) -> usize {
    let mut state = 0;
    if get_flag(this, "highlighted", false) {
        state |= STATE_HIGHLIGHTED;
    }
    if !get_flag(this, "enabled", true) {
        state |= STATE_DISABLED;
    }
    if get_flag(this, "selected", false) {
        state |= STATE_SELECTED;
    }
    state
}

/// Adds `events` to an existing target/action pair or appends a new entry.
pub(super) fn targets_add(list: &mut Vec<Target>, target: Id, action: Sel, events: usize) {
    match list
        .iter_mut()
        .find(|entry| entry.target == target && entry.action == action)
    {
        Some(existing) => existing.events |= events,
        None => list.push(Target { target, action, events }),
    }
}

/// Removes `events` from matching target/action entries, pruning empty ones.
///
/// A nil `target` or NULL `action` matches every target or action respectively.
pub(super) fn targets_remove(list: &mut Vec<Target>, target: Id, action: Sel, events: usize) {
    for entry in list.iter_mut() {
        if (target == 0 || entry.target == target) && (action == 0 || entry.action == action) {
            entry.events &= !events;
        }
    }
    list.retain(|entry| entry.events != 0);
}

/// Updates `UIControl`'s `enabled` flag and marks the control for display when it changes.
pub(super) extern "C" fn control_set_enabled(this: Id, _: Sel, enabled: u8) {
    let changed = get_flag(this, "enabled", true) != (enabled != 0);
    property_set(this, "enabled", (enabled != 0) as u64);
    if changed {
        runtime::send(this, "setNeedsDisplay", &[]);
    }
}

/// Forwards `contentHorizontalAlignment` updates from `UIButton` to `UIControl`.
pub(super) fn set_horizontal_alignment(this: Id, selector: Sel, value: isize) {
    control_set_horizontal(this, selector, value);
}

/// Forwards `contentVerticalAlignment` updates from `UIButton` to `UIControl`.
pub(super) fn set_vertical_alignment(this: Id, selector: Sel, value: isize) {
    control_set_vertical(this, selector, value);
}

/// Returns the shared `isSelected` getter pointer for table and collection cells.
pub(super) fn selected_getter() -> usize {
    control_selected as usize
}

define_property!(control_selected, control_set_selected, "selected", bool, false);
define_property!(
    control_horizontal,
    control_set_horizontal,
    "contentHorizontalAlignment",
    isize,
    0
);
define_property!(
    control_vertical,
    control_set_vertical,
    "contentVerticalAlignment",
    isize,
    0
);

extern "C" fn control_add_target(this: Id, _: Sel, target: Id, action: Sel, events: usize) {
    note_named(target);
    let mut targets = TARGETS.lock().unwrap();
    targets_add(
        targets.get_or_insert_with(HashMap::new).entry(this).or_default(),
        target,
        action,
        events,
    );
}

extern "C" fn control_remove_target(this: Id, _: Sel, target: Id, action: Sel, events: usize) {
    if let Some(list) = TARGETS.lock().unwrap().get_or_insert_with(HashMap::new).get_mut(&this) {
        targets_remove(list, target, action, events);
    }
}

fn find_action_receiver(start: Id, name: &str) -> Id {
    let mut current = start;
    for _ in 0..MAX_RESPONDER_DEPTH {
        if current == 0 {
            break;
        }
        if runtime::responds(current, name) {
            return current;
        }
        current = next_responder(current);
    }
    0
}

/// Sends an action directly to `target`, or walks from the active first responder then `sender`.
fn send_action(sender: Id, action: Sel, target: Id, event: Id) {
    let name = lock().sel_name(action);
    let mut receiver = target;
    let mut retained_first = 0;
    if receiver == 0 {
        // Check the window's active first responder first (for bar buttons and global actions),
        // then fall back to the sender's own responder chain.
        let (first, retained) = first_responder_for(sender);
        if retained {
            retained_first = first;
        }
        if first != 0 {
            receiver = find_action_receiver(first, &name);
        }
        if receiver == 0 {
            receiver = find_action_receiver(sender, &name);
        }
    }
    if receiver != 0 {
        runtime::send(receiver, &name, &[sender, event]);
    }
    if retained_first != 0 {
        counted::release(retained_first);
    }
}

extern "C" fn control_all_targets(this: Id, _: Sel) -> Id {
    let targets: Vec<Id> = TARGETS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|list| {
            list.iter()
                .map(|entry| entry.target)
                .filter(|&target| target != 0)
                .collect()
        })
        .unwrap_or_default();
    extras::set_autoreleased(&targets)
}

extern "C" fn control_all_events(this: Id, _: Sel) -> usize {
    TARGETS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|list| list.iter().fold(0, |mask, entry| mask | entry.events))
        .unwrap_or(0)
}

extern "C" fn control_send_actions(this: Id, _: Sel, events: usize) {
    send_actions(this, events, 0);
}

extern "C" fn control_send_action(this: Id, _: Sel, action: Sel, target: Id, event: Id) {
    send_action(this, action, target, event);
}

extern "C" fn control_tracking(this: Id, _: Sel) -> bool {
    get_flag(this, "tracking", false)
}

extern "C" fn control_touch_inside(this: Id, _: Sel) -> bool {
    get_flag(this, "touchInside", false)
}

extern "C" fn control_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    this
}

extern "C" fn control_state_method(this: Id, _: Sel) -> usize {
    control_state(this)
}

/// Calls a boolean touch-tracking hook through the control's dynamic implementation.
fn ask_tracking(this: Id, name: &str, touch_object: Id, event: Id) -> bool {
    let selector = runtime::sel(name);
    match runtime::imp_for(this, selector) {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel, Id, Id) -> bool = unsafe { std::mem::transmute(imp) };
            function(this, selector, touch_object, event)
        }
        None => true,
    }
}

/// Tests whether `at` lies within the control's bounds expanded by `TOUCH_MARGIN`.
extern "C" fn control_point_mostly_inside(this: Id, _: Sel, at: Point, _event: Id) -> bool {
    let size = frame_of(this).size;
    at.x >= -TOUCH_MARGIN
        && at.y >= -TOUCH_MARGIN
        && at.x < size.width + TOUCH_MARGIN
        && at.y < size.height + TOUCH_MARGIN
}

/// Checks whether `touch_object` is inside `this` via `-pointMostlyInside:withEvent:`.
fn finger_inside(this: Id, touch_object: Id, event: Id) -> bool {
    let at = touch::location_in(touch_object, this);
    let selector = runtime::sel("pointMostlyInside:withEvent:");
    match runtime::imp_for(this, selector) {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel, Point, Id) -> bool = unsafe { std::mem::transmute(imp) };
            function(this, selector, at, event)
        }
        None => control_point_mostly_inside(this, selector, at, event),
    }
}

fn set_pressed(this: Id, pressed: bool) {
    if get_flag(this, "highlighted", false) != pressed {
        runtime::send(this, "setHighlighted:", &[pressed as usize]);
    }
}

fn is_tracking(this: Id) -> bool {
    runtime::send(this, "isTracking", &[]) & 0xFF != 0
}

fn set_tracking(this: Id, tracking: bool) {
    property_set(this, "tracking", tracking as u64);
}

/// Reports whether `this` is enabled and accepts user interaction.
fn should_track(this: Id) -> bool {
    runtime::send(this, "isEnabled", &[]) & 0xFF != 0
        && runtime::send(this, "isUserInteractionEnabled", &[]) & 0xFF != 0
}

/// Forwards an unhandled touch event up the responder chain.
fn pass_on(this: Id, name: &'static str, touches: Id, event: Id) {
    pass_touch(this, name, touches, event);
}

/// Handles `UIControl`'s `-touchesBegan:withEvent:`.
///
/// Begins tracking only if `-beginTrackingWithTouch:withEvent:` returns `YES`, then highlights
/// the control and sends `TouchDown` (plus `TouchDownRepeat` on multi-tap).
extern "C" fn control_touches_began(this: Id, _: Sel, touches: Id, event: Id) {
    if !should_track(this) {
        pass_on(this, "touchesBegan:withEvent:", touches, event);
        return;
    }
    let touch_object = runtime::send(touches, "anyObject", &[]);
    if touch_object == 0 {
        return;
    }
    let tracking = ask_tracking(this, "beginTrackingWithTouch:withEvent:", touch_object, event);
    runtime::send(this, "setTracking:", &[tracking as usize]);
    if !is_tracking(this) {
        return;
    }
    // A press that is still being let go of (its quick unhighlight pending) starts again.
    cancel_unhighlight(this);
    property_set(this, "touchInside", 1);
    set_float(this, "downTime", run_loop::media_time());
    set_pressed(this, true);
    let repeat = if runtime::send(touch_object, "tapCount", &[]) >= 2 {
        TOUCH_DOWN_REPEAT
    } else {
        0
    };
    send_actions(this, TOUCH_DOWN | repeat, event);
}

/// Handles `UIControl`'s `-touchesMoved:withEvent:`, updating highlight and drag events.
extern "C" fn control_touches_moved(this: Id, _: Sel, touches: Id, event: Id) {
    if !is_tracking(this) {
        pass_on(this, "touchesMoved:withEvent:", touches, event);
        return;
    }
    let touch_object = runtime::send(touches, "anyObject", &[]);
    if touch_object == 0 {
        return;
    }
    let going_on = ask_tracking(this, "continueTrackingWithTouch:withEvent:", touch_object, event);
    runtime::send(this, "setTracking:", &[going_on as usize]);
    if !is_tracking(this) {
        return;
    }
    let was_inside = get_flag(this, "touchInside", false);
    let inside = finger_inside(this, touch_object, event);
    property_set(this, "touchInside", inside as u64);
    set_pressed(this, inside);
    let crossed = match (was_inside, inside) {
        (true, false) => TOUCH_DRAG_EXIT,
        (false, true) => TOUCH_DRAG_ENTER,
        _ => 0,
    };
    send_actions(
        this,
        crossed | if inside { TOUCH_DRAG_INSIDE } else { TOUCH_DRAG_OUTSIDE },
        event,
    );
}

/// Cancels tracking through `-cancelTrackingWithEvent:` when touches are cancelled.
extern "C" fn control_touches_cancelled(this: Id, _: Sel, _touches: Id, event: Id) {
    if is_tracking(this) {
        runtime::send(this, "cancelTrackingWithEvent:", &[event]);
    }
}

/// Clears tracking and highlight state and fires `TouchCancel` on targets.
extern "C" fn control_cancel_tracking(this: Id, _: Sel, event: Id) {
    runtime::send(this, "setTracking:", &[0]);
    cancel_unhighlight(this);
    set_pressed(this, false);
    send_actions(this, TOUCH_CANCEL, event);
}

fn cancel_unhighlight(this: Id) {
    if run_loop::perform_pending(this, runtime::sel("_unhighlight")) {
        runtime::send(
            runtime::class_named("NSObject"),
            "cancelPreviousPerformRequestsWithTarget:selector:object:",
            &[this, runtime::sel("_unhighlight"), 0],
        );
    }
}

/// Skips disabled controls during hit-testing so touches fall through to views behind them.
extern "C" fn control_hit_test(this: Id, selector: Sel, at: Point, event: Id) -> Id {
    if runtime::send(this, "isEnabled", &[]) & 0xFF == 0 {
        return 0;
    }
    let class = runtime::class_named("UIView");
    let found = lock().lookup(class, selector);
    match found {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel, Point, Id) -> Id = unsafe { std::mem::transmute(imp) };
            function(this, selector, at, event)
        }
        None => touch::view_hit_test(this, at, event),
    }
}

/// Delayed end of a quick press scheduled via `-performSelector:withObject:afterDelay:`.
extern "C" fn control_unhighlight(this: Id, _: Sel) {
    set_pressed(this, false);
}

extern "C" fn control_set_tracking(this: Id, _: Sel, tracking: u8) {
    set_tracking(this, tracking != 0);
}

extern "C" fn control_begin_tracking(_this: Id, _: Sel, _touch: Id, _event: Id) -> bool {
    true
}

extern "C" fn ignore_two_objects(_this: Id, _: Sel, _first: Id, _second: Id) {}
