//! Unit tests for modal `UIViewController` presentation, dismissal, transitions, and touch blocking.
//!
//! Covers nested modal stack dismissal, block-animation completion, landscape filling, cover-vertical
//! slide animations, overlapping presentation/dismissal lifetime, re-entrant refusal, and touch blocking.
//!
//! Uses `super::{animations, presentation, view}`, `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::media`,
//! `crate::apple::screens::{touch, typing}`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: test helper, stack dismissal and sizing tests, and animated modal tests.

use super::state::view_state;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use super::animations::{animate_with, view_timing};
use super::presentation::{dismiss, show_presented};
use super::view::{view_center, view_init_with_frame};
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::media::media;
use crate::apple::screens::{touch, typing};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;
use crate::loader::symbols::leak;

/// Longer than any slide of a modal transition.
const SLIDES_OVER_SECONDS: f64 = 0.5;

fn new_test_view(class: &str, frame: Rect) -> Id {
    view_init_with_frame(runtime::send(runtime::class_named(class), "alloc", &[]), 0, frame)
}

#[own_test]
fn dismissing_closes_the_stack_and_animations_complete() {
    // A shows B shows C (plain objects; only the stored links are used,
    // and the dismissed ones are let go of).
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let plain = || runtime::alloc_instance(runtime::class_named("NSObject"));
    let (first, second, third) = (plain(), plain(), plain());
    for (from, to) in [(first, second), (second, third)] {
        property_set(from, "presented", to as u64);
        property_set(to, "presenting", from as u64);
    }
    dismiss(first, false, 0);
    for (object, key) in [
        (first, "presented"),
        (second, "presented"),
        (second, "presenting"),
        (third, "presenting"),
    ] {
        assert_eq!(property_get(object, key), Some(0), "{object:#x} {key}");
    }
    // Sent to the top screen (nothing on top), it closes only that one.
    property_set(first, "presented", second as u64);
    property_set(second, "presenting", first as u64);
    property_set(second, "presented", third as u64);
    property_set(third, "presenting", second as u64);
    dismiss(third, false, 0);
    assert_eq!(
        (property_get(second, "presented"), property_get(first, "presented")),
        (Some(0), Some(second as u64))
    );

    // Block animations: the changes apply at once; completion(YES) waits
    // for the next run-loop turn.
    static RAN: AtomicUsize = AtomicUsize::new(0);
    static FINISHED: AtomicUsize = AtomicUsize::new(0);
    let animations = media::make_callback(5, |value| RAN.store(value, Ordering::SeqCst));
    #[repr(C)]
    struct Completion {
        isa: usize,
        flags: i32,
        reserved: i32,
        invoke: usize,
        descriptor: usize,
    }
    extern "C" fn completion_invoke(_block: usize, finished: u8) {
        FINISHED.store(1 + finished as usize, Ordering::SeqCst);
    }
    static DESCRIPTOR: [usize; 2] = [0, std::mem::size_of::<Completion>()];
    let completion = leak(Completion {
        isa: 0,
        flags: 1 << 28, // a global block: copying keeps it
        reserved: 0,
        invoke: completion_invoke as usize,
        descriptor: DESCRIPTOR.as_ptr() as usize,
    });
    let mut queued: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
    animate_with(view_timing(0.3, 0.0, 0), animations, completion, |work| {
        queued.push(work)
    });
    assert_eq!(RAN.load(Ordering::SeqCst), 5, "animations block runs at once");
    assert_eq!(
        (FINISHED.load(Ordering::SeqCst), queued.len()),
        (0, 1),
        "completion waits"
    );
    queued.pop().unwrap()();
    assert_eq!(FINISHED.load(Ordering::SeqCst), 2, "completion told finished = YES");
}

/// Checks that presented views fill the landscape screen even in a portrait-bounded window.
#[own_test]
fn presented_views_fill_the_landscape_window() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let new_view = |class: Class, frame: Rect| view_init_with_frame(runtime::send(class, "alloc", &[]), 0, frame);
    let new_controller = || {
        runtime::send(
            runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
            "init",
            &[],
        )
    };
    let presenter = new_controller();
    let presenter_view = new_view(runtime::class_named("UIView"), Rect::new(0.0, 0.0, 320.0, 568.0));
    runtime::send(presenter, "setView:", &[presenter_view]);
    let window = new_view(runtime::class_named("UIWindow"), Rect::new(0.0, 0.0, 320.0, 568.0));
    runtime::send(window, "setRootViewController:", &[presenter]);
    // The window isn't shown, so (as on iOS) the root view waits: put it in by hand.
    runtime::send(window, "addSubview:", &[presenter_view]);
    let presented = new_controller();
    let presented_view = new_view(runtime::class_named("UIView"), Rect::default());
    runtime::send(presented, "setView:", &[presented_view]);
    show_presented(presenter, presented, false);
    assert_eq!(view_state(presented_view).frame, Rect::new(0.0, 0.0, 568.0, 320.0));
}

/// Checks that animated modal presentations slide over the presenter's view until finished.
#[own_test]
fn animated_presentations_slide_over_the_presenter() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let new_controller = |view: Id| {
        let controller = runtime::send(
            runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
            "init",
            &[],
        );
        runtime::send(controller, "setView:", &[view]);
        controller
    };
    let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    let presenter_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
    let presenter = new_controller(presenter_view);
    runtime::send(window, "addSubview:", &[presenter_view]);
    let shown_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
    let shown = new_controller(shown_view);
    runtime::send(presenter, "presentViewController:animated:completion:", &[shown, 1, 0]);
    assert_eq!(
        view_state(window).subviews,
        [presenter_view, shown_view],
        "the presenter's view stays under it while it slides"
    );
    assert_ne!(
        runtime::send(
            view_state(shown_view).layer,
            "animationForKey:",
            &[string::make("position")]
        ),
        0,
        "it slides"
    );
}

/// Checks that re-presenting a controller overrides an older dismissal's pending end callback.
#[own_test]
fn newer_presentation_outlives_older_dismissal_end() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        let new_controller = |view: Id| {
            let controller = runtime::send(
                runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
                "init",
                &[],
            );
            runtime::send(controller, "setView:", &[view]);
            controller
        };
        let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
        let presenter_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        let presenter = new_controller(presenter_view);
        runtime::send(window, "addSubview:", &[presenter_view]);
        let shown_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        let shown = new_controller(shown_view);
        runtime::send(presenter, "presentViewController:animated:completion:", &[shown, 1, 0]);
        runtime::send(presenter, "dismissViewControllerAnimated:completion:", &[1, 0]);
        runtime::send(presenter, "presentViewController:animated:completion:", &[shown, 1, 0]);
        // Past both slides' ends.
        run_loop::run_main_loop_after(SLIDES_OVER_SECONDS);
        assert_eq!(
            view_state(window).subviews,
            [shown_view],
            "the new view stays; the presenter's left when the new slide ended"
        );
        assert_eq!(property_get(shown, "appeared"), Some(1), "on screen");
        assert_eq!(view_center(shown_view, 0), Point { x: 284.0, y: 160.0 });
    });
}

/// Checks that active modal transitions refuse overlapping presents/dismissals and block touches.
#[own_test]
fn running_modal_transition_refuses_more_and_takes_no_touches() {
    let _turn = typing::TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        static ONCE: Once = Once::new();
        ONCE.call_once(run::setup);
        static HITS: AtomicUsize = AtomicUsize::new(0);
        extern "C" fn hit(_this: Id, _selector: Sel, _point: Point, _event: Id) -> Id {
            HITS.fetch_add(1, Ordering::SeqCst);
            0
        }
        let class = define_class("UIKitTestModalWindow", "UIWindow", 16);
        methods(class, &[("hitTest:withEvent:", hit as usize)]);
        let window = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(0.0, 0.0, 568.0, 320.0));
        let new_controller = |view: Id| {
            let controller = runtime::send(
                runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
                "init",
                &[],
            );
            runtime::send(controller, "setView:", &[view]);
            controller
        };
        let presenter_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        let presenter = new_controller(presenter_view);
        runtime::send(window, "addSubview:", &[presenter_view]);
        let shown_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        let shown = new_controller(shown_view);
        let other_view = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        let other = new_controller(other_view);
        let tap = |finger: i32| {
            touch::deliver_in(window, finger, touch::Phase::Began, Point { x: 5.0, y: 5.0 });
            touch::deliver_in(window, finger, touch::Phase::Ended, Point { x: 5.0, y: 5.0 });
        };
        runtime::send(presenter, "presentViewController:animated:completion:", &[shown, 1, 0]);
        runtime::send(presenter, "presentViewController:animated:completion:", &[other, 0, 0]);
        runtime::send(presenter, "dismissViewControllerAnimated:completion:", &[1, 0]);
        assert_eq!(
            property_get(presenter, "presented"),
            Some(shown as u64),
            "the second present and the dismiss were refused"
        );
        assert_eq!(view_state(other_view).superview, 0);
        tap(9801);
        assert_eq!(HITS.load(Ordering::SeqCst), 0, "no new touch while it slides");
        run_loop::run_main_loop_after(SLIDES_OVER_SECONDS);
        tap(9802);
        assert_eq!(HITS.load(Ordering::SeqCst), 1, "touches again once it is done");
        // Done, but still presenting: another present is refused.
        runtime::send(presenter, "presentViewController:animated:completion:", &[other, 0, 0]);
        assert_eq!(
            property_get(presenter, "presented"),
            Some(shown as u64),
            "already presenting"
        );
        assert_eq!(view_state(window).subviews, [shown_view]);
        runtime::send(presenter, "dismissViewControllerAnimated:completion:", &[0, 0]);
        assert_eq!(
            view_state(window).subviews,
            [presenter_view],
            "a dismiss once it is done goes"
        );
    });
}

/// Checks that dismissing a modal stack animates only the top screen away over the root view.
#[own_test]
fn dismissed_stack_slides_only_its_top_screen_away() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        static DONE: AtomicUsize = AtomicUsize::new(0);
        #[repr(C)]
        struct Completion {
            isa: usize,
            flags: i32,
            reserved: i32,
            invoke: usize,
            descriptor: usize,
        }
        extern "C" fn completion_invoke(_block: usize) {
            DONE.fetch_add(1, Ordering::SeqCst);
        }
        static DESCRIPTOR: [usize; 2] = [0, std::mem::size_of::<Completion>()];
        let completion = leak(Completion {
            isa: 0,
            flags: 1 << 28,
            reserved: 0,
            invoke: completion_invoke as usize,
            descriptor: DESCRIPTOR.as_ptr() as usize,
        });
        let new_controller = |view: Id| {
            let controller = runtime::send(
                runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
                "init",
                &[],
            );
            runtime::send(controller, "setView:", &[view]);
            controller
        };
        let settle = || run_loop::run_main_loop_after(SLIDES_OVER_SECONDS);
        let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
        let views: Vec<Id> = (0..3)
            .map(|_| new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0)))
            .collect();
        let [first, second, third] = [
            new_controller(views[0]),
            new_controller(views[1]),
            new_controller(views[2]),
        ];
        runtime::send(window, "addSubview:", &[views[0]]);
        runtime::send(first, "presentViewController:animated:completion:", &[second, 1, 0]);
        settle();
        runtime::send(second, "presentViewController:animated:completion:", &[third, 1, 0]);
        settle();
        assert_eq!(view_state(window).subviews, [views[2]]);
        runtime::send(first, "dismissViewControllerAnimated:completion:", &[1, completion]);
        assert_eq!(
            view_state(window).subviews,
            [views[0], views[2]],
            "the top screen slides off over A's; B's is gone"
        );
        assert_ne!(
            runtime::send(
                view_state(views[2]).layer,
                "animationForKey:",
                &[string::make("position")]
            ),
            0,
            "it slides"
        );
        assert_eq!(DONE.load(Ordering::SeqCst), 0, "the completion waits for the slide");
        settle();
        assert_eq!(view_state(window).subviews, [views[0]]);
        assert_eq!(DONE.load(Ordering::SeqCst), 1);
        assert_eq!(property_get(first, "appeared"), Some(1), "A is on screen again");
        assert_eq!(
            view_center(views[2], 0),
            Point { x: 284.0, y: 160.0 },
            "the top view is back where it was"
        );
    });
}
