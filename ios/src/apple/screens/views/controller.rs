//! `UIResponder` touch forwarding and `UIViewController` view, child, and container-transition logic.
//!
//! Used by `views::mod` (re-exporting `next_responder`, `pass_touch`, `load_default_view`,
//! `controller_transition`), `views::hierarchy`, `screens::{controls, storyboard}`, and tests.
//!
//! Uses `super::{animations, presentation, screen, transitions, view, window}`,
//! `crate::apple::core_data::{collections, run_loop}`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::storyboard`, `crate::apple::shared::{counted, object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: constants and child-controller table, responder-chain helpers,
//! `UIViewController` view and child helpers, `register_responder` and `register`, and
//! Objective-C methods.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use super::animations::{animate_with, view_timing};
use super::presentation;
use super::screen::{current_interface, screen_bounds};
use super::transitions::{add_options_transition, SHOW_HIDE_TRANSITION_VIEWS};
use super::view::{view_layer, view_state};
use super::window::{controllers_in, did_appear, did_disappear, key_window, will_appear, will_disappear};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::storyboard;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::{
    ignore_bool, ignore_integer, ignore_object, return_false, return_nil, return_nothing, return_true,
};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const CONTROLLER_INSTANCE_SIZE: usize = 8;
const MAX_FORWARDING_DEPTH: usize = 256;
const FLEXIBLE_WIDTH_AND_HEIGHT: usize = 18;
const TRANSITION_OPTION_SHIFT: usize = 20;
const TRANSITION_OPTION_MASK: usize = 7;

static CONTROLLER_CHILDREN: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);
/// Per-window leaked weak-reference slot (`Box<Id>`) tracking the current first responder.
static FIRST_RESPONDERS: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);

// A broken view hierarchy that points back at itself must not spin.
thread_local! {
    static TOUCH_FORWARDING: Cell<usize> = const { Cell::new(0) };
}

/// Lowers the touch-forwarding recursion depth even if a game's handler unwinds.
struct ForwardingDepth;

impl Drop for ForwardingDepth {
    fn drop(&mut self) {
        TOUCH_FORWARDING.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Returns the next responder along UIKit's chain for `object`.
///
/// Follows view -> owning controller -> superview -> application -> application delegate.
pub(crate) fn next_responder(object: Id) -> Id {
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    if object == 0 {
        return 0;
    }
    if object == app {
        return runtime::send(app, "delegate", &[]);
    }
    if class_is(object, "UIView") {
        if let Some(controller) = property_get(object, "viewController").filter(|&owner| owner != 0) {
            return controller as Id;
        }
        let parent = view_state(object).superview;
        return if parent != 0 { parent } else { app };
    }
    if class_is(object, "UIViewController") {
        let view = property_get(object, "view").unwrap_or(0) as Id;
        let parent = if view != 0 { view_state(view).superview } else { 0 };
        if parent != 0 {
            return parent;
        }
        let presenting = property_get(object, "presenting").unwrap_or(0) as Id;
        return if presenting != 0 { presenting } else { app };
    }
    0
}

/// Forwards a `UIResponder` touch callback to `this`'s next responder when it implements `name`.
pub(crate) fn pass_touch(this: Id, name: &'static str, touches: Id, event: Id) {
    if TOUCH_FORWARDING.with(Cell::get) >= MAX_FORWARDING_DEPTH {
        return;
    }
    TOUCH_FORWARDING.with(|depth| depth.set(depth.get() + 1));
    let _depth = ForwardingDepth;
    let next = next_responder(this);
    if next != 0 && runtime::responds(next, name) {
        runtime::send(next, name, &[touches, event]);
    }
}

/// Delivers a motion gesture event (`motionBegan:withEvent:` / `motionEnded:withEvent:`) to the active responder.
pub(super) fn deliver_motion_event(selector: &'static str, subtype: isize, event: Id) {
    let window = key_window();
    if window == 0 {
        return;
    }
    let (target, retained) = active_motion_responder(window);
    if target != 0 && runtime::responds(target, selector) {
        runtime::send(target, selector, &[subtype as usize, event]);
    }
    if retained {
        counted::release(target);
    }
}

/// Creates a default full-screen autoresizing `UIView` and assigns it to `controller`.
pub(crate) fn load_default_view(controller: Id) {
    let view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:");
    let implementation = runtime::imp_for(view, selector).unwrap();
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    let view = function(view, selector, screen_bounds());
    runtime::send(view, "setAutoresizingMask:", &[FLEXIBLE_WIDTH_AND_HEIGHT]);
    runtime::send(controller, "setView:", &[view]);
}

/// Transitions between two child view controllers using UIKit's container transition sequence.
///
/// Delivers appearance callbacks around adding `to`'s view, runs `animations`, removes or hides
/// `from`'s view immediately when styled (or after `duration`), and invokes `completion(YES)`.
#[allow(clippy::too_many_arguments)]
pub(crate) extern "C" fn controller_transition(
    _this: Id,
    _selector: Sel,
    from: Id,
    to: Id,
    duration: f64,
    options: usize,
    animations: usize,
    completion: usize,
) {
    transition_controllers(from, to, duration, options, animations, completion, |seconds, work| {
        run_loop::post_after(seconds, work)
    });
}

/// Attaches default responder-chain and touch-forwarding methods to `UIResponder`.
pub(super) fn register_responder() {
    let responder = runtime::class_named("UIResponder");
    methods(
        responder,
        &[
            ("becomeFirstResponder", responder_become_first as usize),
            ("resignFirstResponder", responder_resign_first as usize),
            ("canBecomeFirstResponder", return_false as usize),
            ("isFirstResponder", responder_is_first as usize),
            ("nextResponder", responder_next_responder as usize),
            ("touchesBegan:withEvent:", responder_touches_began as usize),
            ("touchesMoved:withEvent:", responder_touches_moved as usize),
            ("touchesEnded:withEvent:", responder_touches_ended as usize),
            ("touchesCancelled:withEvent:", responder_touches_cancelled as usize),
            ("motionBegan:withEvent:", responder_motion_began as usize),
            ("motionEnded:withEvent:", responder_motion_ended as usize),
            ("motionCancelled:withEvent:", responder_motion_cancelled as usize),
        ],
    );
}

/// Defines `UIViewController` and attaches core, child, and modal-presentation methods.
pub(super) fn register() {
    let controller = define_class("UIViewController", "UIResponder", CONTROLLER_INSTANCE_SIZE);
    // The interface always matches the device's orientation: nothing to rotate.
    class_methods(
        controller,
        &[("attemptRotationToDeviceOrientation", return_nothing as usize)],
    );
    methods(
        controller,
        &[
            ("init", controller_init as usize),
            ("initWithNibName:bundle:", storyboard::controller_init_with_nib as usize),
            ("view", controller_view as usize),
            ("setView:", controller_set_view as usize),
            ("dealloc", controller_dealloc as usize),
            ("isViewLoaded", controller_is_view_loaded as usize),
            ("loadView", storyboard::controller_load_view as usize),
            ("viewDidLoad", return_nothing as usize),
            ("viewWillLayoutSubviews", return_nothing as usize),
            ("viewDidLayoutSubviews", return_nothing as usize),
            ("viewWillAppear:", ignore_bool as usize),
            ("viewDidAppear:", ignore_bool as usize),
            ("viewWillDisappear:", ignore_bool as usize),
            ("viewDidDisappear:", ignore_bool as usize),
            ("didReceiveMemoryWarning", return_nothing as usize),
            ("interfaceOrientation", controller_orientation as usize),
            (
                "supportedInterfaceOrientations",
                controller_supported_orientations as usize,
            ),
            ("shouldAutorotate", return_true as usize),
            (
                "shouldAutorotateToInterfaceOrientation:",
                controller_should_autorotate_to as usize,
            ),
            ("prefersStatusBarHidden", return_true as usize),
            ("setWantsFullScreenLayout:", ignore_bool as usize),
            ("wantsFullScreenLayout", return_true as usize),
            ("setModalPresentationStyle:", ignore_integer as usize),
            (
                "modalTransitionStyle",
                storyboard::controller_modal_transition_style as usize,
            ),
            (
                "setModalTransitionStyle:",
                storyboard::controller_set_modal_transition_style as usize,
            ),
            ("setEdgesForExtendedLayout:", ignore_integer as usize),
            ("setExtendedLayoutIncludesOpaqueBars:", ignore_bool as usize),
            ("setAutomaticallyAdjustsScrollViewInsets:", ignore_bool as usize),
            ("setNeedsStatusBarAppearanceUpdate", return_nothing as usize),
            ("preferredStatusBarStyle", return_nil as usize),
            ("childViewControllers", controller_children as usize),
            (
                "transitionFromViewController:toViewController:duration:options:animations:completion:",
                controller_transition as usize,
            ),
            ("addChildViewController:", controller_add_child as usize),
            ("removeFromParentViewController", controller_remove_from_parent as usize),
            ("didMoveToParentViewController:", ignore_object as usize),
            ("willMoveToParentViewController:", ignore_object as usize),
            ("parentViewController", controller_parent as usize),
            ("navigationController", controller_navigation as usize),
            ("setTitle:", ignore_object as usize),
            ("title", return_nil as usize),
        ],
    );
    presentation::register_methods(controller);
}

pub(super) fn controller_children_list(parent: Id) -> Vec<Id> {
    CONTROLLER_CHILDREN
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|children| children.get(&parent))
        .cloned()
        .unwrap_or_default()
}

pub(super) fn linked_controller_view(parent_controller: Id, parent_view: Id, view: Id) -> bool {
    if !controller_owns_view(parent_controller, parent_view) {
        return false;
    }
    let mut fallback = Vec::new();
    for child in controller_children_list(parent_controller) {
        if property_get(child, "parentController") != Some(parent_controller as u64) {
            continue;
        }
        let owned = property_get(child, "view").unwrap_or(0) as Id;
        if owned == view || property_get(view, "viewController") == Some(child as u64) {
            return true;
        }
        if owned == 0 {
            fallback.push(child);
        }
    }
    if fallback.len() == 1 {
        runtime::send(fallback[0], "view", &[]) == view
    } else {
        false
    }
}

/// Runs a container controller transition, handing its deferred completion to `later`.
pub(super) fn transition_controllers(
    from: Id,
    to: Id,
    duration: f64,
    options: usize,
    animations: usize,
    completion: usize,
    later: impl FnOnce(f64, Box<dyn FnOnce() + Send>),
) {
    let from_view = if from == 0 { 0 } else { runtime::send(from, "view", &[]) };
    let to_view = if to == 0 { 0 } else { runtime::send(to, "view", &[]) };
    let on_screen = from != 0 && property_get(from, "appeared") == Some(1);
    // Each child and the controllers inside its view, animated, starting
    // now and ending with the transition (the moves below then send nothing).
    let with_inside = |controller: Id, view: Id| {
        let mut list = if view == 0 { Vec::new() } else { controllers_in(view) };
        if controller != 0 && !list.contains(&controller) {
            list.insert(0, controller);
        }
        list
    };
    let hiding: Vec<Id> = if on_screen {
        with_inside(from, from_view)
            .into_iter()
            .filter(|&controller| will_disappear(controller, true))
            .collect()
    } else {
        Vec::new()
    };
    let showing: Vec<Id> = if on_screen {
        with_inside(to, to_view)
            .into_iter()
            .filter(|&controller| will_appear(controller, true))
            .collect()
    } else {
        Vec::new()
    };
    let show_hide = options & SHOW_HIDE_TRANSITION_VIEWS != 0;
    let styled = (options >> TRANSITION_OPTION_SHIFT) & TRANSITION_OPTION_MASK != 0;
    let differ = from_view != 0 && from_view != to_view;
    let parent = if from_view == 0 {
        0
    } else {
        view_state(from_view).superview
    };
    if show_hide {
        property_set(to_view, "hidden", 0);
    } else if parent != 0 && to_view != 0 {
        runtime::send(parent, "addSubview:", &[to_view]);
    }
    // The transition runs on the views' superview's layer.
    if parent != 0 {
        add_options_transition(view_layer(parent, 0), duration, options);
    }
    let completion = if completion == 0 {
        0
    } else {
        mach::block_copy(completion as *mut _) as usize
    };
    // What the end works with is held until it ran, as UIKit's transition
    // block captures (retains) the controllers and their views.
    let held: Vec<Id> = [from, to, from_view, to_view]
        .into_iter()
        .chain(hiding.iter().copied())
        .chain(showing.iter().copied())
        .collect();
    held.iter().for_each(|&object| {
        counted::retain(object);
    });
    animate_with(view_timing(duration, 0.0, options), animations, 0, |_| {});
    if styled && differ {
        if show_hide {
            property_set(from_view, "hidden", 1);
        } else {
            runtime::send(from_view, "removeFromSuperview", &[]);
        }
    }
    later(
        duration.max(0.0),
        Box::new(move || {
            for controller in hiding {
                did_disappear(controller, true);
            }
            if !styled && differ {
                if show_hide {
                    property_set(from_view, "hidden", 1);
                } else {
                    runtime::send(from_view, "removeFromSuperview", &[]);
                }
            }
            for controller in showing {
                did_appear(controller, true);
            }
            if completion != 0 {
                let header = completion as *const BlockHeader;
                let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*header).invoke) };
                invoke(completion, 1);
                mach::block_release(completion as *mut _);
            }
            held.into_iter().for_each(counted::release);
        }),
    );
}

/// Assigns and retains `view` as `this`'s view while updating the view's back-link.
pub(super) extern "C" fn controller_set_view(this: Id, _selector: Sel, view: Id) {
    let old = property_get(this, "view").unwrap_or(0) as Id;
    if old != 0 && old != view && property_get(old, "viewController") == Some(this as u64) {
        property_set(old, "viewController", 0);
    }
    counted::retain(view);
    property_set(this, "view", view as u64);
    if view != 0 {
        property_set(view, "viewController", this as u64);
    }
    counted::release(old);
}

/// Adds `child` as a child view controller, notifying old and new parents as UIKit does.
pub(super) extern "C" fn controller_add_child(this: Id, _selector: Sel, child: Id) {
    if child == 0 {
        return;
    }
    let previous = property_get(child, "parentController").unwrap_or(0) as Id;
    if previous == this {
        return;
    }
    if previous != 0 {
        runtime::send(child, "willMoveToParentViewController:", &[0]);
        runtime::send(child, "removeFromParentViewController", &[]);
    }
    runtime::send(child, "willMoveToParentViewController:", &[this]);
    // The parent's list retains its children, as UIKit's array does.
    counted::retain(child);
    let left = {
        let mut all = CONTROLLER_CHILDREN.lock().unwrap();
        let all = all.get_or_insert_with(HashMap::new);
        // (A game's own removeFromParentViewController may not have called ours.)
        let left = all.get_mut(&previous).map_or(0, |children| take_child(children, child));
        all.entry(this).or_default().push(child);
        left
    };
    property_set(child, "parentController", this as u64);
    (0..left).for_each(|_| counted::release(child));
}

pub(super) extern "C" fn controller_remove_from_parent(this: Id, _selector: Sel) {
    let parent = property_get(this, "parentController").unwrap_or(0) as Id;
    let mut left = 0;
    if parent != 0 {
        if let Some(children) = CONTROLLER_CHILDREN
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|all| all.get_mut(&parent))
        {
            left = take_child(children, this);
        }
    }
    property_set(this, "parentController", 0);
    (0..left).for_each(|_| counted::release(this));
}

/// Reports whether `object` is an instance of (or subclass of) the named UIKit class.
fn class_is(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    object != 0 && class != 0 && {
        let guard = lock();
        guard.is_subclass(guard.class_of(object), class)
    }
}

fn controller_owns_view(controller: Id, view: Id) -> bool {
    if controller == 0 || view == 0 {
        return false;
    }
    let owned = property_get(controller, "view").unwrap_or(0) as Id;
    let owned = if owned == 0 {
        runtime::send(controller, "view", &[])
    } else {
        owned
    };
    owned == view
}

/// Removes `child` from `children` and returns how many matching entries were removed.
fn take_child(children: &mut Vec<Id>, child: Id) -> usize {
    let before = children.len();
    children.retain(|&controller| controller != child);
    before - children.len()
}

extern "C" fn responder_next_responder(this: Id, _selector: Sel) -> Id {
    next_responder(this)
}

extern "C" fn responder_touches_began(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesBegan:withEvent:", touches, event);
}

extern "C" fn responder_touches_moved(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesMoved:withEvent:", touches, event);
}

extern "C" fn responder_touches_ended(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesEnded:withEvent:", touches, event);
}

extern "C" fn responder_touches_cancelled(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesCancelled:withEvent:", touches, event);
}

fn pass_motion(this: Id, name: &'static str, subtype: isize, event: Id) {
    if TOUCH_FORWARDING.with(Cell::get) >= MAX_FORWARDING_DEPTH {
        return;
    }
    TOUCH_FORWARDING.with(|depth| depth.set(depth.get() + 1));
    let _depth = ForwardingDepth;
    let next = runtime::send(this, "nextResponder", &[]);
    if next != 0 && next != this && runtime::responds(next, name) {
        runtime::send(next, name, &[subtype as usize, event]);
    }
}

fn first_responder_slot(window: Id) -> *mut Id {
    let mut table = FIRST_RESPONDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let address = *table
        .get_or_insert_with(HashMap::new)
        .entry(window)
        .or_insert_with(|| Box::into_raw(Box::new(0usize)) as usize);
    address as *mut Id
}

fn responder_window(object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    if class_is(object, "UIWindow") {
        return object;
    }
    if class_is(object, "UIView") {
        let window = super::hierarchy::window_of(object);
        if window != 0 {
            return window;
        }
    }
    if class_is(object, "UIViewController") {
        let view = property_get(object, "view").unwrap_or(0) as Id;
        if view != 0 {
            let window = super::hierarchy::window_of(view);
            if window != 0 {
                return window;
            }
        }
    }
    key_window()
}

extern "C" fn responder_become_first(this: Id, _selector: Sel) -> bool {
    let window = responder_window(this);
    if window != 0 && this != 0 {
        counted::store_weak(first_responder_slot(window), this);
    }
    true
}

extern "C" fn responder_resign_first(this: Id, _selector: Sel) -> bool {
    let window = responder_window(this);
    if window != 0 {
        let slot = first_responder_slot(window);
        let current = counted::load_weak_retained(slot);
        if current == this {
            counted::store_weak(slot, 0);
        }
        if current != 0 {
            counted::release(current);
        }
    }
    true
}

extern "C" fn responder_is_first(this: Id, _selector: Sel) -> bool {
    if this == 0 {
        return false;
    }
    let window = responder_window(this);
    if window == 0 {
        return false;
    }
    let current = counted::load_weak_retained(first_responder_slot(window));
    let matches = current == this;
    if current != 0 {
        counted::release(current);
    }
    matches
}

fn active_motion_responder(window: Id) -> (Id, bool) {
    let first = counted::load_weak_retained(first_responder_slot(window));
    if first != 0 {
        return (first, true);
    }
    let mut current = property_get(window, "rootViewController").unwrap_or(0) as Id;
    if current == 0 {
        return (window, false);
    }
    for _ in 0..MAX_FORWARDING_DEPTH {
        let presented = property_get(current, "presented").unwrap_or(0) as Id;
        if presented != 0 && presented != current {
            current = presented;
            continue;
        }
        if runtime::responds(current, "topViewController") {
            let top = runtime::send(current, "topViewController", &[]);
            if top != 0 && top != current {
                current = top;
                continue;
            }
        }
        if runtime::responds(current, "selectedViewController") {
            let selected = runtime::send(current, "selectedViewController", &[]);
            if selected != 0 && selected != current {
                current = selected;
                continue;
            }
        }
        break;
    }
    (current, false)
}

extern "C" fn responder_motion_began(this: Id, _selector: Sel, subtype: isize, event: Id) {
    pass_motion(this, "motionBegan:withEvent:", subtype, event);
}

extern "C" fn responder_motion_ended(this: Id, _selector: Sel, subtype: isize, event: Id) {
    pass_motion(this, "motionEnded:withEvent:", subtype, event);
}

extern "C" fn responder_motion_cancelled(this: Id, _selector: Sel, subtype: isize, event: Id) {
    pass_motion(this, "motionCancelled:withEvent:", subtype, event);
}

extern "C" fn controller_init(this: Id, _selector: Sel) -> Id {
    this
}

extern "C" fn controller_view(this: Id, _selector: Sel) -> Id {
    if let Some(view) = property_get(this, "view") {
        return view as Id;
    }
    runtime::send(this, "loadView", &[]);
    if property_get(this, "view").is_none() {
        load_default_view(this);
    }
    runtime::send(this, "viewDidLoad", &[]);
    property_get(this, "view").unwrap_or(0) as Id
}

/// Releases a controller's view and child controllers when `[super dealloc]` reaches UIKit.
extern "C" fn controller_dealloc(this: Id, _selector: Sel) {
    controller_set_view(this, 0, 0);
    let children = CONTROLLER_CHILDREN
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|all| all.remove(&this))
        .unwrap_or_default();
    for child in children {
        if property_get(child, "parentController") == Some(this as u64) {
            property_set(child, "parentController", 0);
        }
        counted::release(child);
    }
}

extern "C" fn controller_is_view_loaded(this: Id, _selector: Sel) -> bool {
    property_get(this, "view").is_some()
}

extern "C" fn controller_orientation(_this: Id, _selector: Sel) -> isize {
    current_interface().orientation
}

extern "C" fn controller_supported_orientations(_this: Id, _selector: Sel) -> usize {
    current_interface().mask
}

extern "C" fn controller_should_autorotate_to(_this: Id, _selector: Sel, orientation: isize) -> bool {
    matches!(orientation, 1..=4) && current_interface().mask & (1 << orientation) != 0
}

extern "C" fn controller_navigation(this: Id, _selector: Sel) -> Id {
    property_get(this, "navigationController").unwrap_or(0) as Id
}

extern "C" fn controller_parent(this: Id, _selector: Sel) -> Id {
    property_get(this, "parentController").unwrap_or(0) as Id
}

extern "C" fn controller_children(this: Id, _selector: Sel) -> Id {
    collections::array_from(&controller_children_list(this))
}
