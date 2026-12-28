//! Unit tests for deferred `UIView` layout passes, `-renderInContext:`, and `-drawRect:` display.
//!
//! Covers re-adding top subviews during layout, guarding active parent layout, main-loop layout
//! passes, timer-added views, offscreen layer rendering, clipping, and custom `-drawRect:` passes.
//!
//! Uses `super::{layout, screen, view, window}`, `crate::apple::core_data::run_loop`,
//! `crate::apple::graphics::{drawing, geometry, layers}`,
//! `crate::apple::shared::{object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::loader::run`.
//!
//! Main parts, in order: layout re-entrancy and pass tests, timer commit layout test, and
//! `-renderInContext:` / `-drawRect:` display tests.

use super::state::{send_rect, view_state};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::layout::{display_tree, layout_pass};
use super::screen::{screen_bounds, screen_points};
use super::view::{view_init_with_frame, view_set_frame};
use super::window::{window_make_key_and_visible, window_set_root_controller};
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::{drawing, layers};
use crate::apple::screens::typing::TEST_LOCK;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

#[own_test]
fn readding_the_top_subview_during_layout_does_not_schedule_another_layout() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn layout(this: Id, _selector: Sel) {
        CALLS.fetch_add(1, Ordering::SeqCst);
        let child = view_state(this).subviews[0];
        runtime::send(this, "addSubview:", &[child]);
    }
    let class = define_class("ReaddingContentLayoutView", "UIView", 16);
    methods(class, &[("layoutSubviews", layout as usize)]);
    let parent = runtime::send(runtime::alloc_instance(class), "init", &[]);
    let child = runtime::send(runtime::alloc_instance(runtime::class_named("UIView")), "init", &[]);
    runtime::send(parent, "addSubview:", &[child]);
    CALLS.store(0, Ordering::SeqCst);
    runtime::send(parent, "layoutIfNeeded", &[]);
    runtime::send(parent, "layoutIfNeeded", &[]);
    assert_eq!(
        CALLS.load(Ordering::SeqCst),
        1,
        "adding the child already on top must not keep layout running"
    );
    assert_eq!(view_state(parent).subviews, [child]);
    runtime::send(parent, "setNeedsLayout", &[]);
    runtime::send(parent, "layoutIfNeeded", &[]);
    assert_eq!(
        CALLS.load(Ordering::SeqCst),
        2,
        "an explicit request still lays out again"
    );
    runtime::send(child, "setNeedsLayout", &[]);
    runtime::send(parent, "addSubview:", &[child]);
    assert!(
        view_state(child).needs_layout,
        "a child's existing layout request is preserved"
    );
    let sibling = runtime::send(runtime::alloc_instance(runtime::class_named("UIView")), "init", &[]);
    runtime::send(parent, "addSubview:", &[sibling]);
    runtime::send(parent, "addSubview:", &[child]);
    assert_eq!(
        view_state(parent).subviews,
        [sibling, child],
        "a lower child still moves to the front"
    );
}

#[own_test]
fn children_added_during_controller_layout_do_not_restart_the_parent_layout() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn child_layout(this: Id, _selector: Sel) {
        property_set(this, "layoutCount", property_get(this, "layoutCount").unwrap_or(0) + 1);
        // Child sizing during layout must not requeue the active parent.
        view_set_frame(this, 0, Rect::new(0.0, 0.0, 10.0, 10.0));
        if property_get(this, "resizeParent") == Some(1) {
            property_set(this, "resizeParent", 0);
            view_set_frame(view_state(this).superview, 0, Rect::new(0.0, 0.0, 100.0, 50.0));
        }
    }
    extern "C" fn did_layout(this: Id, _selector: Sel) {
        let root = runtime::send(this, "view", &[]);
        let child = runtime::send(
            runtime::alloc_instance(runtime::class_named("AddedDuringLayoutChild")),
            "init",
            &[],
        );
        runtime::send(root, "addSubview:", &[child]);
        if property_get(this, "requestAgain") == Some(1) {
            property_set(this, "requestAgain", 0);
            runtime::send(root, "setNeedsLayout", &[]);
            runtime::send(root, "layoutIfNeeded", &[]);
        }
    }
    let child_class = define_class("AddedDuringLayoutChild", "UIView", 16);
    methods(child_class, &[("layoutSubviews", child_layout as usize)]);
    let controller_class = define_class("AddingDuringLayoutController", "UIViewController", 8);
    methods(controller_class, &[("viewDidLayoutSubviews", did_layout as usize)]);
    let controller = runtime::send(runtime::alloc_instance(controller_class), "init", &[]);
    let root = runtime::send(runtime::alloc_instance(runtime::class_named("UIView")), "init", &[]);
    runtime::send(controller, "setView:", &[root]);
    runtime::send(root, "setNeedsLayout", &[]);
    runtime::send(root, "layoutIfNeeded", &[]);
    runtime::send(root, "layoutIfNeeded", &[]);
    assert_eq!(
        view_state(root).subviews.len(),
        1,
        "adding a child during layout must not keep creating children"
    );
    let child = view_state(root).subviews[0];
    assert_eq!(
        property_get(child, "layoutCount"),
        Some(1),
        "the added child is laid out in this pass, without resizing restarting it"
    );
    property_set(controller, "requestAgain", 1);
    runtime::send(root, "setNeedsLayout", &[]);
    runtime::send(root, "layoutIfNeeded", &[]);
    assert!(
        view_state(root).needs_layout,
        "an explicit request from inside the callback survives"
    );
    runtime::send(root, "layoutIfNeeded", &[]);
    runtime::send(root, "layoutIfNeeded", &[]);
    assert_eq!(
        view_state(root).subviews.len(),
        3,
        "the explicit request runs exactly once more"
    );
    let external = runtime::send(runtime::alloc_instance(runtime::class_named("UIView")), "init", &[]);
    runtime::send(root, "addSubview:", &[external]);
    runtime::send(root, "layoutIfNeeded", &[]);
    assert_eq!(
        view_state(root).subviews.len(),
        5,
        "outside attachment still schedules parent layout"
    );
    view_set_frame(child, 0, Rect::new(0.0, 0.0, 20.0, 20.0));
    assert!(
        view_state(root).needs_layout,
        "outside resizing still schedules parent layout"
    );
    let clean_parent = runtime::send(runtime::alloc_instance(runtime::class_named("UIView")), "init", &[]);
    let dirty_child = runtime::send(runtime::alloc_instance(child_class), "init", &[]);
    runtime::send(clean_parent, "addSubview:", &[dirty_child]);
    runtime::send(clean_parent, "layoutIfNeeded", &[]);
    assert!(!view_state(clean_parent).needs_layout);
    property_set(dirty_child, "resizeParent", 1);
    runtime::send(dirty_child, "setNeedsLayout", &[]);
    runtime::send(clean_parent, "layoutIfNeeded", &[]);
    assert!(
        view_state(clean_parent).needs_layout,
        "a clean parent traversed for a dirty child still accepts size changes"
    );
    runtime::send(clean_parent, "layoutIfNeeded", &[]);
    assert!(!view_state(clean_parent).needs_layout);
}

/// Checks deferred layout passes, controller layout hooks, and immediate `-layoutIfNeeded`.
#[own_test]
fn views_are_laid_out_once_per_change_before_the_next_frame() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // One main turn throughout: another test's run loop would lay these views out in between.
    run_loop::as_main(check_layout_once_per_change);
}

fn check_layout_once_per_change() {
    static EVENTS: Mutex<Vec<(Id, &'static str)>> = Mutex::new(Vec::new());
    extern "C" fn layout(this: Id, _selector: Sel) {
        EVENTS.lock().unwrap().push((this, "layoutSubviews"));
    }
    extern "C" fn will_layout(this: Id, _selector: Sel) {
        EVENTS.lock().unwrap().push((this, "viewWillLayoutSubviews"));
    }
    extern "C" fn did_layout(this: Id, _selector: Sel) {
        EVENTS.lock().unwrap().push((this, "viewDidLayoutSubviews"));
    }
    let view_class = define_class("G32LayoutTestView", "UIView", 16);
    methods(view_class, &[("layoutSubviews", layout as usize)]);
    let controller_class = define_class("G32LayoutTestController", "UIViewController", 8);
    methods(
        controller_class,
        &[
            ("viewWillLayoutSubviews", will_layout as usize),
            ("viewDidLayoutSubviews", did_layout as usize),
        ],
    );
    let new_view = |class: Class, frame: Rect| view_init_with_frame(runtime::send(class, "alloc", &[]), 0, frame);
    let take = || std::mem::take(&mut *EVENTS.lock().unwrap());

    let root = new_view(view_class, screen_bounds());
    let controller = runtime::send(runtime::send(controller_class, "alloc", &[]), "init", &[]);
    runtime::send(controller, "setView:", &[root]);
    let window = new_view(runtime::class_named("UIWindow"), screen_bounds());
    window_set_root_controller(window, 0, controller);
    window_make_key_and_visible(window, 0);
    assert_eq!(
        take(),
        [
            (controller, "viewWillLayoutSubviews"),
            (root, "layoutSubviews"),
            (controller, "viewDidLayoutSubviews")
        ],
        "the root is laid out before it appears, as on UIKit"
    );
    let child = new_view(view_class, Rect::new(0.0, 0.0, 10.0, 10.0));
    runtime::send(root, "addSubview:", &[child]);
    assert!(take().is_empty(), "nothing is laid out before the run loop's pass");
    layout_pass();
    assert_eq!(
        take(),
        [
            (controller, "viewWillLayoutSubviews"),
            (root, "layoutSubviews"),
            (controller, "viewDidLayoutSubviews"),
            (child, "layoutSubviews")
        ]
    );
    layout_pass();
    assert!(take().is_empty(), "nothing changed: no layout");
    // Moving keeps the size: no layout. A new size lays out the view and its superview.
    view_set_frame(child, 0, Rect::new(5.0, 5.0, 10.0, 10.0));
    layout_pass();
    assert!(take().is_empty());
    view_set_frame(child, 0, Rect::new(5.0, 5.0, 20.0, 10.0));
    layout_pass();
    let events = take();
    assert_eq!(
        events
            .iter()
            .filter(|entry| *entry == &(child, "layoutSubviews"))
            .count(),
        1,
        "{events:x?}"
    );
    assert!(
        events.iter().position(|entry| entry == &(root, "layoutSubviews"))
            < events.iter().position(|entry| entry == &(child, "layoutSubviews")),
        "{events:x?}"
    );
    // setNeedsLayout waits for the pass; layoutIfNeeded doesn't.
    runtime::send(child, "setNeedsLayout", &[]);
    assert!(take().is_empty());
    runtime::send(child, "layoutIfNeeded", &[]);
    assert_eq!(take(), [(child, "layoutSubviews")]);
    layout_pass();
    assert!(take().is_empty());
    // Removing a subview lays out the view it left.
    runtime::send(child, "removeFromSuperview", &[]);
    layout_pass();
    assert_eq!(
        take(),
        [
            (controller, "viewWillLayoutSubviews"),
            (root, "layoutSubviews"),
            (controller, "viewDidLayoutSubviews")
        ]
    );
}

/// Checks that views added by a timer are laid out within the same run-loop turn.
#[own_test]
fn view_added_by_timer_is_laid_out_in_the_same_turn() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static LAID_OUT: Mutex<Vec<Id>> = Mutex::new(Vec::new());
    static PARTS: Mutex<Option<(Id, Id)>> = Mutex::new(None);
    extern "C" fn layout(this: Id, _selector: Sel) {
        LAID_OUT.lock().unwrap().push(this);
    }
    extern "C" fn add_now(_this: Id, _selector: Sel, _unused: Id) {
        let (window, view) = PARTS.lock().unwrap().expect("parts");
        runtime::send(window, "addSubview:", &[view]);
        runtime::send(view, "setNeedsLayout", &[]);
    }
    let view_class = define_class("TurnLayoutTestView", "UIView", 16);
    methods(
        view_class,
        &[("layoutSubviews", layout as usize), ("addNow:", add_now as usize)],
    );
    let window = view_init_with_frame(
        runtime::send(runtime::class_named("UIWindow"), "alloc", &[]),
        0,
        screen_bounds(),
    );
    window_make_key_and_visible(window, 0);
    let view = view_init_with_frame(
        runtime::send(view_class, "alloc", &[]),
        0,
        Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    *PARTS.lock().unwrap() = Some((window, view));
    let timer_class = runtime::class_named("NSTimer");
    let selector = runtime::sel("timerWithTimeInterval:target:selector:userInfo:repeats:");
    let make_timer: extern "C" fn(Class, Sel, f64, Id, Sel, Id, u8) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(timer_class, selector).unwrap()) };
    let timer = make_timer(timer_class, selector, 0.0, view, runtime::sel("addNow:"), 0, 0);
    let main_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
    run_loop::as_main(|| {
        // Use the loop this test drives and allow the timer in either default or tracking mode.
        let past = runtime::send(runtime::class_named("NSDate"), "distantPast", &[]);
        runtime::send(timer, "setFireDate:", &[past]);
        runtime::send(
            main_loop,
            "addTimer:forMode:",
            &[timer, string::make("kCFRunLoopCommonModes")],
        );
        run_loop::run_main_loop_briefly();
        assert!(
            LAID_OUT.lock().unwrap().contains(&view),
            "not laid out in the turn its timer added it"
        );
    });
}

/// Checks that `-renderInContext:` lays out offscreen views before drawing their subviews.
#[own_test]
fn picture_of_view_lays_it_out_first() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn layout(this: Id, _selector: Sel) {
        if view_state(this).subviews.is_empty() {
            let part = view_init_with_frame(
                runtime::send(runtime::class_named("UIView"), "alloc", &[]),
                0,
                Rect::new(0.0, 0.0, 4.0, 4.0),
            );
            runtime::send(
                part,
                "setBackgroundColor:",
                &[drawing::make_color([1.0, 0.0, 0.0, 1.0])],
            );
            runtime::send(this, "addSubview:", &[part]);
        }
    }
    let class = define_class("G32LaidOutWhenDrawnView", "UIView", 16);
    methods(class, &[("layoutSubviews", layout as usize)]);
    // Made the way the game's +[UIView(AENibView) view] makes it: no size, then sized.
    let card = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::default());
    send_rect(card, "setFrame:", Rect::new(0.0, 0.0, 4.0, 4.0));
    let context = drawing::test_begin_context(4.0, 4.0);
    runtime::send(runtime::send(card, "layer", &[]), "renderInContext:", &[context]);
    let pixels = drawing::test_end_context();
    assert_eq!(
        pixels.get(..4),
        Some(&[255, 0, 0, 255][..]),
        "the part added during layout is drawn"
    );
}

/// Checks that `-renderInContext:` clips bottom-aligned image views to their own bounds.
#[own_test]
fn picture_of_view_keeps_clipped_bottom_picture_inside() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let holder = view_init_with_frame(
        runtime::send(runtime::class_named("UIView"), "alloc", &[]),
        0,
        Rect::new(0.0, 0.0, 4.0, 8.0),
    );
    let fill = view_init_with_frame(
        runtime::send(runtime::class_named("UIImageView"), "alloc", &[]),
        0,
        Rect::new(0.0, 4.0, 4.0, 2.0),
    );
    let red = drawing::test_solid_image(4.0, 4.0, [1.0, 0.0, 0.0, 1.0]);
    runtime::send(fill, "setImage:", &[red]);
    runtime::send(fill, "setContentMode:", &[6]);
    runtime::send(fill, "setClipsToBounds:", &[1]);
    runtime::send(holder, "addSubview:", &[fill]);
    let context = drawing::test_begin_context(4.0, 8.0);
    runtime::send(runtime::send(holder, "layer", &[]), "renderInContext:", &[context]);
    let pixels = drawing::test_end_context();
    let red_rows: Vec<usize> = (0..8)
        .filter(|row| pixels[row * 16..row * 16 + 4] == [255, 0, 0, 255])
        .collect();
    assert_eq!(red_rows, [4, 5], "only the fill view's own rows are red");
}

/// Checks that views overriding `-drawRect:` render into layer contents once per display mark.
#[own_test]
fn views_with_their_own_draw_rect_draw_into_their_layer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static DRAWN: AtomicUsize = AtomicUsize::new(0);
    static GREEN: AtomicBool = AtomicBool::new(false);
    extern "C" fn draw(_this: Id, _selector: Sel, rect: Rect) {
        DRAWN.fetch_add(1, Ordering::SeqCst);
        let green = GREEN.load(Ordering::SeqCst);
        drawing::test_fill(
            rect,
            if green {
                [0.0, 1.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0, 1.0]
            },
        );
    }
    let class = define_class("G32SelfDrawnBar", "UIView", 16);
    methods(class, &[("drawRect:", draw as usize)]);
    let bar = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(5.0, 5.0, 10.0, 4.0));
    let plain = view_init_with_frame(
        runtime::send(runtime::class_named("UIView"), "alloc", &[]),
        0,
        Rect::new(0.0, 0.0, 30.0, 30.0),
    );
    runtime::send(plain, "addSubview:", &[bar]);
    let scale = screen_points().2;
    let first_pixel = |view: Id| {
        let contents = layers::contents(runtime::send(view, "layer", &[]));
        assert_ne!(contents, 0, "the drawing is the layer's contents");
        assert_eq!(
            drawing::cg_size(contents),
            Some(((10.0 * scale) as usize, (4.0 * scale) as usize))
        );
        drawing::straight_pixels(contents).unwrap()[..4].to_vec()
    };
    display_tree(plain);
    assert_eq!(DRAWN.load(Ordering::SeqCst), 1);
    assert_eq!(first_pixel(bar), [255, 0, 0, 255]);
    assert_eq!(
        layers::contents(runtime::send(plain, "layer", &[])),
        0,
        "a view without drawRect: draws nothing"
    );
    display_tree(plain);
    assert_eq!(DRAWN.load(Ordering::SeqCst), 1, "not drawn again unless asked");
    GREEN.store(true, Ordering::SeqCst);
    runtime::send(bar, "setNeedsDisplay", &[]);
    display_tree(plain);
    assert_eq!(DRAWN.load(Ordering::SeqCst), 2);
    assert_eq!(first_pixel(bar), [0, 255, 0, 255]);
}
