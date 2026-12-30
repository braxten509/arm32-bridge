//! Unit tests for `UIScrollView` content offsets, finger dragging, rotated views, and nesting.
//!
//! Used by Cargo test builds via `super::scroll_drag_tests`. Covers relayout on scroll, pixel
//! rounding and bounds sync, pan slop and `delaysContentTouches`, enabled buttons retaining
//! touches, dragging in and of rotated views, and nested scroll-view axis resolution.
//!
//! Uses `super::{control, helpers, scroll, scroll_motion}`, `core_data::run_loop`,
//! `graphics::geometry`, `screens::{touch, typing, views}`, `shared::object`,
//! `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: content-offset tests, drag and tap tests, button-in-scroll tests,
//! rotated scroll tests, and nested scroll tests.

use crate::apple::screens::views::count_as_shown;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::control::{TOUCH_CANCEL, TOUCH_UP_INSIDE};
use super::helpers::{new_object, new_view, new_view_named, send_point};
use super::scroll::content_offset_of;
use super::scroll_motion::stop_all_coasting;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{apply, Point, Rect, Size, Transform};
use crate::apple::screens::touch::{content_delay_passed, deliver_in, touch_seq, view_to_window, Phase};
use crate::apple::screens::typing::TEST_LOCK;
use crate::apple::screens::views::{screen_points, send_rect};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::run;

/// Changing a scroll view's content offset triggers `-layoutSubviews`, while repeating it does not.
#[own_test]
fn scrolling_lays_the_scroll_view_out_again() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static LAID_OUT: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn layout(_: Id, _: Sel) {
        LAID_OUT.fetch_add(1, Ordering::SeqCst);
    }
    let class = define_class("G32DynamicRow", "UIScrollView", 16);
    methods(class, &[("layoutSubviews", layout as usize)]);
    let row = new_view(class, Rect::new(0.0, 0.0, 100.0, 50.0));
    let offset = |x: f64| {
        let selector = runtime::sel("setContentOffset:");
        let function: extern "C" fn(Id, Sel, Point) =
            unsafe { std::mem::transmute(runtime::imp_for(row, selector).unwrap()) };
        function(row, selector, Point { x, y: 0.0 });
        runtime::send(row, "layoutIfNeeded", &[]);
        LAID_OUT.load(Ordering::SeqCst)
    };
    let first = offset(0.0);
    assert_eq!(offset(40.0), first + 1, "laid out after moving");
    assert_eq!(offset(40.0), first + 1, "not again for the same offset");
}

/// `-setContentOffset:` rounds to screen pixels, routes through `-setBounds:`, and notifies delegates.
#[own_test]
fn content_offset_moves_only_when_it_changes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn did_scroll(_this: Id, _: Sel, _scroll: Id) {
        HEARD.lock().unwrap().push("didScroll".to_string());
    }
    extern "C" fn set_bounds(this: Id, selector: Sel, bounds: Rect) {
        HEARD.lock().unwrap().push(format!("setBounds {}", bounds.origin.x));
        let class = runtime::class_named("UIScrollView");
        let found = lock().lookup(class, selector);
        if let Some(imp) = found {
            unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect)>(imp)(this, selector, bounds) };
        }
    }
    let delegate_class = define_class("OffsetTestDelegate", "NSObject", 8);
    methods(delegate_class, &[("scrollViewDidScroll:", did_scroll as usize)]);
    let scroll_class = define_class("OffsetTestScroll", "UIScrollView", 8);
    methods(scroll_class, &[("setBounds:", set_bounds as usize)]);
    let scroll = new_view(scroll_class, Rect::new(0.0, 0.0, 100.0, 100.0));
    runtime::send(scroll, "setDelegate:", &[new_object("OffsetTestDelegate")]);
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    let offset = || {
        let selector = runtime::sel("contentOffset");
        let function: extern "C" fn(Id, Sel) -> Point =
            unsafe { std::mem::transmute(runtime::imp_for(scroll, selector).unwrap()) };
        function(scroll, selector)
    };
    send_point(scroll, "setContentOffset:", Point::default());
    send_point(scroll, "setContentOffset:", Point::default());
    assert!(heard().is_empty(), "no change, nothing told");
    let scale = screen_points().2;
    send_point(scroll, "setContentOffset:", Point { x: 10.3, y: 0.0 });
    let x = (10.3 * scale).round() / scale;
    assert_eq!(heard(), [format!("setBounds {x}"), "didScroll".to_string()]);
    assert_eq!(offset().x, x, "rounded to the screen's pixels");
    send_rect(scroll, "setBounds:", Rect::new(30.0, 0.0, 100.0, 100.0));
    assert_eq!(offset().x, 30.0, "the bounds origin is the content offset");
}

/// Drags past pan slop scroll the content while quick taps still reach the content view.
///
/// Verifies `delaysContentTouches`, cancellation when dragging begins after content received the
/// touch, clamping without bouncing, `isDragging`/`isTracking`, and plain tap delivery.
#[own_test]
fn drag_scrolls_and_short_tap_still_reaches_content() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(drag_scrolls_and_tap_reaches);
}

/// Enabled buttons inside a scroll view retain a drag once they receive the touch.
#[own_test]
fn pressed_button_keeps_finger_in_scroll_view() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(pressed_button_keeps_finger);
}

/// Scroll views inside a rotated root view measure finger movement in their own coordinate frame.
#[own_test]
fn scroll_view_in_turned_view_follows_finger_on_screen() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(turned_scroll);
}

/// A list laid on its side, as old games make a row, moves along a finger that goes sideways.
#[own_test]
fn list_on_its_side_follows_sideways_finger() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(list_on_its_side);
}

/// Nested scroll views let the innermost movable view claim each drag axis.
#[own_test]
fn nested_scroll_views_scroll_the_innermost_that_moves_on_the_axis() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(nested_scrolls);
}

fn drag_scrolls_and_tap_reaches() {
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    extern "C" fn note(_this: Id, selector: Sel, _: Id, _: Id) {
        HEARD
            .lock()
            .unwrap()
            .push(lock().sel_name(selector).trim_end_matches(":withEvent:").to_string());
    }
    let content_class = define_class("ScrollTestContent", "UIView", 8);
    let touches = [
        "touchesBegan:withEvent:",
        "touchesMoved:withEvent:",
        "touchesEnded:withEvent:",
        "touchesCancelled:withEvent:",
    ];
    methods(content_class, &touches.map(|name| (name, note as usize)));

    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    runtime::send(window, "addSubview:", &[scroll]);
    let content = new_view_named("ScrollTestContent", Rect::new(0.0, 0.0, 200.0, 600.0));
    runtime::send(scroll, "addSubview:", &[content]);
    set_content_size(scroll, 200.0, 600.0);

    let offset_y = || content_offset_of(scroll).y;
    let dragging = || runtime::send(scroll, "isDragging", &[]) & 0xFF != 0;
    let tracking = || runtime::send(scroll, "isTracking", &[]) & 0xFF != 0;

    let finger = 762;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 150.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 145.0 });
    assert!(heard().is_empty(), "held back for its first 0.15 s");
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 130.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 130.0 });
    assert!(heard().is_empty(), "the swipe went to the scroll view only");
    assert_eq!(offset_y(), 15.0);
    // The next finger must find it at rest: one that catches it on its way does nothing else.
    stop_all_coasting();
    send_point(scroll, "setContentOffset:", Point::default());

    let finger = 760;
    runtime::send(scroll, "setBounces:", &[0]);
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 150.0 });
    content_delay_passed(finger, touch_seq(finger));
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 145.0 });
    assert_eq!(offset_y(), 0.0, "under the slop: not yet scrolling");
    assert_eq!(
        heard(),
        ["touchesBegan", "touchesMoved"],
        "the content has the touch under the slop"
    );
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 135.0 });
    assert_eq!(offset_y(), 10.0, "the slop-crossing move scrolls by its own motion");
    assert!(
        dragging() && tracking(),
        "dragging and tracking while the finger is down"
    );
    assert_eq!(
        heard(),
        ["touchesCancelled"],
        "the scroll view took the touch: the content's is cancelled"
    );
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 100.0 });
    assert_eq!(offset_y(), 45.0, "each move scrolls by the finger's motion");
    assert!(heard().is_empty(), "no more touches for the content once taken");
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: -1000.0 });
    assert_eq!(offset_y(), 400.0, "clamped to contentSize - bounds");
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: -1000.0 });
    assert!(!dragging() && !tracking(), "not dragging once the finger is up");
    stop_all_coasting();

    let finger = 761;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 100.0 });
    assert_eq!(
        heard(),
        ["touchesBegan", "touchesEnded"],
        "a short tap stays a tap for the content"
    );
    assert_eq!(offset_y(), 400.0, "the tap did not scroll");
}

fn pressed_button_keeps_finger() {
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn note(_this: Id, selector: Sel, _: Id, _: Id) {
        HEARD.lock().unwrap().push(lock().sel_name(selector));
    }
    let target_class = define_class("ScrollButtonTestTarget", "NSObject", 8);
    methods(
        target_class,
        &[("up:event:", note as usize), ("cancel:event:", note as usize)],
    );
    let target = new_object("ScrollButtonTestTarget");
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    runtime::send(window, "addSubview:", &[scroll]);
    set_content_size(scroll, 600.0, 200.0);
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    send_rect(button, "setFrame:", Rect::new(50.0, 50.0, 100.0, 50.0));
    runtime::send(scroll, "addSubview:", &[button]);
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[target, runtime::sel("up:event:"), TOUCH_UP_INSIDE],
    );
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[target, runtime::sel("cancel:event:"), TOUCH_CANCEL],
    );

    let finger = 765;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 75.0 });
    assert!(
        runtime::send(button, "isHighlighted", &[]) & 0xFF == 0,
        "not pressed during the first 0.15 s"
    );
    content_delay_passed(finger, touch_seq(finger));
    assert!(
        runtime::send(button, "isHighlighted", &[]) & 0xFF != 0,
        "pressed once the delay passed"
    );
    deliver_in(window, finger, Phase::Moved, Point { x: 60.0, y: 75.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 60.0, y: 75.0 });
    assert_eq!(
        content_offset_of(scroll).x,
        0.0,
        "the scroll view left the button its finger"
    );
    assert_eq!(std::mem::take(&mut *HEARD.lock().unwrap()), ["up:event:"]);

    runtime::send(scroll, "setDelaysContentTouches:", &[0]);
    assert!(runtime::send(scroll, "delaysContentTouches", &[]) & 0xFF == 0);
    deliver_in(window, 766, Phase::Began, Point { x: 100.0, y: 75.0 });
    assert!(
        runtime::send(button, "isHighlighted", &[]) & 0xFF != 0,
        "no delay: pressed at once"
    );
    deliver_in(window, 766, Phase::Cancelled, Point { x: 100.0, y: 75.0 });
}

/// Turns a view by 90 degrees: clockwise for 1, the other way for -1.
fn quarter_turn(view: Id, way: f64) {
    let selector = runtime::sel("setTransform:");
    let turn: extern "C" fn(Id, Sel, Transform) =
        unsafe { std::mem::transmute(runtime::imp_for(view, selector).unwrap()) };
    let transform = Transform {
        a: 0.0,
        b: way,
        c: -way,
        d: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    turn(view, selector, transform);
}

fn list_on_its_side() {
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let list = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 100.0, 200.0));
    runtime::send(window, "addSubview:", &[list]);
    set_content_size(list, 100.0, 1000.0);
    quarter_turn(list, -1.0);
    send_point(list, "setCenter:", Point { x: 160.0, y: 240.0 });

    let finger = 791;
    for (phase, x) in [(Phase::Began, 200.0), (Phase::Moved, 180.0), (Phase::Moved, 150.0)] {
        deliver_in(window, finger, phase, Point { x, y: 240.0 });
    }
    let offset = content_offset_of(list);
    deliver_in(window, finger, Phase::Ended, Point { x: 150.0, y: 240.0 });
    assert_eq!((offset.x, offset.y), (0.0, 50.0), "the list went as far as the finger");
}

fn turned_scroll() {
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 568.0));
    count_as_shown(window);
    let root = new_view_named("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(window, "addSubview:", &[root]);
    quarter_turn(root, 1.0);
    send_point(root, "setCenter:", Point { x: 160.0, y: 284.0 });
    let row = new_view_named("UIScrollView", Rect::new(100.0, 100.0, 200.0, 100.0));
    runtime::send(root, "addSubview:", &[row]);
    let cards = new_view_named("UIView", Rect::new(0.0, 0.0, 1000.0, 100.0));
    runtime::send(row, "addSubview:", &[cards]);
    set_content_size(row, 1000.0, 100.0);
    let on_screen = |x: f64, y: f64| {
        let (x, y) = apply(view_to_window(root), x, y);
        Point { x, y }
    };
    let offset_x = || content_offset_of(row).x;

    let finger = 790;
    deliver_in(window, finger, Phase::Began, on_screen(250.0, 150.0));
    deliver_in(window, finger, Phase::Moved, on_screen(230.0, 150.0));
    deliver_in(window, finger, Phase::Moved, on_screen(200.0, 150.0));
    assert_eq!(
        offset_x(),
        50.0,
        "the slop-crossing move, then each move, scroll by the finger's motion"
    );
    deliver_in(window, finger, Phase::Ended, on_screen(200.0, 150.0));
}

fn nested_scrolls() {
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let outer = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 300.0, 300.0));
    runtime::send(window, "addSubview:", &[outer]);
    let inner = new_view_named("UIScrollView", Rect::new(10.0, 10.0, 200.0, 200.0));
    runtime::send(outer, "addSubview:", &[inner]);
    let content = new_view_named("UIView", Rect::new(0.0, 0.0, 500.0, 200.0));
    runtime::send(inner, "addSubview:", &[content]);
    set_content_size(outer, 300.0, 600.0);
    set_content_size(inner, 500.0, 200.0);
    let offset_x = |view: Id| content_offset_of(view).x;
    let offset_y = |view: Id| content_offset_of(view).y;

    let finger = 780;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 70.0, y: 100.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 70.0, y: 100.0 });
    assert_eq!(offset_x(inner), 30.0, "the inner view scrolled horizontally");
    assert_eq!(offset_y(outer), 0.0, "the outer view did not move");

    let finger = 781;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 70.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 70.0 });
    assert_eq!(offset_y(outer), 30.0, "the outer view scrolled vertically");
    assert_eq!(offset_x(inner), 30.0, "the inner view kept its horizontal offset");
}

fn set_content_size(view: Id, width: f64, height: f64) {
    let selector = runtime::sel("setContentSize:");
    let function: extern "C" fn(Id, Sel, Size) =
        unsafe { std::mem::transmute(runtime::imp_for(view, selector).unwrap()) };
    function(view, selector, Size { width, height });
}
