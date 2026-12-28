//! Unit tests for `UIScrollView` slides, bouncing, paging, target offsets, holds, and coasting.
//!
//! Used by Cargo test builds via `super::scroll_motion_tests`. Covers animated offsets, bounce
//! rubber-banding and snap-back, paging flicks, delegate target-offset overrides, simultaneous
//! recognizer/scroll touch holds, held-touch timestamp replay, and inertial coasting.
//!
//! Uses `super::{helpers, scroll, scroll_motion}`, `screens::gestures`, `core_data::run_loop`,
//! `graphics::geometry`, `screens::{touch, typing}`, `shared::object`, `apple_objects::runtime`,
//! and `loader::run`.
//!
//! Main parts, in order: slide/bounce/paging tests, target-offset delegate tests, touch-hold
//! replay tests, inertial coasting tests, and shared helpers.

use crate::apple::screens::views::count_as_shown;
use std::sync::{Mutex, Once};

use super::helpers::{new_object, new_view_named, send_point};
use super::scroll::{content_offset_of, AXIS_HORIZONTAL};
use super::scroll_motion::{coast_step, page_target, slide_step, start_coast, COAST_RATE};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::gestures::set_speed;
use crate::apple::screens::touch::{content_delay_passed, deliver_in, touch_seq, Phase};
use crate::apple::screens::typing::TEST_LOCK;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::run;

/// Long enough for any of these movements to be over, on the clock the steps are told.
const REST: f64 = 10.0;

/// Animated content offsets slide over 0.3 s, overscroll rubber-bands and bounces, and paging settles.
#[own_test]
fn scroll_views_slide_bounce_and_page() {
    let _still = run_loop::hold_media_time();
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(slide_bounce_and_page);
}

/// Paging advances in the flick direction above threshold velocity and snaps to nearest when slow.
#[own_test]
fn flick_turns_the_page() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    set_content_size(scroll, 600.0, 200.0);
    let page = |velocity: f64| page_target(scroll, AXIS_HORIZONTAL, Point { x: velocity, y: 0.0 }).x;
    send_point(scroll, "setContentOffset:", Point { x: 80.0, y: 0.0 });
    assert_eq!(page(400.0), 200.0, "flicked on to the next page");
    assert_eq!(page(100.0), 0.0, "slow: the nearer page");
    send_point(scroll, "setContentOffset:", Point { x: 120.0, y: 0.0 });
    assert_eq!(page(-400.0), 0.0, "flicked back");
}

/// Delegate `scrollViewWillEndDragging:withVelocity:targetContentOffset:` overrides the stop offset.
#[own_test]
fn delegate_chooses_where_drag_stops() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(delegate_chooses_stop);
}

/// A failing gesture recognizer does not shorten a scroll view's 0.15 s content-touch delay.
#[own_test]
fn touch_waits_for_every_hold() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(every_hold);
}

/// Held touches replay original phase, location, timestamps, and finger counts when released.
#[own_test]
fn content_hears_held_touch_as_it_was() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(held_touch_as_it_was);
}

/// A fast release coasts with deceleration and stops once speed drops below threshold.
#[own_test]
fn flick_coasts_and_stops() {
    let _still = run_loop::hold_media_time();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(flick_coasts_and_stops_impl);
}

/// Content that a finger catches past its end comes back once the finger is lifted.
#[own_test]
fn caught_past_the_end_springs_back() {
    let _still = run_loop::hold_media_time();
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(caught_past_the_end_springs_back_impl);
}

fn slide_bounce_and_page() {
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn note(_this: Id, selector: Sel, _scroll: Id) {
        HEARD.lock().unwrap().push(lock().sel_name(selector));
    }
    let delegate_class = define_class("SlideTestDelegate", "NSObject", 8);
    methods(
        delegate_class,
        &[
            ("scrollViewDidEndScrollingAnimation:", note as usize),
            ("scrollViewDidEndDecelerating:", note as usize),
        ],
    );
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    runtime::send(window, "addSubview:", &[scroll]);
    runtime::send(scroll, "setDelegate:", &[new_object("SlideTestDelegate")]);
    let content = new_view_named("UIView", Rect::new(0.0, 0.0, 600.0, 200.0));
    runtime::send(scroll, "addSubview:", &[content]);
    set_content_size(scroll, 600.0, 200.0);
    let x = || content_offset_of(scroll).x;

    let selector = runtime::sel("setContentOffset:animated:");
    let animated: extern "C" fn(Id, Sel, Point, u8) =
        unsafe { std::mem::transmute(runtime::imp_for(scroll, selector).unwrap()) };
    animated(scroll, selector, Point { x: 200.0, y: 0.0 }, 1);
    assert_eq!(x(), 0.0, "not there at once");
    let later = run_loop::media_time() + 1.0;
    slide_step(scroll, later - 0.85);
    assert!(x() > 0.0 && x() < 200.0, "on its way: {}", x());
    slide_step(scroll, later);
    assert_eq!(x(), 200.0);
    assert_eq!(heard(), ["scrollViewDidEndScrollingAnimation:"]);

    send_point(scroll, "setContentOffset:", Point { x: 400.0, y: 0.0 });
    let finger = 767;
    deliver_in(window, finger, Phase::Began, Point { x: 150.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 130.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 90.0, y: 100.0 });
    assert!(
        x() > 400.0 && x() < 460.0,
        "past the end, but less than the finger's 60 points"
    );
    deliver_in(window, finger, Phase::Ended, Point { x: 90.0, y: 100.0 });
    assert!(runtime::send(scroll, "isDecelerating", &[]) & 0xFF != 0, "sliding back");
    coast_step(scroll, run_loop::media_time() + REST);
    assert_eq!(x(), 400.0, "back at the end");
    assert_eq!(heard(), ["scrollViewDidEndDecelerating:"]);

    runtime::send(scroll, "setPagingEnabled:", &[1]);
    send_point(scroll, "setContentOffset:", Point::default());
    let finger = 768;
    deliver_in(window, finger, Phase::Began, Point { x: 150.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 30.0, y: 100.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 30.0, y: 100.0 });
    assert_eq!(x(), 120.0, "not snapped at once");
    coast_step(scroll, run_loop::media_time() + REST);
    assert_eq!(x(), 200.0, "on the next page");
    assert_eq!(heard(), ["scrollViewDidEndDecelerating:"]);
}

fn delegate_chooses_stop() {
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static TOLD: Mutex<Option<(Point, Point)>> = Mutex::new(None);
    extern "C" fn will_end(_this: Id, _: Sel, _scroll: Id, velocity: Point, target: *mut Point) {
        HEARD.lock().unwrap().push("willEndDragging".into());
        *TOLD.lock().unwrap() = Some((velocity, unsafe { *target }));
        unsafe { *target = Point { x: 200.0, y: 0.0 } };
    }
    extern "C" fn did_end(_this: Id, _: Sel, _scroll: Id, decelerate: u8) {
        HEARD.lock().unwrap().push(format!("didEndDragging {decelerate}"));
    }
    extern "C" fn note(_this: Id, selector: Sel, _scroll: Id) {
        HEARD.lock().unwrap().push(lock().sel_name(selector));
    }
    let delegate_class = define_class("StopTestDelegate", "NSObject", 8);
    methods(
        delegate_class,
        &[
            (
                "scrollViewWillEndDragging:withVelocity:targetContentOffset:",
                will_end as usize,
            ),
            ("scrollViewDidEndDragging:willDecelerate:", did_end as usize),
            ("scrollViewDidEndDecelerating:", note as usize),
        ],
    );
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    runtime::send(window, "addSubview:", &[scroll]);
    runtime::send(scroll, "setDelegate:", &[new_object("StopTestDelegate")]);
    runtime::send(
        scroll,
        "addSubview:",
        &[new_view_named("UIView", Rect::new(0.0, 0.0, 600.0, 200.0))],
    );
    set_content_size(scroll, 600.0, 200.0);

    let finger = 772;
    deliver_in(window, finger, Phase::Began, Point { x: 150.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 130.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 90.0, y: 100.0 });
    assert_eq!(content_offset_of(scroll).x, 60.0);
    let pan = runtime::send(scroll, "panGestureRecognizer", &[]);
    set_speed(pan, Point { x: -500.0, y: 0.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 90.0, y: 100.0 });
    let (velocity, target) = TOLD.lock().unwrap().take().expect("told where it would stop");
    assert_eq!((velocity.x, velocity.y), (0.5, 0.0), "content points a millisecond");
    let coast = 500.0 / (-1000.0 * COAST_RATE.ln());
    assert!(
        (target.x - (60.0 + coast)).abs() < 0.01 && target.y == 0.0,
        "where the slow-down stops: {target:?}"
    );
    coast_step(scroll, run_loop::media_time() + REST);
    assert_eq!(content_offset_of(scroll).x, 200.0, "stopped at the delegate's target");
    assert_eq!(
        std::mem::take(&mut *HEARD.lock().unwrap()),
        ["willEndDragging", "didEndDragging 1", "scrollViewDidEndDecelerating:"]
    );

    runtime::send(scroll, "setPagingEnabled:", &[1]);
    send_point(scroll, "setContentOffset:", Point::default());
    let finger = 773;
    deliver_in(window, finger, Phase::Began, Point { x: 150.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 30.0, y: 100.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 30.0, y: 100.0 });
    assert!(TOLD.lock().unwrap().is_none(), "not asked while paging");
    coast_step(scroll, run_loop::media_time() + REST);
    assert_eq!(content_offset_of(scroll).x, 200.0, "on its page");
    HEARD.lock().unwrap().clear();
}

fn every_hold() {
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    extern "C" fn note(_this: Id, selector: Sel, _: Id, _: Id) {
        HEARD
            .lock()
            .unwrap()
            .push(lock().sel_name(selector).trim_end_matches(":withEvent:").to_string());
    }
    let content_class = define_class("EveryHoldTestContent", "UIView", 8);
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
    let content = new_view_named("EveryHoldTestContent", Rect::new(0.0, 0.0, 200.0, 600.0));
    runtime::send(scroll, "addSubview:", &[content]);
    set_content_size(scroll, 200.0, 600.0);
    let tap = runtime::send(
        runtime::send(runtime::class_named("UITapGestureRecognizer"), "alloc", &[]),
        "initWithTarget:action:",
        &[0, 0],
    );
    runtime::send(tap, "setDelaysTouchesBegan:", &[1]);
    runtime::send(content, "addGestureRecognizer:", &[tap]);

    let finger = 771;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 130.0, y: 100.0 });
    assert!(heard().is_empty(), "still within the scroll view's 0.15 s");
    content_delay_passed(finger, touch_seq(finger));
    assert_eq!(heard(), ["touchesBegan", "touchesMoved"]);
    deliver_in(window, finger, Phase::Ended, Point { x: 130.0, y: 100.0 });
    assert_eq!(heard(), ["touchesEnded"]);
}

fn held_touch_as_it_was() {
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static STAMPS: Mutex<Vec<(f64, f64, usize)>> = Mutex::new(Vec::new());
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    extern "C" fn note(this: Id, selector: Sel, touches: Id, event: Id) {
        let touch = runtime::send(touches, "anyObject", &[]);
        let phase = runtime::send(touch, "phase", &[]);
        let location_selector = runtime::sel("locationInView:");
        let at: extern "C" fn(Id, Sel, Id) -> Point =
            unsafe { std::mem::transmute(runtime::imp_for(touch, location_selector).unwrap()) };
        let y = at(touch, location_selector, this).y;
        HEARD.lock().unwrap().push(format!(
            "{} {phase} {y}",
            lock().sel_name(selector).trim_end_matches(":withEvent:")
        ));
        let stamp_selector = runtime::sel("timestamp");
        let stamp: extern "C" fn(Id, Sel) -> f64 =
            unsafe { std::mem::transmute(runtime::imp_for(touch, stamp_selector).unwrap()) };
        let event_stamp: extern "C" fn(Id, Sel) -> f64 =
            unsafe { std::mem::transmute(runtime::imp_for(event, stamp_selector).unwrap()) };
        let fingers = runtime::send(runtime::send(event, "allTouches", &[]), "count", &[]);
        STAMPS.lock().unwrap().push((
            stamp(touch, stamp_selector),
            event_stamp(event, stamp_selector),
            fingers,
        ));
    }
    let content_class = define_class("HeldTouchTestContent", "UIView", 8);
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
    runtime::send(
        scroll,
        "addSubview:",
        &[new_view_named(
            "HeldTouchTestContent",
            Rect::new(0.0, 0.0, 200.0, 600.0),
        )],
    );
    set_content_size(scroll, 200.0, 600.0);
    let finger = 769;

    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    let first = touch_seq(finger);
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 100.0 });
    heard();
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 110.0 });
    content_delay_passed(finger, first);
    assert!(heard().is_empty(), "the old touch's 0.15 s doesn't release the new one");
    content_delay_passed(finger, touch_seq(finger));
    assert_eq!(heard(), ["touchesBegan 0 110"]);
    deliver_in(window, finger, Phase::Cancelled, Point { x: 100.0, y: 110.0 });
    heard();

    STAMPS.lock().unwrap().clear();
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    deliver_in(window, 770, Phase::Began, Point { x: 300.0, y: 300.0 });
    deliver_in(window, finger, Phase::Moved, Point { x: 100.0, y: 102.0 });
    content_delay_passed(finger, touch_seq(finger));
    assert_eq!(heard(), ["touchesBegan 0 100", "touchesMoved 1 102"]);
    let stamps = std::mem::take(&mut *STAMPS.lock().unwrap());
    let (began, moved) = (stamps[0], stamps[1]);
    assert!(began.0 < moved.0, "the touch's time when it began: {stamps:?}");
    assert_eq!(began.1, began.0, "the event's time when the finger went down");
    assert_eq!(moved.1, moved.0, "the event's time at the move");
    assert_eq!(
        began.2 + 1,
        moved.2,
        "the second finger joined the event after the first went down"
    );
    deliver_in(window, 770, Phase::Ended, Point { x: 300.0, y: 300.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 102.0 });
    assert_eq!(heard(), ["touchesEnded 3 102"]);

    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 100.0 });
    assert_eq!(heard(), ["touchesBegan 0 100", "touchesEnded 3 100"]);
}

fn flick_coasts_and_stops_impl() {
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    runtime::send(window, "addSubview:", &[scroll]);
    set_content_size(scroll, 200.0, 2000.0);
    let offset_y = || content_offset_of(scroll).y;
    let decelerating = || runtime::send(scroll, "isDecelerating", &[]) & 0xFF != 0;

    start_coast(scroll, Point { x: 0.0, y: 500.0 });
    assert!(decelerating(), "coasting once the finger flicks");
    let mut time = run_loop::media_time();
    let mut last = offset_y();
    let mut moved = false;
    for _ in 0..200 {
        time += 1.0 / 60.0;
        if !coast_step(scroll, time) {
            break;
        }
        if offset_y() > last {
            moved = true;
        }
        last = offset_y();
    }
    assert!(moved, "the content coasted along");
    assert!(!decelerating(), "the coast stopped");
    let stopped = offset_y();
    coast_step(scroll, time + 1.0);
    assert_eq!(offset_y(), stopped, "nothing moves after the coast stopped");
}

fn caught_past_the_end_springs_back_impl() {
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let scroll = new_view_named("UIScrollView", Rect::new(0.0, 0.0, 200.0, 200.0));
    runtime::send(window, "addSubview:", &[scroll]);
    set_content_size(scroll, 200.0, 1000.0);
    let last_place = 800.0;
    let offset_y = || content_offset_of(scroll).y;

    start_coast(scroll, Point { x: 0.0, y: 9000.0 });
    let begun = run_loop::media_time();
    let went_past = (1..600).any(|step| {
        coast_step(scroll, begun + f64::from(step) / 60.0);
        offset_y() > last_place
    });
    assert!(went_past, "the flick runs past the end");

    let finger = 775;
    deliver_in(window, finger, Phase::Began, Point { x: 100.0, y: 100.0 });
    let caught_at = offset_y();
    coast_step(scroll, begun + 60.0);
    assert_eq!(offset_y(), caught_at, "the finger holds it");
    deliver_in(window, finger, Phase::Ended, Point { x: 100.0, y: 100.0 });
    coast_step(scroll, run_loop::media_time() + 60.0);
    assert_eq!(offset_y(), last_place, "it springs back to its end");
}

fn set_content_size(view: Id, width: f64, height: f64) {
    let selector = runtime::sel("setContentSize:");
    let function: extern "C" fn(Id, Sel, Size) =
        unsafe { std::mem::transmute(runtime::imp_for(view, selector).unwrap()) };
    function(view, selector, Size { width, height });
}
