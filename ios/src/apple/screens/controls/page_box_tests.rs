//! Tests for navigation controllers in old games: put on the screen by hand, and keeping pages below the bar.
//!
//! Used by test builds via `super::page_box_tests`. Uses `super::{helpers, page_box}`, `screens::{touch, typing,
//! views}`, `shared::object`, `apple_objects::runtime` and `loader::run`.
//!
//! Main parts, in order: a window with a navigation controller's view in it, and the two tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use super::helpers::{frame_of, new_object, new_view_named, set_frame};
use super::page_box::pretend_old;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::touch::origin_in_window;
use crate::apple::screens::typing::TEST_LOCK;
use crate::apple::screens::views::count_as_shown;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

/// A navigation controller with one page, its view added to a shown window as any other view.
fn placed_by_hand(delegate: Id) -> Id {
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    runtime::send(window, "makeKeyAndVisible", &[]);
    let class = runtime::class_named("UINavigationController");
    let first = new_object("UIViewController");
    let navigation = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithRootViewController:",
        &[first],
    );
    runtime::send(navigation, "setDelegate:", &[delegate]);
    let view = runtime::send(navigation, "view", &[]);
    set_frame(view, Rect::new(0.0, 0.0, 320.0, 480.0));
    runtime::send(window, "addSubview:", &[view]);
    navigation
}

/// Fishies switches a page's touches off and waits for its delegate to hear of the page before it switches them on.
#[own_test]
fn navigation_controllers_placed_by_hand_tell_their_delegate_of_new_pages() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static SHOWN: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn will_show(_this: Id, _: Sel, _navigation: Id, page: Id, _animated: bool) {
        SHOWN.store(page, Ordering::Relaxed);
    }
    let class = define_class("PageListener", "NSObject", 8);
    let name = "navigationController:willShowViewController:animated:";
    methods(class, &[(name, will_show as usize)]);
    let navigation = placed_by_hand(new_object("PageListener"));
    let page = new_object("UIViewController");
    runtime::send(navigation, "pushViewController:animated:", &[page, 0]);
    assert_eq!(SHOWN.load(Ordering::Relaxed), page);
}

/// Up to iOS 6 a page given the whole controller's size still starts where the bar ends.
#[own_test]
fn old_pages_start_below_solid_bars_and_behind_clear_ones() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    pretend_old(true);
    let navigation = placed_by_hand(0);
    let page = runtime::send(runtime::send(navigation, "topViewController", &[]), "view", &[]);
    let bar = runtime::send(navigation, "navigationBar", &[]);
    set_frame(page, Rect::new(0.0, 0.0, 320.0, 480.0));
    let below = (origin_in_window(page).y, frame_of(bar).size.height);
    runtime::send(bar, "setTranslucent:", &[1]);
    runtime::send(navigation, "viewWillLayoutSubviews", &[]);
    let behind = origin_in_window(page).y;
    let bar_height = |height| {
        set_frame(bar, Rect::new(0.0, 0.0, 320.0, height));
        runtime::send(navigation, "viewWillLayoutSubviews", &[]);
        frame_of(bar).size.height
    };
    let chosen = bar_height(20.0);
    pretend_old(false);
    assert!(below.1 > 0.0);
    assert_eq!(below.0, below.1, "right below the bar");
    assert_eq!(behind, 0.0, "the bar is see-through");
    assert_eq!(chosen, 20.0, "a height the game chose stays");
}
