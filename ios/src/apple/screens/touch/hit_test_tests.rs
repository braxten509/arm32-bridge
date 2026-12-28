//! Unit tests for `UIView` hit-testing, exception guards, and letterbox pixel mapping.
//!
//! Used by `cargo test` via `super::hit_test_tests`. Uses `super::{delivery, geometry, hit_test,
//! objects}`, `screens::{typing, views}`, `core_data::{exception, string}`, `graphics::{eagl,
//! geometry}`, `shared::{object, properties}`, `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: undrawn/hidden/alpha hit-testing tests, event and exception tests, and
//! letterbox coordinate mapping tests.

use crate::apple::screens::views::count_as_shown;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::super::typing::TEST_LOCK;
use super::super::views::{screen_points, send_rect};
use super::delivery::deliver_in;
use super::geometry::window_to_points;
use super::hit_test::{hit_test, view_hit_test};
use super::objects::Phase;
use crate::apple::core_data::{exception, string};
use crate::apple::graphics::eagl;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

#[own_test]
fn touches_reach_views_inside_and_under_undrawn_views() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // Window holds full-screen game view, an undrawn scroll view with a drawn child, and a hidden view.
    let make_view = |frame: Rect| {
        let view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
        send_rect(view, "initWithFrame:", frame);
        view
    };
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    count_as_shown(window);
    send_rect(window, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    let (game, scroll, drawn, hidden) = (
        make_view(Rect::new(0.0, 0.0, 568.0, 320.0)),
        make_view(Rect::new(0.0, 0.0, 200.0, 200.0)),
        make_view(Rect::new(10.0, 10.0, 50.0, 50.0)),
        make_view(Rect::new(0.0, 0.0, 568.0, 320.0)),
    );
    property_set(scroll, "notDrawn", 1);
    runtime::send(hidden, "setHidden:", &[1]);
    for (parent, child) in [(window, game), (window, scroll), (scroll, drawn), (window, hidden)] {
        runtime::send(parent, "addSubview:", &[child]);
    }
    let at = |x, y| hit_test(window, Point { x, y });
    assert_eq!(at(20.0, 20.0), drawn, "drawn view inside the undrawn scroll view");
    assert_eq!(at(100.0, 100.0), game, "undrawn scroll view lets the tap through");
    assert_eq!(at(300.0, 100.0), game);
}

/// Checks that hit-testing queries `-isHidden`, `-alpha`, and `-isUserInteractionEnabled` via messaging.
#[own_test]
fn hit_testing_asks_the_views() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn note(this: Id, _: Sel, _touches: Id, _event: Id) {
        HEARD.lock().unwrap().push(string::describe_class_of(this));
    }
    extern "C" fn yes(_this: Id, _: Sel) -> bool {
        true
    }
    let back = define_class("TouchTestBackView", "UIView", 8);
    methods(back, &[("touchesBegan:withEvent:", note as usize)]);
    let hidden = define_class("TouchTestSaysHidden", "UIView", 8);
    methods(
        hidden,
        &[("touchesBegan:withEvent:", note as usize), ("isHidden", yes as usize)],
    );
    let new_view = |class: Class| {
        let view = runtime::send(class, "alloc", &[]);
        send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
        view
    };
    let window = new_view(runtime::class_named("UIWindow"));
    count_as_shown(window);
    let behind = new_view(back);
    runtime::send(window, "addSubview:", &[behind]);
    let front = new_view(hidden);
    runtime::send(window, "addSubview:", &[front]);
    assert_eq!(
        hit_test(window, Point { x: 30.0, y: 30.0 }),
        behind,
        "the view that says it is hidden is skipped"
    );
    runtime::send(front, "removeFromSuperview", &[]);
    let faint = new_view(back);
    let selector = runtime::sel("setAlpha:");
    let set_alpha: extern "C" fn(Id, Sel, f64) =
        unsafe { std::mem::transmute(runtime::imp_for(faint, selector).unwrap()) };
    set_alpha(faint, selector, 0.02);
    runtime::send(window, "addSubview:", &[faint]);
    assert_eq!(
        hit_test(window, Point { x: 30.0, y: 30.0 }),
        faint,
        "a hardly visible view still takes touches"
    );
    set_alpha(faint, selector, 0.01);
    assert_eq!(
        hit_test(window, Point { x: 30.0, y: 30.0 }),
        behind,
        "alpha 0.01 counts as see-through, as on Apple's simulator"
    );
    HEARD.lock().unwrap().clear();
}

/// Checks that a new touch passes its `UIEvent` into `-[UIWindow hitTest:withEvent:]`.
#[own_test]
fn new_touches_are_hit_tested_with_their_event() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static EVENT: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn hit(_: Id, _: Sel, _point: Point, event: Id) -> Id {
        EVENT.store(event, Ordering::SeqCst);
        0
    }
    let class = define_class("TouchTestEventWindow", "UIWindow", 16);
    methods(class, &[("hitTest:withEvent:", hit as usize)]);
    let window = runtime::send(class, "alloc", &[]);
    send_rect(window, "initWithFrame:", Rect::new(0.0, 0.0, 100.0, 100.0));
    deliver_in(window, 9901, Phase::Began, Point { x: 5.0, y: 5.0 });
    deliver_in(window, 9901, Phase::Ended, Point { x: 5.0, y: 5.0 });
    let event = EVENT.load(Ordering::SeqCst);
    assert_ne!(event, 0, "hitTest:withEvent: got the touch's event");
    assert_eq!(string::describe_class_of(event), "UIEvent");
}

/// Verifies `-alpha` is skipped while a 32-bit guest exception is pending.
#[own_test]
fn hit_testing_asks_no_alpha_while_an_exception_is_on_its_way() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn alpha(_: Id, _: Sel) -> f64 {
        ASKED.fetch_add(1, Ordering::SeqCst);
        1.0
    }
    let class = define_class("TouchTestAlphaView", "UIView", 16);
    methods(class, &[("alpha", alpha as usize)]);
    let view = runtime::send(class, "alloc", &[]);
    send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 10.0, 10.0));
    let (found, raised) = exception::catching(|| {
        exception::raise(view);
        view_hit_test(view, Point { x: 1.0, y: 1.0 }, 0)
    });
    assert_eq!((found, raised), (0, Some(view)));
    assert_eq!(ASKED.load(Ordering::SeqCst), 0, "alpha wasn't sent");
}

#[own_test]
fn window_pixels_map_through_the_letterbox() {
    let (wide, high, _) = screen_points();
    let (x0, _, x1, _) = eagl::picture_area(2400, 1080);
    let centre = window_to_points(1200.0, 540.0, 2400, 1080);
    assert!((centre.x - wide / 2.0).abs() < 0.5 && (centre.y - high / 2.0).abs() < 0.5);
    let left = window_to_points(x0 as f64, 0.0, 2400, 1080);
    assert!(left.x.abs() < 0.01 && left.y.abs() < 0.01);
    let bar = window_to_points(0.0, 1079.0, 2400, 1080);
    assert_eq!(bar.x, 0.0);
    assert!((bar.y - high).abs() < 1.0);
    let right = window_to_points(x1 as f64, 1080.0, 2400, 1080);
    assert!((right.x - wide).abs() < 0.01 && (right.y - high).abs() < 0.01);
}

#[own_test]
fn touches_land_where_the_picture_is_drawn_with_an_odd_spare_row() {
    // GL counts `picture_area` y from the bottom, so an odd spare row sits at the top.
    let (wide, high, _) = screen_points();
    let width = (wide * 3.0).round() as i32;
    let height = (high * 3.0).round() as i32 + 507;
    let (x0, y0, x1, y1) = eagl::picture_area(width, height);
    assert_eq!((height - (y1 - y0)) % 2, 1, "an odd number of spare rows");
    let (top, bottom) = (height - y1, height - y0);
    let first = window_to_points(x0 as f64, top as f64, width, height);
    assert!(first.y.abs() < 0.01, "the picture's top row is its top: {first:?}");
    let last = window_to_points(x1 as f64, bottom as f64, width, height);
    assert!((last.y - high).abs() < 0.01, "its bottom row is its bottom: {last:?}");
}
