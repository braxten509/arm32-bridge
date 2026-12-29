//! `UIViewController` navigation/toolbar extensions and `UINavigationController` stack management.
//!
//! Used by `super::register` during UIKit control setup and by `screens::views` when presenting
//! or setting root navigation controllers (`gamebridgeShown`).
//!
//! Uses `super::{bars, helpers, page_box}`, `core_data::{collections, string}`, `graphics::geometry`,
//! `screens::views`, `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `UIViewController` extra property/method handlers, and
//! `UINavigationController` view hosting, stack push/pop, bar, and delegate handlers.

use super::bar_items::large_titles;
use super::bars::{navigation_height, refresh_bar, BAR_HEIGHT};
use super::helpers::{get_flag, get_id, later, new_view, new_view_named, set_frame, tell, OBJECT_INSTANCE_SIZE};
use super::navigation_items::register_controller_extensions;
use super::page_box;
use super::presenting::navigation_motion::{self, Change};
use super::tabs::covered_below;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::{
    before_layout, defers_appearance, did_appear_without_layout, did_disappear, forget_all, load_default_view,
    screen_points, set_needs_layout, uses_modern_uikit, view_state, will_appear, will_disappear,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers `UIViewController` extras and the `UINavigationController` class.
pub(super) fn register() {
    register_controller_extensions();

    let nav = define_class("UINavigationController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        nav,
        &[
            ("init", nav_init as usize),
            ("loadView", nav_load_view as usize),
            ("viewWillLayoutSubviews", nav_will_layout as usize),
            ("gamebridgeShown", nav_shown as usize),
            ("initWithRootViewController:", nav_init_with_root as usize),
            (
                "initWithNavigationBarClass:toolbarClass:",
                nav_init_with_classes as usize,
            ),
            ("viewControllers", nav_view_controllers as usize),
            ("setViewControllers:", nav_set_view_controllers as usize),
            (
                "setViewControllers:animated:",
                nav_set_view_controllers_animated as usize,
            ),
            ("pushViewController:animated:", nav_push as usize),
            ("popViewControllerAnimated:", nav_pop as usize),
            ("popToRootViewControllerAnimated:", nav_pop_to_root as usize),
            ("popToViewController:animated:", nav_pop_to_controller as usize),
            ("topViewController", nav_top as usize),
            ("visibleViewController", nav_visible as usize),
            ("navigationBar", nav_bar as usize),
            ("toolbar", nav_toolbar as usize),
            ("isNavigationBarHidden", nav_bar_hidden as usize),
            ("setNavigationBarHidden:", nav_set_bar_hidden as usize),
            ("setNavigationBarHidden:animated:", nav_set_bar_hidden_animated as usize),
            ("isToolbarHidden", nav_toolbar_hidden as usize),
            ("setToolbarHidden:", nav_set_toolbar_hidden as usize),
            ("setToolbarHidden:animated:", nav_set_toolbar_hidden_animated as usize),
            ("delegate", nav_delegate as usize),
            ("setDelegate:", nav_set_delegate as usize),
        ],
    );
}

define_property!(nav_delegate, nav_set_delegate, "delegate", assign, 0);

fn nav_stack(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "viewControllers"))
}

/// Sends paired `willShowViewController:animated:` and deferred `didShowViewController:animated:` messages.
fn nav_tell_shown(this: Id, top: Id, animated: bool) {
    let delegate = get_id(this, "delegate");
    if delegate == 0 || top == 0 {
        return;
    }
    let arguments = [this, top, animated as usize];
    tell(
        delegate,
        "navigationController:willShowViewController:animated:",
        &arguments,
    );
    later(move || {
        tell(
            delegate,
            "navigationController:didShowViewController:animated:",
            &arguments,
        );
    });
}

/// Loads the container view and attaches the current top controller's view when present.
extern "C" fn nav_load_view(this: Id, _: Sel) {
    load_default_view(this);
    if !uses_modern_uikit() {
        sync_top_view(this);
    }
}

/// Keeps the hosted top controller view and any attached bars aligned with the container bounds.
extern "C" fn nav_will_layout(this: Id, _: Sel) {
    if get_id(this, "hostedView") == 0 && !nav_stack(this).is_empty() {
        sync_top_view(this);
    }
    layout_hosted_view(this);
}

/// Ensures the top controller view is attached and notifies the delegate on first display.
extern "C" fn nav_shown(this: Id, _: Sel) {
    if uses_modern_uikit() {
        set_needs_layout(get_id(this, "view"));
    } else {
        sync_top_view(this);
    }
    if !get_flag(this, "onScreen", false) {
        property_set(this, "onScreen", 1);
        nav_tell_shown(this, nav_stack(this).last().copied().unwrap_or(0), false);
    }
}

fn shows_bar(this: Id) -> bool {
    let bar = get_id(this, "navigationBar");
    bar != 0 && view_state(bar).superview == get_id(this, "view") && !get_flag(bar, "hidden", false)
}

/// Where the top screen's view belongs in its holder. Content that does not scroll starts under a large
/// title or a search bar.
fn hosted_place(this: Id) -> Rect {
    let size = view_state(page_box::holder_of(this)).frame.size;
    let below = match shows_bar(this) && large_titles::content_scroll(get_id(this, "hostedView")) == 0 {
        true => large_titles::full_extra(get_id(this, "navigationBar")),
        false => 0.0,
    };
    Rect::new(0.0, below, size.width, (size.height - below).max(0.0))
}

/// Resizes the hosted top controller view and any attached navigation bar or toolbar to fit.
fn layout_hosted_view(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let size = view_state(container).frame.size;
    page_box::fit(this);
    let hosted = get_id(this, "hostedView");
    if hosted != 0 && !get_flag(this, "isMoving", false) {
        let content_frame = hosted_place(this);
        if view_state(hosted).frame != content_frame {
            set_frame(hosted, content_frame);
        }
    }
    let bar = get_id(this, "navigationBar");
    if bar != 0 && view_state(bar).superview == container {
        let bar_frame = page_box::bar_place(bar, large_titles::bar_frame(bar, size.width));
        if view_state(bar).frame != bar_frame {
            set_frame(bar, bar_frame);
            refresh_bar(bar);
        }
    }
    if bar != 0 {
        large_titles::watch(bar, if shows_bar(this) { hosted } else { 0 });
    }
    let toolbar = get_id(this, "toolbar");
    if toolbar != 0 && view_state(toolbar).superview == container {
        // Above a floating tab bar.
        let bottom = size.height - covered_below(container);
        let toolbar_frame = Rect::new(0.0, (bottom - BAR_HEIGHT).max(0.0), size.width, BAR_HEIGHT);
        if view_state(toolbar).frame != toolbar_frame {
            set_frame(toolbar, toolbar_frame);
            refresh_bar(toolbar);
        }
    }
}

/// Attaches visible navigation/tool bars to `container` and syncs their item lists with the stack.
fn sync_bars(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let stack = nav_stack(this);
    let existing_bar = get_id(this, "navigationBar");
    let nav_hidden = if existing_bar != 0 {
        get_flag(existing_bar, "hidden", false)
    } else {
        get_flag(this, "navigationBarHidden", false)
    };
    if !nav_hidden || existing_bar != 0 {
        let bar = nav_bar(this, 0);
        property_set(bar, "owningNavigationController", this as u64);
        if !nav_hidden && view_state(bar).superview != container {
            runtime::send(container, "addSubview:", &[bar]);
        }
        let items: Vec<Id> = stack
            .iter()
            .map(|&controller| runtime::send(controller, "navigationItem", &[]))
            .collect();
        runtime::send(bar, "setItems:", &[collections::array_from(&items)]);
    }
    let top = stack.last().copied().unwrap_or(0);
    let existing_toolbar = get_id(this, "toolbar");
    let was_hidden_by_push = get_flag(this, "toolbarHiddenByPush", false);
    let base_toolbar_hidden = if existing_toolbar != 0 && !was_hidden_by_push {
        get_flag(existing_toolbar, "hidden", true)
    } else {
        get_flag(this, "toolbarHidden", true)
    };
    let hidden_by_push = top != 0 && get_flag(top, "hidesBottomBarWhenPushed", false);
    if hidden_by_push && !was_hidden_by_push {
        property_set(this, "toolbarHidden", u64::from(base_toolbar_hidden));
    }
    property_set(this, "toolbarHiddenByPush", u64::from(hidden_by_push));
    let toolbar_hidden = base_toolbar_hidden || hidden_by_push;
    if !toolbar_hidden || existing_toolbar != 0 {
        let toolbar = nav_toolbar(this, 0);
        if hidden_by_push || was_hidden_by_push {
            property_set(toolbar, "hidden", u64::from(toolbar_hidden));
        }
        if !toolbar_hidden && view_state(toolbar).superview != container {
            runtime::send(container, "addSubview:", &[toolbar]);
        }
        let items = if top != 0 {
            runtime::send(top, "toolbarItems", &[])
        } else {
            0
        };
        runtime::send(toolbar, "setItems:", &[items]);
    }
    layout_hosted_view(this);
}

/// Attaches the top stack controller's view inside `this.view` once the container view is loaded.
fn sync_top_view(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    if get_flag(this, "isMoving", false) {
        return sync_bars(this);
    }
    navigation_motion::watch(this, container);
    let top = nav_stack(this).last().copied().unwrap_or(0);
    let new_view = if top != 0 { runtime::send(top, "view", &[]) } else { 0 };
    // Loading `top.view` may push or pop re-entrantly; let the newer stack win.
    if nav_stack(this).last().copied().unwrap_or(0) != top {
        return;
    }
    let holder = page_box::holder_of(this);
    let old_view = get_id(this, "hostedView");
    if old_view != 0 && old_view != new_view {
        property_set(this, "hostedView", 0);
        if view_state(old_view).superview == holder {
            runtime::send(old_view, "removeFromSuperview", &[]);
        }
    }
    if new_view != 0 {
        property_set(this, "hostedView", new_view as u64);
        layout_hosted_view(this);
        if view_state(new_view).superview != holder {
            runtime::send(holder, "insertSubview:atIndex:", &[new_view, 0]);
        }
    }
    sync_bars(this);
}

/// Replaces the navigation stack, links child controllers, swaps hosted views, and notifies delegates.
///
/// Animated, the old screen's view and controllers leave only once the new one is there; a swipe may call that off.
fn nav_set_stack(this: Id, list: &[Id], animated: bool) {
    navigation_motion::finish_now(this);
    let old = nav_stack(this);
    let removed: Vec<Id> = old
        .iter()
        .copied()
        .filter(|controller| !list.contains(controller))
        .collect();
    let added: Vec<Id> = list
        .iter()
        .copied()
        .filter(|controller| get_id(*controller, "parentController") != this)
        .collect();
    for &controller in &removed {
        property_set(controller, "movingOut", 1);
        if get_id(controller, "parentController") == this {
            runtime::send(controller, "willMoveToParentViewController:", &[0]);
        }
    }
    for &controller in list {
        property_set(controller, "navigationController", this as u64);
    }
    let top = list.last().copied().unwrap_or(0);
    for &controller in &added {
        property_set(controller, "movingIn", 1);
        runtime::send(this, "addChildViewController:", &[controller]);
        if uses_modern_uikit() && controller != top {
            runtime::send(controller, "didMoveToParentViewController:", &[this]);
        }
    }
    keep_stack(this, &old, list);
    let before = old.last().copied().unwrap_or(0);
    if before == top {
        return settle_children(this, &removed, &added, top);
    }
    let is_on_screen = get_flag(this, "onScreen", false);
    let delegate = if is_on_screen && top != 0 {
        get_id(this, "delegate")
    } else {
        0
    };
    let arguments = [this, top, animated as usize];
    tell(
        delegate,
        "navigationController:willShowViewController:animated:",
        &arguments,
    );
    let tell_shown = move || {
        tell(
            delegate,
            "navigationController:didShowViewController:animated:",
            &arguments,
        );
    };
    if animated && is_on_screen && navigation_motion::can_move(this, before, top) {
        let list = list.to_vec();
        return move_to(this, (before, top), old.contains(&top), move |is_finished| {
            if is_finished {
                settle_children(this, &removed, &added, top);
                tell_shown();
            } else {
                stay(this, &old, &list, &removed, &added);
            }
        });
    }
    if !animated && is_on_screen && defers_appearance() && before != 0 && top != 0 {
        counted::retain(this);
        counted::retain(before);
        counted::retain(top);
        before_layout(Box::new(move || {
            swap_top_view_at_commit(this, before, top);
            counted::release(top);
            counted::release(before);
            counted::release(this);
        }));
        if delegate != 0 {
            later(tell_shown);
        }
        settle_children(this, &removed, &added, top);
        return;
    }
    if !uses_modern_uikit() || is_on_screen || get_id(this, "hostedView") != 0 {
        sync_top_view(this);
    }
    if delegate != 0 {
        later(tell_shown);
    }
    settle_children(this, &removed, &added, top);
}

/// Performs an un-animated stack transition at commit time in UIKit's exact appearance order.
fn swap_top_view_at_commit(this: Id, before: Id, top: Id) {
    let container = get_id(this, "view");
    if container == 0 || nav_stack(this).last().copied().unwrap_or(0) != top {
        return;
    }
    let new_view = runtime::send(top, "view", &[]);
    if nav_stack(this).last().copied().unwrap_or(0) != top {
        return;
    }
    let old_view = get_id(this, "hostedView");
    let actual_before = if old_view != 0 {
        match get_id(old_view, "viewController") {
            0 => before,
            hosted => hosted,
        }
    } else {
        before
    };
    let leaving = actual_before != top && will_disappear(actual_before, false);
    let arriving = will_appear(top, false);
    if new_view != 0 {
        property_set(this, "hostedView", new_view as u64);
        layout_hosted_view(this);
        if view_state(new_view).superview != container {
            runtime::send(container, "insertSubview:atIndex:", &[new_view, 0]);
        }
    }
    if old_view != 0 && old_view != new_view && view_state(old_view).superview == container {
        runtime::send(old_view, "removeFromSuperview", &[]);
    }
    forget_all(actual_before);
    forget_all(top);
    if leaving {
        did_disappear(actual_before, false);
    }
    if arriving {
        did_appear_without_layout(top, false);
    }
    sync_bars(this);
}

/// Stores a new stack; those of the old one stay alive for the caller, who may just have popped one.
fn keep_stack(this: Id, old: &[Id], list: &[Id]) {
    property_set(this, "viewControllers", collections::array_from(list) as u64);
    old.iter().for_each(|&controller| _ = counted::autorelease(controller));
}

/// Lets go of controllers that left a stack, and tells those that came that they are there.
fn settle_children(this: Id, removed: &[Id], added: &[Id], top: Id) {
    for &controller in removed {
        if get_id(controller, "navigationController") == this {
            property_set(controller, "navigationController", 0);
        }
        property_set(controller, "pendingNavDidMove", 0);
        if get_id(controller, "parentController") == this {
            counted::retain(controller);
            runtime::send(controller, "removeFromParentViewController", &[]);
            _ = counted::autorelease(controller);
        }
    }
    for &controller in added {
        if get_id(controller, "parentController") != this {
            continue;
        }
        if uses_modern_uikit() {
            if controller == top {
                if property_get(controller, "appeared") == Some(1) {
                    runtime::send(controller, "didMoveToParentViewController:", &[this]);
                } else {
                    property_set(controller, "pendingNavDidMove", this as u64);
                }
            }
        } else {
            runtime::send(controller, "didMoveToParentViewController:", &[this]);
        }
    }
}

/// Moves from one screen to the next; the stack is the new one already.
fn move_to(this: Id, (from, to): (Id, Id), goes_back: bool, done: impl FnOnce(bool) + Send + 'static) {
    let view = runtime::send(to, "view", &[]);
    property_set(this, "hostedView", view as u64);
    property_set(this, "isMoving", 1);
    counted::retain(this);
    let change = Change {
        navigation: this,
        from,
        to,
        goes_back,
        place: hosted_place(this),
        done: Box::new(move |is_finished| {
            property_set(this, "isMoving", 0);
            if is_finished && get_id(this, "pageBox") != 0 {
                // The box may have grown meanwhile, by a toolbar that went.
                layout_hosted_view(this);
            }
            done(is_finished);
            counted::release(this);
        }),
    };
    navigation_motion::change(change, || sync_bars(this));
}

/// A swipe back was called off: everything is as it was before.
fn stay(this: Id, old: &[Id], list: &[Id], removed: &[Id], added: &[Id]) {
    keep_stack(this, list, old);
    for &controller in removed {
        property_set(controller, "movingOut", 0);
        runtime::send(controller, "didMoveToParentViewController:", &[this]);
    }
    for &controller in added {
        runtime::send(controller, "removeFromParentViewController", &[]);
        property_set(controller, "navigationController", 0);
    }
    sync_top_view(this);
}

extern "C" fn nav_init(this: Id, _: Sel) -> Id {
    nav_set_stack(this, &[], false);
    this
}

extern "C" fn nav_init_with_root(this: Id, _: Sel, root: Id) -> Id {
    if uses_modern_uikit() {
        runtime::send(this, "view", &[]);
    }
    nav_set_stack(this, &[root][..usize::from(root != 0)], false);
    this
}

extern "C" fn nav_init_with_classes(this: Id, _: Sel, bar: Class, toolbar: Class) -> Id {
    nav_set_stack(this, &[], false);
    if bar != 0 {
        let instance = new_view(bar, Rect::default());
        property_set(instance, "owningNavigationController", this as u64);
        property_set(this, "navigationBar", instance as u64);
    }
    if toolbar != 0 {
        property_set(this, "toolbar", new_view(toolbar, Rect::default()) as u64);
    }
    this
}

extern "C" fn nav_view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&nav_stack(this))
}

extern "C" fn nav_set_view_controllers(this: Id, _: Sel, list: Id) {
    nav_set_stack(this, &collections::array_items(list), false);
}

extern "C" fn nav_set_view_controllers_animated(this: Id, _: Sel, list: Id, animated: u8) {
    nav_set_stack(this, &collections::array_items(list), animated != 0);
}

extern "C" fn nav_push(this: Id, _: Sel, controller: Id, animated: u8) {
    if controller == 0 {
        return;
    }
    let mut stack = nav_stack(this);
    stack.push(controller);
    nav_set_stack(this, &stack, animated != 0);
    crate::log!(
        "navigation controller {this:#x} shows {}",
        string::describe_class_of(controller)
    );
}

extern "C" fn nav_pop(this: Id, _: Sel, animated: u8) -> Id {
    let mut stack = nav_stack(this);
    if stack.len() < 2 {
        return 0;
    }
    let popped = stack.pop().unwrap_or(0);
    nav_set_stack(this, &stack, animated != 0);
    popped
}

fn nav_pop_to(this: Id, keep: usize, animated: u8) -> Id {
    let mut stack = nav_stack(this);
    if keep >= stack.len() {
        return collections::array_from(&[]);
    }
    let popped = stack.split_off(keep);
    nav_set_stack(this, &stack, animated != 0);
    collections::array_autoreleased(&popped)
}

extern "C" fn nav_pop_to_root(this: Id, _: Sel, animated: u8) -> Id {
    nav_pop_to(this, 1, animated)
}

extern "C" fn nav_pop_to_controller(this: Id, _: Sel, controller: Id, animated: u8) -> Id {
    match nav_stack(this).iter().position(|&item| item == controller) {
        Some(index) => nav_pop_to(this, index + 1, animated),
        None => 0,
    }
}

extern "C" fn nav_top(this: Id, _: Sel) -> Id {
    nav_stack(this).last().copied().unwrap_or(0)
}

extern "C" fn nav_visible(this: Id, _: Sel) -> Id {
    match get_id(this, "presented") {
        0 => nav_stack(this).last().copied().unwrap_or(0),
        shown => shown,
    }
}

extern "C" fn nav_bar(this: Id, _: Sel) -> Id {
    if let Some(bar) = property_get(this, "navigationBar") {
        return bar as Id;
    }
    let (w, _, _) = screen_points();
    let bar = new_view_named("UINavigationBar", Rect::new(0.0, 0.0, w, navigation_height()));
    property_set(bar, "owningNavigationController", this as u64);
    property_set(bar, "hidden", u64::from(get_flag(this, "navigationBarHidden", false)));
    property_set(this, "navigationBar", bar as u64);
    bar
}

extern "C" fn nav_toolbar(this: Id, _: Sel) -> Id {
    if let Some(bar) = property_get(this, "toolbar") {
        return bar as Id;
    }
    let (w, h, _) = screen_points();
    let bar = new_view_named("UIToolbar", Rect::new(0.0, h - BAR_HEIGHT, w, BAR_HEIGHT));
    property_set(bar, "hidden", u64::from(get_flag(this, "toolbarHidden", true)));
    property_set(this, "toolbar", bar as u64);
    bar
}

fn update_bar_visibility(this: Id, flag_key: &'static str, bar_key: &'static str, hidden: bool) {
    property_set(this, flag_key, u64::from(hidden));
    if bar_key == "toolbar" {
        property_set(this, "toolbarHiddenByPush", 0);
    }
    let bar = get_id(this, bar_key);
    if bar != 0 {
        property_set(bar, "hidden", u64::from(hidden));
    }
    sync_bars(this);
}

extern "C" fn nav_bar_hidden(this: Id, _: Sel) -> bool {
    let bar = get_id(this, "navigationBar");
    if bar != 0 {
        get_flag(bar, "hidden", false)
    } else {
        get_flag(this, "navigationBarHidden", false)
    }
}

extern "C" fn nav_set_bar_hidden(this: Id, _: Sel, hidden: u8) {
    update_bar_visibility(this, "navigationBarHidden", "navigationBar", hidden != 0);
}

extern "C" fn nav_set_bar_hidden_animated(this: Id, _: Sel, hidden: u8, _animated: u8) {
    update_bar_visibility(this, "navigationBarHidden", "navigationBar", hidden != 0);
}

extern "C" fn nav_toolbar_hidden(this: Id, _: Sel) -> bool {
    let bar = get_id(this, "toolbar");
    if bar != 0 {
        get_flag(bar, "hidden", true)
    } else {
        get_flag(this, "toolbarHidden", true)
    }
}

extern "C" fn nav_set_toolbar_hidden(this: Id, _: Sel, hidden: u8) {
    update_bar_visibility(this, "toolbarHidden", "toolbar", hidden != 0);
}

extern "C" fn nav_set_toolbar_hidden_animated(this: Id, _: Sel, hidden: u8, _animated: u8) {
    update_bar_visibility(this, "toolbarHidden", "toolbar", hidden != 0);
}
