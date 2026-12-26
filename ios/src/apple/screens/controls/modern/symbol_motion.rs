//! Symbols that pulse, bounce, turn, come and go in image views and bar buttons.
//!
//! Used by `super::register`.
//! Uses `super::symbol_effects` for what is asked, and Core Animation's own objects for the movement.
//!
//! Main parts, in order: what is running, `register`, one movement's steps, starting, ending, new pictures.

use std::sync::Mutex;

use super::symbol_effects::*;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CONTEXT: &str = "UISymbolEffectCompletionContext";
const SWITCH: &str = "symbolAnimationEnabled";
const TURN: f64 = std::f64::consts::TAU;
/// How long one round of the calm movements takes, and one of the lively ones.
const CALM_SECONDS: f64 = 1.6;
const LIVELY_SECONDS: f64 = 0.6;
/// How long a symbol takes to come, go, or change its size.
const CHANGE_SECONDS: f64 = 0.3;

/// A movement under way. The view isn't held: only its address is compared.
struct Running {
    view: Id,
    kind: u64,
    number: u64,
    /// The program's block, and the movement or transition it is about, which is held.
    done: Option<DoneBlock>,
    movement: Id,
}

static RUNNING: Mutex<(u64, Vec<Running>)> = Mutex::new((0, Vec::new()));

pub(super) fn register() {
    let context = define_class(CONTEXT, "NSObject", 8);
    methods(
        context,
        &[
            ("isFinished", is_finished as usize),
            ("sender", part as usize),
            ("effect", part as usize),
            ("contentTransition", part as usize),
        ],
    );
    let calls = [
        ("addSymbolEffect:", add as usize),
        ("addSymbolEffect:options:", add_with_options as usize),
        ("addSymbolEffect:options:animated:", add_animated as usize),
        ("removeSymbolEffectOfType:", remove as usize),
        ("removeSymbolEffectOfType:options:", remove_with_options as usize),
        ("removeSymbolEffectOfType:options:animated:", remove_animated as usize),
        ("removeAllSymbolEffects", remove_all as usize),
        ("removeAllSymbolEffectsWithOptions:", remove_all_with_options as usize),
        (
            "removeAllSymbolEffectsWithOptions:animated:",
            remove_all_animated as usize,
        ),
        ("setSymbolImage:withContentTransition:", change_picture as usize),
        (
            "setSymbolImage:withContentTransition:options:",
            change_picture_with_options as usize,
        ),
    ];
    let view = runtime::class_named("UIImageView");
    methods(view, &calls);
    methods(
        view,
        &[
            ("addSymbolEffect:options:animated:completion:", add_told as usize),
            (
                "removeSymbolEffectOfType:options:animated:completion:",
                remove_told as usize,
            ),
            (
                "setSymbolImage:withContentTransition:options:completion:",
                change_picture_told as usize,
            ),
        ],
    );
    let item = runtime::class_named("UIBarButtonItem");
    methods(item, &calls);
    methods(
        item,
        &[
            ("isSymbolAnimationEnabled", is_switched_on as usize),
            ("setSymbolAnimationEnabled:", switch as usize),
        ],
    );
}

// ----- What a program is told -----

extern "C" fn is_finished(this: Id, _: Sel) -> bool {
    property_get(this, "finished").unwrap_or(0) != 0
}

extern "C" fn part(this: Id, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    ["sender", "effect", "contentTransition"]
        .into_iter()
        .find(|key| *key == name)
        .and_then(|key| property_get(this, key))
        .unwrap_or(0) as Id
}

/// Tells the program that a movement is over, and lets go of what was held for it.
fn finish(running: Running, is_finished: bool) {
    if let Some(done) = running.done {
        let context = runtime::alloc_instance(runtime::class_named(CONTEXT));
        property_set(context, "finished", u64::from(is_finished));
        property_set_object(context, "sender", running.view);
        let is_transition = matches!(running.kind, REPLACE | AUTOMATIC | MAGIC);
        let key = if is_transition { "contentTransition" } else { "effect" };
        property_set_object(context, key, running.movement);
        done.give(&[context]);
        counted::release(context);
    }
    counted::release(running.movement);
}

/// Ends every running movement of `view` that `is_meant` picks.
fn end(view: Id, is_meant: impl Fn(&Running) -> bool, is_finished: bool) {
    let mut state = RUNNING.lock().unwrap();
    let (kept, others): (Vec<_>, Vec<_>) = std::mem::take(&mut state.1)
        .into_iter()
        .partition(|running| running.view != view || !is_meant(running));
    state.1 = kept;
    drop(state);
    for running in others {
        finish(running, is_finished);
    }
}

// ----- One movement -----

/// How a property goes through its values in one round.
struct Steps {
    path: &'static str,
    values: Vec<f64>,
}

/// A movement in numbers: its steps, how long a round takes, whether it goes on by itself, and
/// whether its last step stays.
struct Motion {
    steps: Vec<Steps>,
    seconds: f64,
    goes_on: bool,
    stays: bool,
}

fn motion_of(movement: Id) -> Motion {
    let direction = direction_of(movement);
    let one = |path, values: &[f64]| Steps {
        path,
        values: values.to_vec(),
    };
    let (steps, seconds) = match kind_of(movement) {
        VARIABLE_COLOR => {
            let low = if has_mark(movement, HIDING) { 0.0 } else { 0.35 };
            let values: &[f64] = if has_mark(movement, REVERSING) {
                &[low, 1.0, low]
            } else {
                &[low, 1.0]
            };
            (vec![one("opacity", values)], CALM_SECONDS)
        }
        PULSE => (vec![one("opacity", &[1.0, 0.4, 1.0])], CALM_SECONDS),
        BREATHE => {
            let mut steps = vec![one("transform.scale", &[1.0, 1.12, 1.0])];
            if direction != 2 {
                steps.push(one("opacity", &[1.0, 0.6, 1.0]));
            }
            (steps, CALM_SECONDS * 1.5)
        }
        BOUNCE => {
            let peak = if direction == 2 { 0.8 } else { 1.2 };
            (
                vec![one("transform.scale", &[1.0, peak, 2.0 - peak * 0.9 - 0.1, 1.0])],
                LIVELY_SECONDS,
            )
        }
        SCALE => {
            let size = if direction == 2 { 0.8 } else { 1.2 };
            (vec![one("transform.scale", &[1.0, size])], CHANGE_SECONDS)
        }
        WIGGLE => (wiggle(movement, direction), LIVELY_SECONDS),
        ROTATE => {
            let end = if direction == 2 { -TURN } else { TURN };
            (vec![one("transform.rotation", &[0.0, end])], CALM_SECONDS)
        }
        APPEAR | DRAW_ON => (come_or_go(direction, true), CHANGE_SECONDS),
        DISAPPEAR | DRAW_OFF => (come_or_go(direction, false), CHANGE_SECONDS),
        _ => (Vec::new(), 0.0),
    };
    Motion {
        steps,
        seconds,
        goes_on: matches!(kind_of(movement), VARIABLE_COLOR | PULSE | BREATHE | ROTATE),
        stays: is_lasting(kind_of(movement)),
    }
}

/// Kinds whose end stays until they are taken away.
fn is_lasting(kind: u64) -> bool {
    matches!(kind, SCALE | APPEAR | DISAPPEAR | DRAW_ON | DRAW_OFF)
}

/// Swings to both sides, dying away: turning, or along a direction.
fn wiggle(movement: Id, direction: u64) -> Vec<Steps> {
    const SWING: [f64; 6] = [0.0, 1.0, -0.8, 0.5, -0.25, 0.0];
    let along = |path, size: f64| Steps {
        path,
        values: SWING.iter().map(|part| part * size).collect(),
    };
    const POINTS: f64 = 3.0;
    if let Some(degrees) = angle_of(movement) {
        let angle = degrees.to_radians();
        return vec![
            along("transform.translation.x", angle.cos() * POINTS),
            along("transform.translation.y", angle.sin() * POINTS),
        ];
    }
    vec![match direction {
        2 => along("transform.rotation", -0.2),
        3 | 8 => along("transform.translation.x", -POINTS),
        4 | 7 => along("transform.translation.x", POINTS),
        5 => along("transform.translation.y", -POINTS),
        6 => along("transform.translation.y", POINTS),
        _ => along("transform.rotation", 0.2),
    }]
}

fn come_or_go(direction: u64, is_coming: bool) -> Vec<Steps> {
    let away = if direction == 2 { 1.3 } else { 0.6 };
    let path = |from: f64, to: f64| if is_coming { vec![from, to] } else { vec![to, from] };
    vec![
        Steps {
            path: "opacity",
            values: path(0.0, 1.0),
        },
        Steps {
            path: "transform.scale",
            values: path(away, 1.0),
        },
    ]
}

/// The key a kind's animation of one property has on the layer.
fn key_of(kind: u64, path: &str) -> Id {
    string::hand_out(&format!("symbol effect {kind} {path}"))
}

/// Puts the movement on the view's layer; gives its length, or None when it goes on for ever.
fn play(view: Id, movement: Id, options: Id, is_animated: bool) -> Option<f64> {
    let (motion, pace) = (motion_of(movement), pace_of(options));
    let seconds = if is_animated {
        motion.seconds / pace.speed
    } else {
        0.001
    };
    let is_endless = !motion.stays && (pace.repeats == FOR_EVER || (pace.repeats == 0 && motion.goes_on));
    let rounds = match pace.repeats {
        _ if motion.stays => 1.0,
        _ if is_endless => f64::from(f32::MAX),
        COUNTED => pace.count,
        _ => 1.0,
    };
    let layer = runtime::send(view, "layer", &[]);
    for steps in motion.steps {
        let class = runtime::class_named("CAKeyframeAnimation");
        let animation = runtime::send(class, "animationWithKeyPath:", &[string::hand_out(steps.path)]);
        let mut values = steps.values;
        // A pause between rounds is a round's last value, held.
        let mut times: Vec<f64> = (0..values.len())
            .map(|place| place as f64 / (values.len() - 1).max(1) as f64)
            .collect();
        let whole = seconds + pace.delay;
        if pace.delay > 0.0 {
            times.iter_mut().for_each(|time| *time *= seconds / whole);
            times.push(1.0);
            values.push(values[values.len() - 1]);
        }
        let numbers = |list: &[f64]| {
            let made: Vec<Id> = list
                .iter()
                .map(|value| counted::autorelease(collections::number_float(*value)))
                .collect();
            super::list(&made)
        };
        let set = |key, value| runtime::send(animation, "setValue:forKey:", &[value, string::hand_out(key)]);
        set("values", numbers(&values));
        set("keyTimes", numbers(&times));
        set("duration", counted::autorelease(collections::number_float(whole)));
        set("repeatCount", counted::autorelease(collections::number_float(rounds)));
        if motion.stays {
            runtime::send(animation, "setFillMode:", &[string::hand_out("forwards")]);
            runtime::send(animation, "setRemovedOnCompletion:", &[0]);
        }
        let key = key_of(kind_of(movement), steps.path);
        runtime::send(layer, "addAnimation:forKey:", &[animation, key]);
    }
    (!is_endless).then_some((seconds + pace.delay) * rounds)
}

/// Takes a kind's movement off the layer.
fn stop(view: Id, kind: u64) {
    let layer = runtime::send(view, "layer", &[]);
    for path in [
        "opacity",
        "transform.scale",
        "transform.rotation",
        "transform.translation.x",
        "transform.translation.y",
    ] {
        runtime::send(layer, "removeAnimationForKey:", &[key_of(kind, path)]);
    }
}

// ----- Adding -----

/// The view a movement is for: an image view itself, or the picture of the button a bar shows for an item.
fn shown(target: Id) -> Id {
    if !runtime::is_kind_of(target, runtime::class_named("UIBarButtonItem")) {
        return target;
    }
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let mut views = collections::array_items(runtime::send(application, "windows", &[]));
    while let Some(view) = views.pop() {
        if property_get(view, "barItem") == Some(target as u64) {
            return match runtime::send(view, "imageView", &[]) {
                0 => view,
                picture => picture,
            };
        }
        views.extend(collections::array_items(runtime::send(view, "subviews", &[])));
    }
    0
}

fn start(target: Id, movement: Id, options: Id, is_animated: bool, done: usize) {
    let view = shown(target);
    let kind = kind_of(movement);
    if view == 0 || kind == 0 {
        return;
    }
    end(view, |running| running.kind == kind, false);
    // What comes undoes what went, and the other way round.
    let opposite = match kind {
        APPEAR => DISAPPEAR,
        DISAPPEAR => APPEAR,
        DRAW_ON => DRAW_OFF,
        DRAW_OFF => DRAW_ON,
        _ => 0,
    };
    if opposite != 0 {
        stop(view, opposite);
    }
    let length = play(view, movement, options, is_animated);
    watch(view, movement, length, done);
}

/// Remembers a movement, and ends it after `length`, if it has an end.
fn watch(view: Id, movement: Id, length: Option<f64>, done: usize) {
    let done = DoneBlock::new(done, &[]);
    let mut state = RUNNING.lock().unwrap();
    state.0 += 1;
    let number = state.0;
    state.1.push(Running {
        view,
        kind: kind_of(movement),
        number,
        done,
        movement: counted::retain(movement),
    });
    drop(state);
    if let Some(length) = length {
        let over = move || end(view, |running| running.number == number, true);
        run_loop::post_after(length, Box::new(over));
    }
}

extern "C" fn add(this: Id, _: Sel, movement: Id) {
    start(this, movement, 0, true, 0);
}

extern "C" fn add_with_options(this: Id, _: Sel, movement: Id, options: Id) {
    start(this, movement, options, true, 0);
}

extern "C" fn add_animated(this: Id, _: Sel, movement: Id, options: Id, is_animated: bool) {
    start(this, movement, options, is_animated, 0);
}

extern "C" fn add_told(this: Id, _: Sel, movement: Id, options: Id, is_animated: bool, done: usize) {
    start(this, movement, options, is_animated, done);
}

// ----- Taking away -----

fn take_away(target: Id, kind: Option<u64>, movement: Id, done: usize) {
    let view = shown(target);
    if view == 0 {
        return;
    }
    let kinds: Vec<u64> = match kind {
        Some(kind) => vec![kind],
        None => (VARIABLE_COLOR..=DRAW_OFF).collect(),
    };
    for kind in &kinds {
        stop(view, *kind);
    }
    end(view, |running| kinds.contains(&running.kind), false);
    if done != 0 {
        watch(view, movement, Some(0.0), done);
    }
}

extern "C" fn remove(this: Id, _: Sel, movement: Id) {
    take_away(this, Some(kind_of(movement)), 0, 0);
}

extern "C" fn remove_with_options(this: Id, _: Sel, movement: Id, _options: Id) {
    take_away(this, Some(kind_of(movement)), 0, 0);
}

extern "C" fn remove_animated(this: Id, _: Sel, movement: Id, _options: Id, _is_animated: bool) {
    take_away(this, Some(kind_of(movement)), 0, 0);
}

extern "C" fn remove_told(this: Id, _: Sel, movement: Id, _options: Id, _is_animated: bool, done: usize) {
    take_away(this, Some(kind_of(movement)), movement, done);
}

extern "C" fn remove_all(this: Id, _: Sel) {
    take_away(this, None, 0, 0);
}

extern "C" fn remove_all_with_options(this: Id, _: Sel, _options: Id) {
    take_away(this, None, 0, 0);
}

extern "C" fn remove_all_animated(this: Id, _: Sel, _options: Id, _is_animated: bool) {
    take_away(this, None, 0, 0);
}

// ----- Another picture -----

/// Sets the new picture at once, as Apple does, and lets it grow in where the old one was.
fn change(target: Id, picture: Id, transition: Id, options: Id, done: usize) {
    runtime::send(target, "setImage:", &[picture]);
    let view = shown(target);
    if view == 0 || kind_of(transition) == 0 {
        return;
    }
    let fallback = fallback_of(transition);
    let style = if fallback == 0 { transition } else { fallback };
    // Only the second way of replacing, up and up, lets the new picture come from above.
    let from = if direction_of(style) == 2 { 1.3 } else { 0.5 };
    let seconds = CHANGE_SECONDS / pace_of(options).speed;
    let layer = runtime::send(view, "layer", &[]);
    for (path, first) in [("opacity", 0.0), ("transform.scale", from)] {
        let class = runtime::class_named("CABasicAnimation");
        let animation = runtime::send(class, "animationWithKeyPath:", &[string::hand_out(path)]);
        for (key, value) in [("fromValue", first), ("toValue", 1.0), ("duration", seconds)] {
            let number = counted::autorelease(collections::number_float(value));
            runtime::send(animation, "setValue:forKey:", &[number, string::hand_out(key)]);
        }
        runtime::send(layer, "addAnimation:forKey:", &[animation, key_of(REPLACE, path)]);
    }
    watch(view, transition, Some(seconds), done);
}

extern "C" fn change_picture(this: Id, _: Sel, picture: Id, transition: Id) {
    change(this, picture, transition, 0, 0);
}

extern "C" fn change_picture_with_options(this: Id, _: Sel, picture: Id, transition: Id, options: Id) {
    change(this, picture, transition, options, 0);
}

extern "C" fn change_picture_told(this: Id, _: Sel, picture: Id, transition: Id, options: Id, done: usize) {
    change(this, picture, transition, options, done);
}

// ----- Bar buttons -----

extern "C" fn is_switched_on(this: Id, _: Sel) -> bool {
    property_get(this, SWITCH).unwrap_or(0) != 0
}

extern "C" fn switch(this: Id, _: Sel, is_on: bool) {
    property_set(this, SWITCH, u64::from(is_on));
}
