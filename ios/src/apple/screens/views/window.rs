//! `UIWindow` management, window levels, and view-controller appearance lifecycle tracking.
//!
//! Used by `views::mod` (re-exporting `windows`, `key_window`, `window_shown`),
//! `views::{layout, hierarchy, controller, presentation, application}`, `graphics::pictures`,
//! and `screens::{controls, storyboard, touch}`.
//!
//! Uses `super::{hierarchy, layout, presentation, screen, view}`,
//! `crate::apple::core_data::{changes, string}`, `crate::apple::graphics::pictures`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: window constants and state, public window queries (`windows`,
//! `key_window`, `window_shown`), `register`, controller appearance lifecycle helpers,
//! view removal with appearance hooks, and `UIWindow` Objective-C methods.

use super::state::{view_state, window_of};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use super::appearance_queue::{forget, tell_later, uses_modern_uikit, Told};
use super::hierarchy::{attach, detach, tell_window_move};
use super::layout::{lay_out_tree, set_needs_layout};
use super::presentation::close_presented;
use super::screen::{allows_cross_shape, main_screen, place_upright};
use super::view::view_set_hidden;
use crate::apple::core_data::{changes, foundation, string};
use crate::apple::graphics::pictures;
use crate::apple::screens::controls;
use crate::apple::screens::scene_windows::face_an_allowed_way;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs::ignore_object;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const WINDOW_INSTANCE_SIZE: usize = 16;
const WINDOW_LEVEL_NORMAL: f64 = 0.0;
const WINDOW_LEVEL_STATUS_BAR: f64 = 1000.0;
const WINDOW_LEVEL_ALERT: f64 = 2000.0;
const MAX_PARENT_DEPTH: usize = 64;
const MAX_TREE_DEPTH: usize = 256;

pub(super) static KEY_WINDOW: Mutex<Id> = Mutex::new(0);
pub(super) static WINDOWS: Mutex<Vec<Id>> = Mutex::new(Vec::new());
static OVERLAY: AtomicUsize = AtomicUsize::new(0);

/// Returns all currently shown windows in back-to-front order.
pub fn windows() -> Vec<Id> {
    WINDOWS.lock().unwrap().clone()
}

/// The windows to lay out and draw, back to front: the game's, then our own above them.
pub fn drawn_windows() -> Vec<Id> {
    let mut list = windows();
    list.extend(Some(overlay()).filter(|&window| window != 0));
    list
}

/// Our own window above the game's, or 0. The game is never told of it.
pub fn overlay() -> Id {
    OVERLAY.load(Ordering::Acquire)
}

/// Puts a window of ours above the game's windows, in place of the one there; 0 for none.
pub fn set_overlay(window: Id) {
    let before = OVERLAY.swap(window, Ordering::AcqRel);
    if before != window {
        changes::changed(if window == 0 { before } else { window });
    }
    if window != 0 {
        set_needs_layout(window);
    }
}

/// Returns the current key `UIWindow`, or `0` if none has been made key.
pub fn key_window() -> Id {
    *KEY_WINDOW.lock().unwrap()
}

/// Reports whether `window` is in the shown list and not hidden.
pub(crate) fn window_shown(window: Id) -> bool {
    let listed = || window == overlay() || WINDOWS.lock().unwrap().contains(&window);
    window != 0 && property_get(window, "hidden").unwrap_or(0) == 0 && listed()
}

/// Registers `UIWindow` and exports Apple's `UIWindowLevel*` constants.
pub(super) fn register(registry: &mut Registry) {
    let window = define_class("UIWindow", "UIView", WINDOW_INSTANCE_SIZE);
    methods(
        window,
        &[
            ("makeKeyAndVisible", window_make_key_and_visible as usize),
            ("isHidden", window_hidden as usize),
            ("setHidden:", window_set_hidden as usize),
            ("makeKeyWindow", window_make_key as usize),
            ("rootViewController", window_root_controller as usize),
            ("setRootViewController:", window_set_root_controller as usize),
            ("screen", window_screen as usize),
            ("setScreen:", ignore_object as usize),
            ("windowLevel", window_level as usize),
            ("setWindowLevel:", window_set_level as usize),
            ("isKeyWindow", window_is_key as usize),
        ],
    );
    runtime::on_object_finished(window_ended);
    registry.data("UIWindowLevelNormal", leak(WINDOW_LEVEL_NORMAL));
    registry.data("UIWindowLevelStatusBar", leak(WINDOW_LEVEL_STATUS_BAR));
    registry.data("UIWindowLevelAlert", leak(WINDOW_LEVEL_ALERT));
}

/// A window nobody holds any more leaves the screen, and the one below it becomes the key window.
fn window_ended(object: Id) {
    let mut list = WINDOWS.lock().unwrap();
    let before = list.len();
    list.retain(|&window| window != object);
    let (shown, below) = (list.len() != before, list.last().copied().unwrap_or(0));
    drop(list);
    let mut key = KEY_WINDOW.lock().unwrap();
    if *key == object {
        *key = below;
    }
    drop(key);
    if shown {
        changes::changed(object);
    }
}

/// Sends `-viewWillAppear:` unless `controller` is already shown or appearing; returns whether sent.
pub(in crate::apple::screens) fn will_appear(controller: Id, animated: bool) -> bool {
    if controller == 0
        || property_get(controller, "appeared") == Some(1)
        || property_get(controller, "appearing") == Some(1)
    {
        return false;
    }
    property_set(controller, "appearing", 1);
    forget(controller, Told::Disappeared);
    tell_appearance(controller, "viewWillAppear:", animated);
    true
}

/// Marks `controller` appeared and reports whether it still has to be told.
fn mark_appeared(controller: Id) -> bool {
    property_set(controller, "appearing", 0);
    let news = property_get(controller, "appeared") != Some(1);
    property_set(controller, "appeared", 1);
    news
}

/// Sends a deferred navigation-controller `didMoveToParentViewController:` once the top child appears.
fn finish_pending_nav_did_move(controller: Id) {
    let pending = property_get(controller, "pendingNavDidMove").unwrap_or(0) as Id;
    if pending != 0 {
        property_set(controller, "pendingNavDidMove", 0);
        if property_get(controller, "parentController") == Some(pending as u64) {
            runtime::send(controller, "didMoveToParentViewController:", &[pending]);
        }
    }
}

/// Marks `controller` appeared and tells it, without running a premature layout pass first.
pub(in crate::apple::screens) fn did_appear_without_layout(controller: Id, animated: bool) {
    if mark_appeared(controller) {
        tell_appearance(controller, "viewDidAppear:", animated);
        property_set(controller, "beingPresented", 0);
        property_set(controller, "movingIn", 0);
        finish_pending_nav_did_move(controller);
        pictures::on_next_draw(format!("screen shown: {}", string::describe_class_of(controller)));
    }
}

/// Marks `controller` appeared and tells it, at the end of a transition.
pub(in crate::apple::screens) fn did_appear(controller: Id, animated: bool) {
    if mark_appeared(controller) {
        tell_did_appear(controller, animated);
    }
}

/// Marks `controller` appeared, which was shown at once; it is told when the turn is done.
pub(in crate::apple::screens) fn appeared_at_once(controller: Id) {
    if mark_appeared(controller) {
        tell_later(controller, Told::Appeared);
    }
}

/// Lays out `controller`'s window first as UIKit does, and sends `-viewDidAppear:`.
pub(super) fn tell_did_appear(controller: Id, animated: bool) {
    // As UIKit, the view is laid out before viewDidAppear: (SpellCraft adds
    // its drawer in -viewDidLayoutSubviews and opens a tutorial box in
    // -viewDidAppear:; laid out later, the drawer covered the box).
    if (crate::doors::screens::app_is_running() || !uses_modern_uikit())
        && runtime::send(controller, "isViewLoaded", &[]) & 0xFF != 0
    {
        let window = window_of(runtime::send(controller, "view", &[]));
        if window != 0 {
            if window == key_window() {
                face_an_allowed_way();
            }
            lay_out_tree(window, 0);
        }
    }
    tell_appearance(controller, "viewDidAppear:", animated);
    property_set(controller, "beingPresented", 0);
    property_set(controller, "movingIn", 0);
    finish_pending_nav_did_move(controller);
    // Tests tap on this line (IOS_TAPS "on=screen shown: <class>"), once it is drawn.
    pictures::on_next_draw(format!("screen shown: {}", string::describe_class_of(controller)));
}

/// Sends `-viewWillDisappear:` if `controller` is shown and not already leaving; returns whether sent.
pub(in crate::apple::screens) fn will_disappear(controller: Id, animated: bool) -> bool {
    if controller == 0
        || property_get(controller, "appeared") != Some(1)
        || property_get(controller, "disappearing") == Some(1)
    {
        return false;
    }
    property_set(controller, "disappearing", 1);
    forget(controller, Told::Appeared);
    tell_appearance(controller, "viewWillDisappear:", animated);
    true
}

/// Marks `controller` gone and reports whether it still has to be told.
fn mark_disappeared(controller: Id) -> bool {
    property_set(controller, "disappearing", 0);
    let news = property_get(controller, "appeared") == Some(1);
    if news {
        property_set(controller, "appeared", 0);
    }
    news
}

/// Marks `controller` gone and tells it, at the end of a transition.
pub(in crate::apple::screens) fn did_disappear(controller: Id, animated: bool) {
    if mark_disappeared(controller) {
        tell_did_disappear(controller, animated);
    }
}

/// Marks `controller` gone, which left at once; it is told when the turn is done.
pub(in crate::apple::screens) fn disappeared_at_once(controller: Id) {
    if mark_disappeared(controller) {
        tell_later(controller, Told::Disappeared);
    }
}

/// Tells a controller that was told it goes that it stays: its transition was called off.
pub(in crate::apple::screens) fn stays_after_all(controller: Id) {
    property_set(controller, "disappearing", 0);
    property_set(controller, "appeared", 0);
    if will_appear(controller, true) {
        did_appear(controller, true);
    }
}

/// Tells a controller that was told it comes that it doesn't.
pub(in crate::apple::screens) fn leaves_after_all(controller: Id) {
    property_set(controller, "appearing", 0);
    property_set(controller, "appeared", 1);
    if will_disappear(controller, true) {
        did_disappear(controller, true);
    }
}

pub(super) fn tell_did_disappear(controller: Id, animated: bool) {
    tell_appearance(controller, "viewDidDisappear:", animated);
    property_set(controller, "beingDismissed", 0);
    property_set(controller, "movingOut", 0);
}

/// Reports whether `view` lives inside a shown window.
pub(super) fn on_screen(view: Id) -> bool {
    let window = window_of(view);
    window != 0 && window_shown(window)
}

/// Whether `controller` is a container whose own appearance methods tell the screens inside it.
///
/// Apple's navigation, tab and page controllers do, so what they hold has heard of it by the time the
/// call to `super` returns. Every other parent hears first, then its children.
fn tells_children_itself(controller: Id) -> bool {
    ["UINavigationController", "UITabBarController", "UIPageViewController"]
        .iter()
        .map(|name| runtime::class_named(name))
        .any(|class| class != 0 && runtime::is_kind_of(controller, class))
}

/// Lists controllers owning views in `view`'s subtree that should receive automatic appearance calls.
pub(super) fn controllers_in(view: Id) -> Vec<Id> {
    fn walk(view: Id, forward: bool, collected: &mut Vec<Id>, depth: usize) {
        if view == 0 || depth > MAX_TREE_DEPTH {
            return;
        }
        let mut forward_inside = forward;
        let controller = owner_of(view);
        let children_first = controller != 0 && tells_children_itself(controller);
        if controller != 0 {
            if !children_first && forward && parents_forward(controller) {
                collected.push(controller);
            }
            forward_inside = forward && forwards_to_children(controller);
        }
        for child in view_state(view).subviews.clone() {
            walk(child, forward_inside, collected, depth + 1);
        }
        if children_first && forward && parents_forward(controller) {
            collected.push(controller);
        }
    }
    // A container that passes nothing on, around the view, keeps it all.
    let mut above = if view == 0 { 0 } else { view_state(view).superview };
    let mut forward = true;
    for _ in 0..MAX_TREE_DEPTH {
        if above == 0 {
            break;
        }
        let controller = owner_of(above);
        if controller != 0 && !forwards_to_children(controller) {
            forward = false;
            break;
        }
        above = view_state(above).superview;
    }
    let mut collected = Vec::new();
    walk(view, forward, &mut collected, 0);
    collected
}

/// Sends `-viewWillAppear:` to controllers entering the screen with `view` and returns those notified.
pub(super) fn appearing(view: Id) -> Vec<Id> {
    controllers_in(view)
        .into_iter()
        .filter(|&controller| will_appear(controller, false))
        .collect()
}

/// Tells the controllers `appearing` returned that they are shown. A container among them hears it too: a
/// program may put a navigation controller's view on the screen by hand, with no root controller around it.
pub(super) fn appeared(controllers: Vec<Id>) {
    for controller in controllers {
        if property_get(controller, "appearing") == Some(1) {
            appeared_at_once(controller);
            if stands_alone(controller) {
                put_on_screen(controller);
            }
        }
    }
}

/// Sends `-viewWillDisappear:` to controllers leaving the screen with `view` and returns those notified.
pub(super) fn disappearing(view: Id) -> Vec<Id> {
    controllers_in(view)
        .into_iter()
        .filter(|&controller| will_disappear(controller, false))
        .collect()
}

pub(super) fn disappeared(controllers: Vec<Id>) {
    for controller in controllers {
        disappeared_at_once(controller);
        if stands_alone(controller) {
            property_set(controller, "onScreen", 0);
        }
    }
}

/// Whether no container looks after `controller`, so nobody else tells it when it is on the screen.
pub(super) fn stands_alone(controller: Id) -> bool {
    property_get(controller, "parentController").unwrap_or(0) == 0
}

/// Removes `view` from its superview while delivering UIKit move and appearance callbacks.
pub(in crate::apple::screens) fn take_out(view: Id) {
    let parent = view_state(view).superview;
    if parent == 0 {
        return;
    }
    let window = window_of(parent);
    runtime::send(parent, "willRemoveSubview:", &[view]);
    runtime::send(view, "willMoveToSuperview:", &[0]);
    // Since iOS 7 a hidden window's screens count as shown until they leave it.
    let leaving = if on_screen(view) || (window != 0 && uses_modern_uikit()) {
        disappearing(view)
    } else {
        Vec::new()
    };
    if window != 0 {
        tell_window_move(view, Some(0));
    }
    controls::leaving(view);
    detach(view);
    if window != 0 {
        tell_window_move(view, None);
    }
    runtime::send(view, "didMoveToSuperview", &[]);
    disappeared(leaving);
}

/// Notifies internal container controllers (such as navigation controllers) that they are shown.
pub(super) fn put_on_screen(controller: Id) {
    if controller != 0 && runtime::responds(controller, "gamebridgeShown") {
        runtime::send(controller, "gamebridgeShown", &[]);
    }
}

/// Shows `this` and makes it the key window.
pub(super) extern "C" fn window_make_key_and_visible(this: Id, _selector: Sel) {
    show(this, true);
}

/// Shows a window and attaches its root controller's view if needed.
fn show(this: Id, becomes_key: bool) {
    let was_shown = on_screen(this);
    let root = property_get(this, "rootViewController").unwrap_or(0) as Id;
    let root_view = if !was_shown && root != 0 {
        runtime::send(root, "view", &[])
    } else {
        0
    };
    let mut list = WINDOWS.lock().unwrap();
    if !list.contains(&this) {
        list.push(this);
        changes::changed(this);
    }
    drop(list);
    set_needs_layout(this);
    let was_visible = said_visible(this, true);
    property_set(this, "hidden", 0);
    crate::log!("window {this:#x} shown");
    if !was_visible {
        foundation::post("UIWindowDidBecomeVisibleNotification", this, 0);
    }
    if becomes_key || key_window() == 0 {
        runtime::send(this, "makeKeyWindow", &[]);
    }
    let (attach_root, root_view) = if allows_cross_shape() && this == key_window() {
        face_an_allowed_way();
        let current_root = property_get(this, "rootViewController").unwrap_or(0) as Id;
        let current_view = if root_view != 0 {
            property_get(root, "view").unwrap_or(root_view as u64) as Id
        } else {
            0
        };
        (current_root == root, current_view)
    } else {
        (true, root_view)
    };
    if attach_root {
        let joins = root_view != 0 && view_state(root_view).superview != this;
        if joins {
            place_upright(this, root_view);
            attach(this, root_view, None);
        } else {
            let showing_root = will_appear(root, false);
            if showing_root {
                appeared_at_once(root);
            }
        }
        if !was_shown {
            put_on_screen(root);
        }
    }
    // The other controllers whose views are in the window come on screen with it.
    let arriving = if was_shown { Vec::new() } else { appearing(this) };
    appeared(arriving);
}

pub(super) extern "C" fn window_make_key(this: Id, _selector: Sel) {
    let before = std::mem::replace(&mut *KEY_WINDOW.lock().unwrap(), this);
    if before == this {
        return;
    }
    if before != 0 {
        runtime::send(before, "resignKeyWindow", &[]);
        foundation::post("UIWindowDidResignKeyNotification", before, 0);
    }
    if this != 0 {
        runtime::send(this, "becomeKeyWindow", &[]);
        foundation::post("UIWindowDidBecomeKeyNotification", this, 0);
    }
}

/// Remembers whether games were told that `window` can be seen; returns what they were told before.
fn said_visible(window: Id, now: bool) -> bool {
    let before = property_get(window, "saidVisible").unwrap_or(0) != 0;
    if before != now {
        property_set(window, "saidVisible", u64::from(now));
    }
    before
}

/// Sets and retains the window's root view controller, swapping its view when the window is shown.
pub(super) extern "C" fn window_set_root_controller(this: Id, _selector: Sel, controller: Id) {
    let old = property_get(this, "rootViewController").unwrap_or(0) as Id;
    counted::retain(controller);
    property_set(this, "rootViewController", controller as u64);
    // A new root takes the old one's place: its view leaves the window.
    let shown = WINDOWS.lock().unwrap().contains(&this);
    if old != 0 && old != controller {
        // What the old root presented goes with it (else dismissing it later
        // would put the old root's view back over the new one).
        close_presented(old, false, false, 0);
        let old_view = property_get(old, "view")
            .map(|view| view as Id)
            .filter(|&view| view != 0 && view_state(view).superview == this);
        if let Some(view) = old_view {
            take_out(view);
        } else if shown && will_disappear(old, false) {
            disappeared_at_once(old);
        }
    }
    // As UIKit (0x3c95e): the new root's view joins the window only while it
    // shows; a hidden window adds it in -makeKeyAndVisible.
    if controller != 0 && shown {
        // As UIKit: the view is loaded (viewDidLoad) before viewWillAppear:.
        let loaded_view = runtime::send(controller, "view", &[]);
        let (still_current, view) = if allows_cross_shape() && this == key_window() {
            face_an_allowed_way();
            let current = property_get(this, "rootViewController") == Some(controller as u64)
                && WINDOWS.lock().unwrap().contains(&this);
            let view = property_get(controller, "view").unwrap_or(loaded_view as u64) as Id;
            (current, view)
        } else {
            (true, loaded_view)
        };
        if still_current {
            if view != 0 {
                place_upright(this, view);
                attach(this, view, None);
            } else if will_appear(controller, false) {
                appeared_at_once(controller);
            }
            put_on_screen(controller);
        }
    }
    counted::release(old);
}

fn tell_appearance(controller: Id, name: &str, animated: bool) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(controller, selector) {
        let function: extern "C" fn(Id, Sel, bool) = unsafe { std::mem::transmute(implementation) };
        function(controller, selector, animated);
    }
}

/// Checks whether a container controller automatically forwards appearance methods to children.
fn forwards_to_children(controller: Id) -> bool {
    [
        "automaticallyForwardAppearanceAndRotationMethodsToChildViewControllers",
        "shouldAutomaticallyForwardAppearanceMethods",
    ]
    .iter()
    .all(|name| !runtime::responds(controller, name) || runtime::send(controller, name, &[]) & 0xFF != 0)
}

/// Returns the controller whose own `view` is `view`, or `0` if none.
pub(super) fn owner_of(view: Id) -> Id {
    let controller = property_get(view, "viewController").unwrap_or(0) as Id;
    if controller != 0 && property_get(controller, "view") == Some(view as u64) {
        controller
    } else {
        0
    }
}

/// Checks whether every parent controller above `controller` forwards appearance calls.
fn parents_forward(controller: Id) -> bool {
    let mut parent = property_get(controller, "parentController").unwrap_or(0) as Id;
    for _ in 0..MAX_PARENT_DEPTH {
        if parent == 0 {
            return true;
        }
        if !forwards_to_children(parent) {
            return false;
        }
        parent = property_get(parent, "parentController").unwrap_or(0) as Id;
    }
    true
}

/// A window counts as hidden until it is shown for the first time.
extern "C" fn window_hidden(this: Id, _selector: Sel) -> bool {
    match property_get(this, "hidden") {
        Some(hidden) => hidden != 0,
        None => !windows().contains(&this),
    }
}

/// Lets a test's window take touches without putting it on the screen every test shares.
#[cfg(feature = "own_tests")]
pub(crate) fn count_as_shown(window: Id) {
    property_set(window, "hidden", 0);
}

/// Hides or shows a window; modern UIKit only sends appearance calls on first reveal.
extern "C" fn window_set_hidden(this: Id, selector: Sel, hidden: u8) {
    let listed = WINDOWS.lock().unwrap().contains(&this);
    if !listed && hidden == 0 && this != overlay() {
        return show(this, false);
    }
    let was_shown = listed && property_get(this, "hidden").unwrap_or(0) == 0;
    let (leaving, arriving) = if !uses_modern_uikit() {
        match (listed, was_shown, hidden != 0) {
            (true, true, true) => (disappearing(this), Vec::new()),
            (true, false, false) => (Vec::new(), appearing(this)),
            _ => (Vec::new(), Vec::new()),
        }
    } else {
        (Vec::new(), Vec::new())
    };
    view_set_hidden(this, selector, hidden);
    disappeared(leaving);
    appeared(arriving);
    let shown = hidden == 0;
    if this == overlay() || said_visible(this, shown) == shown {
        return;
    }
    if shown {
        return foundation::post("UIWindowDidBecomeVisibleNotification", this, 0);
    }
    if key_window() == this {
        let next = windows()
            .into_iter()
            .rev()
            .find(|&window| window != this && property_get(window, "hidden").unwrap_or(0) == 0);
        window_make_key(next.unwrap_or(0), 0);
    }
    foundation::post("UIWindowDidBecomeHiddenNotification", this, 0);
}

extern "C" fn window_is_key(this: Id, _selector: Sel) -> bool {
    this == key_window()
}

extern "C" fn window_root_controller(this: Id, _selector: Sel) -> Id {
    property_get(this, "rootViewController").unwrap_or(0) as Id
}

extern "C" fn window_screen(this: Id, _selector: Sel) -> Id {
    main_screen(this, 0)
}

define_property!(window_level, window_set_level, "windowLevel", f64, 0.0);
