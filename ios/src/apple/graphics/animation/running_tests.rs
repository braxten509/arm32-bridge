//! Unit tests for running layer animations, delegates, transaction commits, and completion blocks.
//!
//! Runs under `#[cfg(feature = "own_tests")]` via `super`. Exercises `super::{curves, layer_bridge, objects, query,
//! running, values}`, `super::super::{geometry, layers}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: shared callback statics and test helpers, commit-alignment and delegate
//! lifecycle tests, and `CATransaction` duration/ordering/nested-completion tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::super::geometry::{Point, IDENTITY_3D};
use super::super::layers;
use super::curves::{curve_of, function_with_name};
use super::layer_bridge::{layer_animation_for_key, layer_remove_all_animations, layer_remove_animation};
use super::objects::{
    anim_class_animation, anim_set_begin, anim_set_delegate, anim_set_duration, anim_set_fill_mode, anim_set_from,
    anim_set_removed, anim_set_repeat_count, anim_set_to, anim_set_value_for_key, anim_value_for_key,
    anim_with_key_path, number, object,
};
use super::query::{animating, presented_at};
use super::running::{add, commit_at, tick_at};
use super::values::Shown;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

static HEARD: Mutex<Vec<(&'static str, Id, bool)>> = Mutex::new(Vec::new());
static RELEASED: Mutex<Vec<Id>> = Mutex::new(Vec::new());
static COMPLETED: AtomicUsize = AtomicUsize::new(0);
static INNER: AtomicUsize = AtomicUsize::new(0);
static OUTER: AtomicUsize = AtomicUsize::new(0);
static REPLACED: AtomicUsize = AtomicUsize::new(0);

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

fn close(first: f64, second: f64) -> bool {
    (first - second).abs() < 1e-3
}

fn basic(path: &str, from: Id, to: Id) -> Id {
    let animation = anim_with_key_path(runtime::class_named("CABasicAnimation"), 0, string::make(path));
    anim_set_from(animation, 0, from);
    anim_set_to(animation, 0, to);
    animation
}

extern "C" fn did_start(_: Id, _: Sel, animation: Id) {
    HEARD.lock().unwrap().push(("start", animation, true));
}

extern "C" fn did_stop(_: Id, _: Sel, animation: Id, finished: u8) {
    HEARD.lock().unwrap().push(("stop", animation, finished != 0));
}

extern "C" fn counted_release(this: Id, _: Sel) {
    RELEASED.lock().unwrap().push(this);
}

extern "C" fn completed(_block: usize) {
    COMPLETED.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn inner_done(_block: usize) {
    INNER.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn outer_done(_block: usize) {
    OUTER.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn replaced_done(_block: usize) {
    REPLACED.fetch_add(1, Ordering::SeqCst);
}

/// Animations added without a `beginTime` begin when their main-loop turn commits.
///
/// Work done later in the same turn does not consume a 0.2 s slide before its first frame, while an
/// animation given an explicit `beginTime` keeps it untouched.
#[own_test]
fn animations_start_when_their_turn_is_done() {
    setup();
    run_loop::as_main(|| {
        let layer = runtime::send(
            runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
            "init",
            &[],
        );
        let slide = basic(
            "position.x",
            collections::number_float(0.0),
            collections::number_float(100.0),
        );
        anim_set_duration(slide, 0, 0.2);
        add(layer, slide, string::make("slide"));
        let copy = layer_animation_for_key(layer, 0, string::make("slide"));
        let asked = number(copy, "beginTime", 0.0);
        let fixed = basic("opacity", 0, collections::number_float(1.0));
        anim_set_begin(fixed, 0, asked + 1.0);
        add(layer, fixed, string::make("fixed"));
        let fixed = layer_animation_for_key(layer, 0, string::make("fixed"));
        // The app stays busy for 150 ms more in the same turn.
        commit_at(Some(layer), layers::global_time(layer, asked + 0.15).unwrap());
        assert!(
            close(number(copy, "beginTime", 0.0), asked + 0.15),
            "begins at the commit"
        );
        assert!(
            close(number(fixed, "beginTime", 0.0), asked + 1.0),
            "its own begin time stays"
        );
        commit_at(Some(layer), layers::global_time(layer, asked + 0.3).unwrap());
        assert!(
            close(number(copy, "beginTime", 0.0), asked + 0.15),
            "only the first commit counts"
        );
        layer_remove_all_animations(layer, 0);
    });
}

/// Running layer animations copy settings, notify delegates on start/stop, and honor fill modes.
///
/// A retained forwards-filled animation keeps its final value after completion, while removing an
/// active animation delivers `animationDidStop:finished:(NO)` on the next run-loop turn.
#[own_test]
fn layer_animations_run_tell_their_delegate_and_hold() {
    setup();
    // One main turn throughout: no other test's run loop runs or ticks anything between
    // what is asked for here and the look at it.
    run_loop::as_main(|| {
        let class = define_class("CAAnimTestDelegate", "NSObject", 8);
        methods(
            class,
            &[
                ("animationDidStart:", did_start as usize),
                ("animationDidStop:finished:", did_stop as usize),
            ],
        );
        let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        let layer = runtime::send(
            runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
            "init",
            &[],
        );
        let fade = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_duration(fade, 0, 1.0);
        anim_set_delegate(fade, 0, delegate);
        anim_set_value_for_key(fade, 0, string::make("intro"), string::make("name"));
        let model = Shown::new(0.2, Point::default(), IDENTITY_3D, None);
        add(layer, fade, string::make("fade"));
        let copy = layer_animation_for_key(layer, 0, string::make("fade"));
        assert!(copy != 0 && copy != fade, "the layer holds a copy");
        assert_eq!(string::get(anim_value_for_key(copy, 0, string::make("name"))), "intro");
        let begin = number(copy, "beginTime", 0.0);
        assert!(close(presented_at(layer, model, begin + 0.5).opacity, 0.5));
        let heard_after = |tick_time: f64| {
            tick_at(Some(layer), tick_time);
            HEARD.lock().unwrap().clone()
        };
        assert_eq!(heard_after(begin + 0.1), [("start", copy, true)]);
        assert_eq!(heard_after(begin + 1.5), [("start", copy, true), ("stop", copy, true)]);
        assert_eq!(
            layer_animation_for_key(layer, 0, string::make("fade")),
            0,
            "removed on completion"
        );
        assert_eq!(
            presented_at(layer, model, begin + 1.5).opacity,
            0.2,
            "back to the model value"
        );

        // Held at its end (forwards, not removed).
        HEARD.lock().unwrap().clear();
        let slide = basic(
            "position.x",
            collections::number_float(0.0),
            collections::number_float(100.0),
        );
        anim_set_duration(slide, 0, 1.0);
        anim_set_fill_mode(slide, 0, string::make("forwards"));
        anim_set_removed(slide, 0, 0);
        add(layer, slide, 0);
        // Ticking one layer with a fake clock must leave other layers untouched.
        let other = runtime::send(
            runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
            "init",
            &[],
        );
        let wait = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_duration(wait, 0, 2.0);
        add(other, wait, 0);
        let begin = layers::local_time(layer, run_loop::media_time());
        tick_at(Some(layer), begin + 5.0);
        assert!(animating(other), "another layer's animation still runs");
        layer_remove_all_animations(other, 0);
        assert!(close(presented_at(layer, model, begin + 5.0).position.x, 100.0));
        assert!(animating(layer));
        layer_remove_all_animations(layer, 0);
        assert!(!animating(layer));

        // Removed before completion: delegate receives `finished = NO` on the next run-loop turn.
        HEARD.lock().unwrap().clear();
        let long = basic("opacity", 0, collections::number_float(1.0));
        anim_set_duration(long, 0, 100.0);
        anim_set_delegate(long, 0, delegate);
        add(layer, long, string::make("long"));
        let copy = layer_animation_for_key(layer, 0, string::make("long"));
        layer_remove_animation(layer, 0, string::make("long"));
        run_loop::run_main_loop_briefly();
        let heard = HEARD.lock().unwrap().clone();
        assert!(heard.contains(&("stop", copy, false)), "{heard:?}");
    });
}

/// `CATransaction` supplies default durations and waits for its animations before completing.
///
/// Paused or infinitely repeating animations hold the completion block until removed, and dropping
/// the layer's animation copy releases its strong delegate reference.
#[own_test]
fn transactions_give_duration_and_wait_for_their_animations() {
    setup();
    // One main turn throughout: no other test's run loop runs or ticks anything between
    // what is asked for here and the look at it.
    run_loop::as_main(|| {
        let transaction = runtime::class_named("CATransaction");
        let layer = runtime::send(
            runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
            "init",
            &[],
        );
        let delegate_class = define_class("CAAnimTestCountedDelegate", "NSObject", 8);
        methods(delegate_class, &[("release", counted_release as usize)]);
        let delegate = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
        let descriptor: [usize; 4] = [0, std::mem::size_of::<BlockHeader>(), 0, 0];
        let block = BlockHeader {
            isa: 0,
            flags: 1 << 28,
            reserved: 0,
            invoke: completed as usize,
            descriptor: &descriptor,
        };
        // Runs one main turn and tells whether that many completion blocks have run.
        let done = |expected: usize| {
            run_loop::run_main_loop_briefly();
            COMPLETED.load(Ordering::SeqCst) >= expected
        };

        runtime::send(transaction, "begin", &[]);
        runtime::send(
            transaction,
            "setValue:forKey:",
            &[collections::number_float(2.0), string::make("animationDuration")],
        );
        runtime::send(transaction, "setCompletionBlock:", &[&block as *const _ as usize]);
        let fade = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_delegate(fade, 0, delegate);
        add(layer, fade, string::make("fade"));
        let copy = layer_animation_for_key(layer, 0, string::make("fade"));
        assert_eq!(number(copy, "duration", 0.0), 2.0, "the transaction's duration");
        runtime::send(transaction, "commit", &[]);
        layers::layer_set_speed(layer, 0, 0.0);
        assert!(!done(1), "a paused animation holds the completion");
        RELEASED.lock().unwrap().clear();
        layer_remove_all_animations(layer, 0);
        assert!(done(1), "removed: the completion runs");
        assert!(
            RELEASED.lock().unwrap().contains(&delegate),
            "the copy lets go of its delegate"
        );
        layers::layer_set_speed(layer, 0, 1.0);

        runtime::send(transaction, "begin", &[]);
        runtime::send(transaction, "setCompletionBlock:", &[&block as *const _ as usize]);
        let forever = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_repeat_count(forever, 0, f32::INFINITY);
        add(layer, forever, 0);
        runtime::send(transaction, "commit", &[]);
        assert!(!done(2), "an endless animation holds the completion");
        layer_remove_all_animations(layer, 0);
        assert!(done(2));
    });
}

/// `addAnimation:forKey:` matches Apple's rules for zero duration, nil `keyPath`, timing function, and order.
///
/// A zero effective duration removes any existing animation without adding the new one; a nil
/// `keyPath` defaults to the key; transaction timing functions inherit; stacking follows `beginTime`.
#[own_test]
fn adding_follows_apples_rules_for_duration_key_and_order() {
    setup();
    let transaction = runtime::class_named("CATransaction");
    let layer = runtime::send(
        runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
        "init",
        &[],
    );
    let model = Shown::new(1.0, Point::default(), IDENTITY_3D, None);
    let old = basic(
        "opacity",
        collections::number_float(0.0),
        collections::number_float(1.0),
    );
    anim_set_duration(old, 0, 100.0);
    add(layer, old, string::make("k"));
    runtime::send(transaction, "begin", &[]);
    layers::send_struct(transaction, "setAnimationDuration:", 0.0f64);
    add(
        layer,
        basic("opacity", 0, collections::number_float(0.5)),
        string::make("k"),
    );
    runtime::send(transaction, "commit", &[]);
    assert_eq!(
        layer_animation_for_key(layer, 0, string::make("k")),
        0,
        "no time: not added, the old one gone"
    );

    let unnamed = anim_class_animation(runtime::class_named("CABasicAnimation"), 0);
    anim_set_from(unnamed, 0, collections::number_float(0.0));
    anim_set_to(unnamed, 0, collections::number_float(1.0));
    anim_set_duration(unnamed, 0, 100.0);
    runtime::send(transaction, "begin", &[]);
    let ease_in = function_with_name(runtime::class_named("CAMediaTimingFunction"), 0, string::make("easeIn"));
    runtime::send(transaction, "setAnimationTimingFunction:", &[ease_in]);
    add(layer, unnamed, string::make("opacity"));
    runtime::send(transaction, "commit", &[]);
    let copy = layer_animation_for_key(layer, 0, string::make("opacity"));
    assert!(
        curve_of(object(copy, "timingFunction")).is_some(),
        "the transaction's timing function"
    );
    let begin = number(copy, "beginTime", 0.0);
    let half = curve_of(ease_in).unwrap().at(0.5);
    assert!(
        close(presented_at(layer, model, begin + 50.0).opacity, half),
        "the key is the key path"
    );
    layer_remove_all_animations(layer, 0);

    // Added later with an earlier begin time: applied first, underneath the later-beginning one.
    let now = layers::local_time(layer, run_loop::media_time());
    let late = basic(
        "opacity",
        collections::number_float(0.1),
        collections::number_float(0.1),
    );
    anim_set_duration(late, 0, 100.0);
    anim_set_begin(late, 0, now + 1.0);
    add(layer, late, string::make("late"));
    let early = basic(
        "opacity",
        collections::number_float(0.9),
        collections::number_float(0.9),
    );
    anim_set_duration(early, 0, 100.0);
    anim_set_begin(early, 0, now);
    add(layer, early, string::make("early"));
    assert!(close(
        presented_at(layer, model, layers::global_time(layer, now + 2.0).unwrap()).opacity,
        0.1
    ));
    layer_remove_all_animations(layer, 0);
}

/// Nested `CATransaction` completions wait only for their own animations, while outer completions wait for both.
///
/// A replaced completion block within a transaction still runs when that transaction completes.
#[own_test]
fn inner_completions_wait_only_for_their_own_animations() {
    use Ordering::SeqCst;
    setup();
    // One main turn throughout: no other test's run loop runs or ticks anything between
    // what is asked for here and the look at it.
    run_loop::as_main(|| {
        let transaction = runtime::class_named("CATransaction");
        let new_layer = || {
            runtime::send(
                runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
                "init",
                &[],
            )
        };
        let (first_layer, second_layer) = (new_layer(), new_layer());
        let descriptor: [usize; 4] = [0, std::mem::size_of::<BlockHeader>(), 0, 0];
        let block = |invoke: extern "C" fn(usize)| BlockHeader {
            isa: 0,
            flags: 1 << 28,
            reserved: 0,
            invoke: invoke as usize,
            descriptor: &descriptor,
        };
        let (inner, outer, replaced) = (block(inner_done), block(outer_done), block(replaced_done));

        // A transaction setting outside begin/commit opens the implicit transaction.
        runtime::send(transaction, "setDisableActions:", &[0]);
        runtime::send(transaction, "begin", &[]);
        runtime::send(transaction, "setCompletionBlock:", &[&outer as *const _ as usize]);
        runtime::send(transaction, "begin", &[]);
        runtime::send(transaction, "setCompletionBlock:", &[&inner as *const _ as usize]);
        let short = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_duration(short, 0, 0.1);
        add(first_layer, short, string::make("short"));
        let begin = number(
            layer_animation_for_key(first_layer, 0, string::make("short")),
            "beginTime",
            0.0,
        );
        runtime::send(transaction, "commit", &[]);
        let forever = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_repeat_count(forever, 0, f32::INFINITY);
        add(second_layer, forever, 0);
        runtime::send(transaction, "commit", &[]);
        tick_at(Some(first_layer), begin + 0.2);
        run_loop::run_main_loop_briefly();
        assert!(
            INNER.load(SeqCst) == 1,
            "the inner completion runs when its own animation ends"
        );
        assert!(OUTER.load(SeqCst) == 0, "the outer one waits for its endless animation");
        layer_remove_all_animations(second_layer, 0);
        run_loop::run_main_loop_briefly();
        assert!(OUTER.load(SeqCst) == 1);

        runtime::send(transaction, "begin", &[]);
        runtime::send(transaction, "setCompletionBlock:", &[&replaced as *const _ as usize]);
        runtime::send(transaction, "setCompletionBlock:", &[&inner as *const _ as usize]);
        runtime::send(transaction, "commit", &[]);
        run_loop::run_main_loop_briefly();
        assert!(
            REPLACED.load(SeqCst) == 1 && INNER.load(SeqCst) == 2,
            "a replaced block still runs"
        );
        runtime::send(transaction, "flush", &[]);
    });
}
