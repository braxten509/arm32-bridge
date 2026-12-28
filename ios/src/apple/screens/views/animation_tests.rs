//! Unit tests for `UIView` block animations, legacy iOS 3 animation blocks, and view transitions.
//!
//! Covers animation interpolation, completion and delegate callbacks, block release hygiene,
//! `BeginFromCurrentState`, nested timing inheritance, bounds/backgroundColor animation,
//! `transitionFromView:toView:`, and legacy `setAnimationTransition:forView:cache:`.
//!
//! Uses `super::{animations, application, controller, hierarchy, presentation, transitions, view}`,
//! `crate::apple::{core_data, graphics, media, screens, shared}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: test helpers, block and iOS 3 animation tests, and transition/completion tests.

use super::state::{send_rect, view_state};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::animations::{animate_delay, animate_with, view_timing};
use super::application::{begin_ignoring_interaction, end_ignoring_interaction, ignoring_touches};
use super::controller::transition_controllers;
use super::hierarchy::attach;
use super::presentation::complete_after;
use super::transitions::{commit_old_animation, set_animation_curve, set_animation_duration, transition_from_view};
use super::view::{
    view_alpha, view_center, view_init_with_frame, view_layer, view_set_alpha, view_set_background, view_set_center,
};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, IDENTITY};
use crate::apple::graphics::{animation, drawing, layers};
use crate::apple::media::media;
use crate::apple::screens::typing;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::test_blocks::{counting, Counts};
use crate::loader::run;
use crate::loader::symbols::leak;

static OLD_ANIMATION_TEST_LOCK: Mutex<()> = Mutex::new(());

fn new_test_view(class: &str, frame: Rect) -> Id {
    view_init_with_frame(runtime::send(runtime::class_named(class), "alloc", &[]), 0, frame)
}

/// Builds a global completion block invoking `invoke(block, finished)`.
fn test_completion(invoke: extern "C" fn(usize, u8)) -> usize {
    #[repr(C)]
    struct Completion {
        isa: usize,
        flags: i32,
        reserved: i32,
        invoke: usize,
        descriptor: usize,
    }
    static DESCRIPTOR: [usize; 2] = [0, std::mem::size_of::<Completion>()];
    leak(Completion {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: invoke as usize,
        descriptor: DESCRIPTOR.as_ptr() as usize,
    })
}

/// Checks nested legacy `beginAnimations:context:` / `commitAnimations` delegate callbacks.
#[own_test]
fn old_style_animations_tell_their_delegate_when_they_stop() {
    let _old_animation_guard = OLD_ANIMATION_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<(&'static str, Id, Option<bool>, usize)>> = Mutex::new(Vec::new());
    extern "C" fn stopped(_this: Id, _selector: Sel, identifier: Id, finished: Id, context: usize) {
        HEARD.lock().unwrap().push((
            "stopped",
            identifier,
            Some(collections::number_as_f64(finished) != 0.0),
            context,
        ));
    }
    extern "C" fn reel_stopped(_this: Id, _selector: Sel, identifier: Id) {
        HEARD.lock().unwrap().push(("reel", identifier, None, 0));
    }
    extern "C" fn starting(_this: Id, _selector: Sel, identifier: Id, context: usize) {
        HEARD.lock().unwrap().push(("starting", identifier, None, context));
    }
    let class = define_class("G32OldAnimationDelegate", "NSObject", 8);
    methods(
        class,
        &[
            ("animationDidStop:finished:context:", stopped as usize),
            ("reelStopped:", reel_stopped as usize),
            ("animationWillStart:context:", starting as usize),
        ],
    );
    let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let view = runtime::class_named("UIView");
    let send = |name: &str, arguments: &[usize]| runtime::send(view, name, arguments);
    let (outer, inner) = (string::make("spin"), string::make("reel"));
    let mut queued: Vec<Box<dyn FnOnce() + Send>> = Vec::new();

    send("beginAnimations:context:", &[outer, 0x1234]);
    send("setAnimationDelegate:", &[delegate]);
    send(
        "setAnimationWillStartSelector:",
        &[runtime::sel("animationWillStart:context:")],
    );
    send(
        "setAnimationDidStopSelector:",
        &[runtime::sel("animationDidStop:finished:context:")],
    );
    send("beginAnimations:context:", &[inner, 0]);
    send("setAnimationDelegate:", &[delegate]);
    send("setAnimationDidStopSelector:", &[runtime::sel("reelStopped:")]);
    commit_old_animation(|work| queued.push(work));
    commit_old_animation(|work| queued.push(work));
    // Nothing animated: did-stop inside each commit, no will-start (UIKit's popAnimationState).
    assert!(queued.is_empty());
    assert_eq!(
        *HEARD.lock().unwrap(),
        [("reel", inner, None, 0), ("stopped", outer, Some(true), 0x1234)],
        "each block keeps its own delegate selectors"
    );
    // No delegate: nothing to tell; a commit with no begin is ignored.
    send("beginAnimations:context:", &[0, 0]);
    commit_old_animation(|work| queued.push(work));
    commit_old_animation(|work| queued.push(work));
    assert!(queued.is_empty());
}

/// Checks view animation presentation values, completion timing, legacy blocks, and touch ignoring.
#[own_test]
fn view_animations_show_the_way_and_finish_at_the_end() {
    let _still = run_loop::hold_media_time();
    let _turn = typing::TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _old_animation_guard = OLD_ANIMATION_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        static ONCE: Once = Once::new();
        ONCE.call_once(run::setup);
        static FINISHED: AtomicUsize = AtomicUsize::new(0);
        static STOPPED: AtomicUsize = AtomicUsize::new(0);
        let view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
        send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 100.0, 100.0));
        let layer = view_state(view).layer;
        let shown = |time: f64| {
            let model = animation::Shown::new(
                view_alpha(view, 0),
                view_center(view, 0),
                layers::transform(layer),
                None,
            );
            animation::presented_at(layer, model, time)
        };
        extern "C" fn completion_invoke(_block: usize, finished: u8) {
            FINISHED.store(1 + finished as usize, Ordering::SeqCst);
        }
        let completion = test_completion(completion_invoke);
        let animations = media::make_callback(view, |target| {
            view_set_center(target, 0, Point { x: 250.0, y: 50.0 });
            view_set_alpha(target, 0, 0.0);
        });
        const LINEAR: usize = 3 << 16;
        let start = run_loop::media_time();
        animate_delay(0, 0, 0.4, 0.1, LINEAR, animations, completion);
        // The animation began somewhere between the two clock readings, so its halfway may lag by that.
        let late = run_loop::media_time() - start;
        assert_eq!(
            (view_center(view, 0), view_alpha(view, 0)),
            (Point { x: 250.0, y: 50.0 }, 0.0),
            "the view takes its new values at once"
        );
        let waiting = shown(start + 0.05);
        assert!(
            (waiting.position.x - 50.0).abs() < 1.0 && waiting.opacity > 0.99,
            "the old values show during the delay: {waiting:?}"
        );
        let half = shown(start + 0.3);
        assert!(
            (half.position.x - 150.0).abs() < 2.0 + late * 200.0 / 0.4
                && (half.opacity - 0.5).abs() < 0.02 + late / 0.4,
            "halfway along a straight curve: {half:?}"
        );
        animation::tick_at(Some(layer), start + 0.3);
        assert_eq!(FINISHED.load(Ordering::SeqCst), 0, "not finished halfway");
        animation::tick_at(Some(layer), start + 0.55);
        assert_eq!(FINISHED.load(Ordering::SeqCst), 2, "finished = YES once they end");
        assert_eq!(
            shown(start + 0.6).position.x,
            250.0,
            "the new values show after the end"
        );

        // iOS 3 style: the block's own duration and curve; its delegate hears did-stop at the end.
        extern "C" fn stopped(_this: Id, _selector: Sel, _identifier: Id, finished: Id, _context: usize) {
            STOPPED.store(
                1 + (collections::number_as_f64(finished) != 0.0) as usize,
                Ordering::SeqCst,
            );
        }
        let class = define_class("G32MovingViewDelegate", "NSObject", 8);
        methods(class, &[("animationDidStop:finished:context:", stopped as usize)]);
        let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        let uiview = runtime::class_named("UIView");
        let send_f64 = |name: &str, value: f64| {
            let selector = runtime::sel(name);
            let implementation = runtime::imp_for(uiview, selector).expect(name);
            let function: extern "C" fn(Class, Sel, f64) = unsafe { std::mem::transmute(implementation) };
            function(uiview, selector, value)
        };
        runtime::send(uiview, "beginAnimations:context:", &[0, 0]);
        send_f64("setAnimationDuration:", 0.3);
        runtime::send(uiview, "setAnimationCurve:", &[3]);
        runtime::send(uiview, "setAnimationDelegate:", &[delegate]);
        runtime::send(
            uiview,
            "setAnimationDidStopSelector:",
            &[runtime::sel("animationDidStop:finished:context:")],
        );
        view_set_center(view, 0, Point { x: 50.0, y: 50.0 });
        let start = run_loop::media_time();
        runtime::send(uiview, "commitAnimations", &[]);
        let late = run_loop::media_time() - start;
        let half = shown(start + 0.15);
        assert!(
            (half.position.x - 150.0).abs() < 2.0 + late * 200.0 / 0.3,
            "halfway back: {half:?}"
        );
        animation::tick_at(Some(layer), start + 0.1);
        assert_eq!(STOPPED.load(Ordering::SeqCst), 0, "the delegate waits for the end");
        animation::tick_at(Some(layer), start + 0.35);
        assert_eq!(
            STOPPED.load(Ordering::SeqCst),
            2,
            "did-stop with finished = YES at the end"
        );

        // A view resized as it moves slides there (its size animates too).
        let resize = media::make_callback(view, |target| {
            send_rect(target, "setFrame:", Rect::new(300.0, 0.0, 40.0, 100.0))
        });
        let start = run_loop::media_time();
        animate_delay(0, 0, 0.4, 0.0, LINEAR, resize, 0);
        let late = run_loop::media_time() - start;
        assert!(
            (shown(start + 0.2).position.x - 185.0).abs() < 2.0 + late * 270.0 / 0.4,
            "resized: slides halfway too"
        );

        // While the app ignores interaction events, new touches go nowhere.
        begin_ignoring_interaction(0, 0);
        begin_ignoring_interaction(0, 0);
        end_ignoring_interaction(0, 0);
        assert!(ignoring_touches(), "the calls nest");
        end_ignoring_interaction(0, 0);
        assert!(!ignoring_touches());
    });
}

/// Checks `transitionFromView:toView:` subview ordering with and without a transition style.
#[own_test]
fn view_transitions_add_on_top_and_remove_when_apple_does() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let parent = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
    let (from, hud, to) = (
        new_test_view("UIView", Rect::default()),
        new_test_view("UIView", Rect::default()),
        new_test_view("UIView", Rect::default()),
    );
    attach(parent, from, None);
    attach(parent, hud, None);
    transition_from_view(0, 0, from, to, 0.5, 0x500000, 0);
    assert_eq!(
        view_state(parent).subviews,
        [hud, to],
        "with a style: on top, the old view gone at once"
    );
    let other = new_test_view("UIView", Rect::default());
    transition_from_view(0, 0, to, other, 0.5, 0, 0);
    assert_eq!(
        view_state(parent).subviews,
        [hud, to, other],
        "no style: the old view stays until the end"
    );
}

/// Checks that copied completion blocks are released after running across all animation APIs.
#[own_test]
fn completion_blocks_are_released_after_they_run() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        let counts: &'static Counts = Box::leak(Box::default());
        let mut queued: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        animate_with(view_timing(0.2, 0.0, 0), 0, counting(counts), |work| queued.push(work));
        queued.pop().unwrap()();
        assert_eq!(
            counts.get(),
            (1, 1),
            "(copies, disposals): an animation block's completion"
        );
        transition_controllers(0, 0, 0.0, 0, 0, counting(counts), |_, work| queued.push(work));
        queued.pop().unwrap()();
        assert_eq!(counts.get(), (2, 2), "transitionFromViewController:'s");
        let parent = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        let (from, to) = (
            new_test_view("UIView", Rect::default()),
            new_test_view("UIView", Rect::default()),
        );
        attach(parent, from, None);
        transition_from_view(0, 0, from, to, 0.0, 0, counting(counts));
        complete_after(0.0, counting(counts));
        complete_after(0.01, counting(counts));
        // Past the longest of the delays.
        run_loop::run_main_loop_after(1.0);
        assert_eq!(counts.get(), (5, 5), "transitionFromView:'s and a presentation's");
    });
}

/// Checks that committing an empty iOS 3 animation block calls did-stop immediately without will-start.
#[own_test]
fn empty_old_style_commits_tell_did_stop_at_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let _old_animation_guard = OLD_ANIMATION_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    static HEARD: Mutex<Vec<(&'static str, Id, Option<bool>, usize)>> = Mutex::new(Vec::new());
    extern "C" fn stopped(_this: Id, _selector: Sel, identifier: Id, finished: Id, context: usize) {
        HEARD.lock().unwrap().push((
            "stopped",
            identifier,
            Some(collections::number_as_f64(finished) != 0.0),
            context,
        ));
    }
    extern "C" fn starting(_this: Id, _selector: Sel, identifier: Id, context: usize) {
        HEARD.lock().unwrap().push(("starting", identifier, None, context));
    }
    let class = define_class("UIKitTestEmptyCommitDelegate", "NSObject", 8);
    methods(
        class,
        &[
            ("animationDidStop:finished:context:", stopped as usize),
            ("animationWillStart:context:", starting as usize),
        ],
    );
    let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let uiview = runtime::class_named("UIView");
    let send = |name: &str, arguments: &[usize]| runtime::send(uiview, name, arguments);
    let (outer, inner) = (string::make("spin"), string::make("reel"));
    let mut queued: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
    send("beginAnimations:context:", &[outer, 0x1234]);
    send("setAnimationDelegate:", &[delegate]);
    send(
        "setAnimationWillStartSelector:",
        &[runtime::sel("animationWillStart:context:")],
    );
    send(
        "setAnimationDidStopSelector:",
        &[runtime::sel("animationDidStop:finished:context:")],
    );
    commit_old_animation(|work| queued.push(work));
    assert_eq!(
        *HEARD.lock().unwrap(),
        [("stopped", outer, Some(true), 0x1234)],
        "nothing animated: did-stop inside the commit, no will-start"
    );
    HEARD.lock().unwrap().clear();
    send("beginAnimations:context:", &[inner, 7]);
    send("setAnimationDelegate:", &[delegate]);
    commit_old_animation(|work| queued.push(work));
    assert_eq!(
        *HEARD.lock().unwrap(),
        [("stopped", inner, Some(true), 7)],
        "the delegate's own animationDidStop:finished:context:"
    );
    assert!(queued.is_empty());
}

/// Checks no-op animation skipping and `BeginFromCurrentState` starting values.
#[own_test]
fn setting_the_value_an_animation_heads_for_adds_no_animation() {
    let _still = run_loop::hold_media_time();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static FIRST: AtomicUsize = AtomicUsize::new(0);
    static SECOND: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn first(_block: usize, finished: u8) {
        FIRST.store(1 + finished as usize, Ordering::SeqCst);
    }
    extern "C" fn second(_block: usize, finished: u8) {
        SECOND.store(1 + finished as usize, Ordering::SeqCst);
    }
    const LINEAR: usize = 3 << 16;
    const FROM_CURRENT_STATE: usize = 1 << 2;
    let view = new_test_view("UIView", Rect::new(0.0, 0.0, 100.0, 100.0));
    let layer = view_state(view).layer;
    let fade_out = media::make_callback(view, |target| view_set_alpha(target, 0, 0.0));
    let start = run_loop::media_time();
    let mut queued: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
    animate_with(
        view_timing(0.4, 0.0, LINEAR),
        fade_out,
        test_completion(first),
        |work| queued.push(work),
    );
    animate_with(
        view_timing(0.4, 0.0, LINEAR),
        fade_out,
        test_completion(second),
        |work| queued.push(work),
    );
    assert_eq!(
        queued.len(),
        1,
        "the same value again animates nothing (its completion waits a turn)"
    );
    animation::tick_at(Some(layer), start + 0.45);
    assert_eq!(
        FIRST.load(Ordering::SeqCst),
        2,
        "the first fade was not replaced: finished = YES"
    );
    queued.pop().unwrap()();
    assert_eq!(SECOND.load(Ordering::SeqCst), 2);

    // Halfway through a fade out, fading in again starts from the model
    // value (0), or with BeginFromCurrentState from what shows (~0.5).
    let fade_in = media::make_callback(view, |target| view_set_alpha(target, 0, 1.0));
    let from_value = || {
        let handle = runtime::send(layer, "animationForKey:", &[string::make("opacity")]);
        animation::read_value(runtime::send(handle, "fromValue", &[]))
    };
    for (options, expected) in [(LINEAR, 0.0), (LINEAR | FROM_CURRENT_STATE, 0.5)] {
        view_set_alpha(view, 0, 1.0);
        let mut half_done = view_timing(0.4, 0.0, LINEAR);
        half_done.asked -= 0.2;
        animate_with(half_done, fade_out, 0, |_| {});
        animate_with(view_timing(0.4, 0.0, options), fade_in, 0, |_| {});
        match from_value() {
            Some(animation::Value::Number(value)) => {
                assert!((value - expected).abs() < 0.05, "options {options:#x}: from {value}")
            }
            other => panic!("options {options:#x}: {other:?}"),
        }
    }
}

/// Checks nested block timing inheritance and `UIViewAnimationOptionLayoutSubviews`.
#[own_test]
fn nested_animation_blocks_take_the_outer_blocks_timing() {
    let _still = run_loop::hold_media_time();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let view = new_test_view("UIView", Rect::new(0.0, 0.0, 100.0, 100.0));
    let layer = view_state(view).layer;
    let inner = media::make_callback(view, |target| {
        let moves = media::make_callback(target, |moved| view_set_center(moved, 0, Point { x: 150.0, y: 50.0 }));
        animate_delay(0, 0, 0.2, 0.0, 0, moves, 0);
    });
    const LINEAR: usize = 3 << 16;
    let start = run_loop::media_time();
    animate_delay(0, 0, 1.0, 0.0, LINEAR, inner, 0);
    let model = animation::Shown::new(1.0, view_center(view, 0), layers::affine_to_3d(IDENTITY), None);
    let half = animation::presented_at(layer, model, start + 0.5);
    assert!(
        (half.position.x - 100.0).abs() < 2.0,
        "halfway at 0.5 s of the outer 1 s: {half:?}"
    );

    static LAYOUTS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn layout(_this: Id, _selector: Sel) {
        LAYOUTS.fetch_add(1, Ordering::SeqCst);
    }
    let class = define_class("UIKitTestLayoutInBlockView", "UIView", 16);
    methods(class, &[("layoutSubviews", layout as usize)]);
    let laid = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(0.0, 0.0, 10.0, 10.0));
    let grow = media::make_callback(laid, |target| {
        send_rect(target, "setFrame:", Rect::new(0.0, 0.0, 40.0, 40.0))
    });
    const LAYOUT_SUBVIEWS: usize = 1;
    animate_delay(0, 0, 0.3, 0.0, LAYOUT_SUBVIEWS, grow, 0);
    assert_eq!(LAYOUTS.load(Ordering::SeqCst), 1, "laid out inside the block");
}

/// Checks that bounds, position, and backgroundColor animate inside an animation block.
#[own_test]
fn size_and_colour_animate_in_block() {
    let _still = run_loop::hold_media_time();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let view = new_test_view("UIView", Rect::new(0.0, 0.0, 100.0, 100.0));
    let layer = view_state(view).layer;
    view_set_background(view, 0, drawing::make_color([0.0, 0.0, 0.0, 1.0]));
    let change = media::make_callback(view, |target| {
        send_rect(target, "setFrame:", Rect::new(300.0, 0.0, 40.0, 100.0));
        runtime::send(
            target,
            "setBackgroundColor:",
            &[drawing::make_color([1.0, 1.0, 1.0, 1.0])],
        );
    });
    const LINEAR: usize = 3 << 16;
    let start = run_loop::media_time();
    animate_delay(0, 0, 0.4, 0.0, LINEAR, change, 0);
    for key in ["bounds", "position", "backgroundColor"] {
        assert_ne!(
            runtime::send(layer, "animationForKey:", &[string::make(key)]),
            0,
            "{key} animates"
        );
    }
    let model = animation::Shown::new(1.0, view_center(view, 0), layers::affine_to_3d(IDENTITY), None);
    let half = animation::presented_at(layer, model, start + 0.2);
    assert!(
        (half.position.x - 185.0).abs() < 2.0,
        "the centre halfway too: {half:?}"
    );
}

/// Checks that legacy `setAnimationTransition:forView:cache:` attaches its `CATransition` at commit.
#[own_test]
fn old_style_block_transition_is_made_at_its_commit() {
    let _old_animation_guard = OLD_ANIMATION_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static STOPS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn stopped(_this: Id, _selector: Sel, _identifier: Id, _finished: Id, _context: usize) {
        STOPS.fetch_add(1, Ordering::SeqCst);
    }
    let class = define_class("G32TransitionBlockDelegate", "NSObject", 8);
    methods(class, &[("animationDidStop:finished:context:", stopped as usize)]);
    let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let view = new_test_view("UIView", Rect::new(0.0, 0.0, 100.0, 100.0));
    let layer = view_layer(view, 0);
    let ui_view = runtime::class_named("UIView");
    runtime::send(ui_view, "beginAnimations:context:", &[0, 0]);
    runtime::send(ui_view, "setAnimationTransition:forView:cache:", &[2, view, 1]);
    set_animation_duration(ui_view, 0, 0.6);
    set_animation_curve(ui_view, 0, 3);
    runtime::send(ui_view, "setAnimationDelegate:", &[delegate]);
    assert_eq!(
        runtime::send(layer, "animationForKey:", &[string::make("transition")]),
        0,
        "nothing before the commit"
    );
    let mut queued: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
    commit_old_animation(|work| queued.push(work));
    let transition = runtime::send(layer, "animationForKey:", &[string::make("transition")]);
    assert_ne!(transition, 0, "made at the commit");
    assert_eq!(
        property_get(transition, "duration").map(f64::from_bits),
        Some(0.6),
        "the block's duration then"
    );
    assert_eq!(
        animation::curve_of(runtime::send(transition, "timingFunction", &[])).map(|curve| curve.0),
        Some([0.0, 0.0, 1.0, 1.0]),
        "and its curve"
    );
    assert_eq!(STOPS.load(Ordering::SeqCst), 0, "did-stop waits for the transition");
    runtime::send(layer, "removeAllAnimations", &[]);
}
