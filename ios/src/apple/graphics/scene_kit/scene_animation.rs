//! `SCNAnimation`, its player, timing and events, and what SceneKit adds to `CAAnimation`.
//!
//! An `SCNAnimation` here is a cover around a `CAAnimation`, which holds the values and does the work.
//!
//! Used by `super::node_animations` and `super::register`. Uses `crate::apple::graphics::animation`,
//! `crate::apple::core_data`, `crate::apple::shared`, `crate::apple_objects::runtime` and `crate::apple_system::mach`.
//!
//! Main parts, in order: `register`, finding the animation inside a cover, telling the game, the player,
//! `SCNAnimation`'s properties, and timing functions and events.

use super::node_animations;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::animation::{
    curve_of, hold_stored, set_stored_number, stored_number, stored_object, timing_function, Curve,
};
use crate::apple::graphics::layers::is_kind;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

const INSTANCE_SIZE: usize = 8;
/// The `CAAnimation` inside an `SCNAnimation`.
const CORE: &str = "scnCoreAnimation";
/// More laps than this between two frames tell their events only for the last ones.
const MOST_LAPS: f64 = 100.0;

/// Defines the classes and adds SceneKit's properties to `CAAnimation`.
pub(super) fn register() {
    register_animation();
    let player = define_class("SCNAnimationPlayer", "NSObject", INSTANCE_SIZE);
    class_methods(
        player,
        &[("animationPlayerWithAnimation:", player_with_animation as usize)],
    );
    methods(
        player,
        &[
            ("animation", player_animation as usize),
            ("speed", player_speed as usize),
            ("setSpeed:", player_set_speed as usize),
            ("blendFactor", player_blend as usize),
            ("setBlendFactor:", player_set_blend as usize),
            ("paused", player_paused as usize),
            ("isPaused", player_paused as usize),
            ("setPaused:", player_set_paused as usize),
            ("play", player_play as usize),
            ("stop", player_stop as usize),
            ("stopWithBlendOutDuration:", player_stop as usize),
        ],
    );
    let timing = define_class("SCNTimingFunction", "NSObject", INSTANCE_SIZE);
    class_methods(
        timing,
        &[
            ("functionWithTimingMode:", timing_with_mode as usize),
            ("functionWithCAMediaTimingFunction:", timing_with_curve as usize),
        ],
    );
    let event = define_class("SCNAnimationEvent", "NSObject", INSTANCE_SIZE);
    class_methods(event, &[("animationEventWithKeyTime:block:", event_with_time as usize)]);

    let core = runtime::class_named("CAAnimation");
    class_methods(core, &[("animationWithSCNAnimation:", core_of_cover as usize)]);
    methods(
        core,
        &[
            ("usesSceneTimeBase", uses_scene_time as usize),
            ("setUsesSceneTimeBase:", set_uses_scene_time as usize),
            ("fadeInDuration", fade_in as usize),
            ("setFadeInDuration:", set_fade_in as usize),
            ("fadeOutDuration", fade_out as usize),
            ("setFadeOutDuration:", set_fade_out as usize),
            ("animationEvents", animation_events as usize),
            ("setAnimationEvents:", set_animation_events as usize),
        ],
    );
}

fn register_animation() {
    let animation = define_class("SCNAnimation", "NSObject", INSTANCE_SIZE);
    class_methods(
        animation,
        &[
            ("animation", cover_new as usize),
            ("animationWithCAAnimation:", cover_with_core as usize),
        ],
    );
    methods(
        animation,
        &[
            ("copyWithZone:", cover_copy as usize),
            ("duration", cover_duration as usize),
            ("setDuration:", cover_set_duration as usize),
            ("timeOffset", cover_offset as usize),
            ("setTimeOffset:", cover_set_offset as usize),
            ("startDelay", cover_delay as usize),
            ("setStartDelay:", cover_set_delay as usize),
            ("repeatCount", cover_repeats as usize),
            ("setRepeatCount:", cover_set_repeats as usize),
            ("autoreverses", cover_reverses as usize),
            ("setAutoreverses:", cover_set_reverses as usize),
            ("isRemovedOnCompletion", cover_removed as usize),
            ("setRemovedOnCompletion:", cover_set_removed as usize),
            ("isAdditive", cover_additive as usize),
            ("setAdditive:", cover_set_additive as usize),
            ("isCumulative", cover_cumulative as usize),
            ("setCumulative:", cover_set_cumulative as usize),
            ("isAppliedOnCompletion", cover_applied as usize),
            ("setAppliedOnCompletion:", cover_set_applied as usize),
            ("usesSceneTimeBase", cover_scene_time as usize),
            ("setUsesSceneTimeBase:", cover_set_scene_time as usize),
            ("blendInDuration", cover_blend_in as usize),
            ("setBlendInDuration:", cover_set_blend_in as usize),
            ("blendOutDuration", cover_blend_out as usize),
            ("setBlendOutDuration:", cover_set_blend_out as usize),
            ("keyPath", cover_key_path as usize),
            ("setKeyPath:", cover_set_key_path as usize),
            ("timingFunction", cover_timing as usize),
            ("setTimingFunction:", cover_set_timing as usize),
            ("animationEvents", cover_events as usize),
            ("setAnimationEvents:", cover_set_events as usize),
            ("fillsForward", cover_fills_forward as usize),
            ("setFillsForward:", cover_set_fills_forward as usize),
            ("fillsBackward", cover_fills_backward as usize),
            ("setFillsBackward:", cover_set_fills_backward as usize),
            ("animationDidStart", cover_on_start as usize),
            ("setAnimationDidStart:", cover_set_on_start as usize),
            ("animationDidStop", cover_on_stop as usize),
            ("setAnimationDidStop:", cover_set_on_stop as usize),
        ],
    );
}

/// The `CAAnimation` that does the work of `animation`: itself, or the one inside a cover or a player.
pub(super) fn core_of(animation: Id) -> Id {
    if is_kind(animation, "SCNAnimationPlayer") {
        return core_of(animation_of(animation));
    }
    if is_kind(animation, "SCNAnimation") {
        return core(animation);
    }
    if is_kind(animation, "CAAnimation") {
        animation
    } else {
        0
    }
}

fn core(cover: Id) -> Id {
    property_get(cover, CORE).unwrap_or(0) as Id
}

/// What the game sees as the animation: Apple hands blocks an `SCNAnimation`.
fn cover_of(animation: Id) -> Id {
    cover_with_core(runtime::class_named("SCNAnimation"), 0, animation)
}

/// Tells the game that `animation` on `target` began to move.
pub(super) fn tell_started(animation: Id, target: Id) {
    if animation == 0 {
        return;
    }
    let delegate = stored_object(animation, "delegate");
    if delegate != 0 && runtime::responds(delegate, "animationDidStart:") {
        runtime::send(delegate, "animationDidStart:", &[animation]);
    }
    let block = stored_object(animation, "animationDidStart");
    if block != 0 {
        let run: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
        run(block as usize, cover_of(animation), target);
    }
}

/// Tells the game that `animation` on `target` is over, at its end or because it was taken away.
pub(super) fn tell_stopped(animation: Id, target: Id, finished: bool) {
    if animation == 0 {
        return;
    }
    let delegate = stored_object(animation, "delegate");
    if delegate != 0 && runtime::responds(delegate, "animationDidStop:finished:") {
        runtime::send(
            delegate,
            "animationDidStop:finished:",
            &[animation, usize::from(finished)],
        );
    }
    let block = stored_object(animation, "animationDidStop");
    if block != 0 {
        let run: extern "C" fn(usize, Id, Id, bool) =
            unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
        run(block as usize, cover_of(animation), target, finished);
    }
}

/// Runs the events passed while the animation went from lap position `from` to `to` (1.5 is halfway its second lap).
pub(super) fn tell_events(animation: Id, target: Id, from: f64, to: f64) {
    let events = stored_object(animation, "animationEvents");
    if events == 0 || to <= from {
        return;
    }
    let mut lap = from.floor().max(to.floor() - MOST_LAPS).max(0.0);
    let events = collections::array_items(events);
    while lap <= to {
        for &event in &events {
            let moment = lap + property_get(event, "scnKeyTime").map_or(0.0, f64::from_bits);
            let block = property_get(event, "scnEventBlock").unwrap_or(0) as usize;
            // What starts a lap is not reached by the end of the last one.
            let is_end = to > 0.0 && moment == lap && lap == to;
            if block != 0 && moment > from && moment <= to && !is_end {
                let run: extern "C" fn(usize, Id, Id, bool) =
                    unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
                run(block, cover_of(animation), target, false);
            }
        }
        lap += 1.0;
    }
}

define_property!(player_speed, player_set_speed, "scnPlayerSpeed", f64, 1.0);
define_property!(player_blend, player_set_blend, "scnPlayerBlend", f64, 1.0);
define_property!(player_paused, player_set_paused, "scnPlayerPaused", bool, false);

extern "C" fn player_with_animation(_class: Class, _: Sel, animation: Id) -> Id {
    player_for(animation)
}

/// Makes a player for an animation.
pub(super) fn player_for(animation: Id) -> Id {
    let player = new_object("SCNAnimationPlayer");
    let cover = if is_kind(animation, "CAAnimation") {
        cover_of(animation)
    } else {
        animation
    };
    property_set_object(player, "scnPlayerAnimation", cover);
    player
}

/// A new object that goes away by itself unless someone keeps it.
fn new_object(class: &str) -> Id {
    counted::autorelease(runtime::send(runtime::class_named(class), "new", &[]))
}

/// The animation a player plays.
pub(super) fn animation_of(player: Id) -> Id {
    player_animation(player, 0)
}

extern "C" fn player_animation(this: Id, _: Sel) -> Id {
    property_get(this, "scnPlayerAnimation").unwrap_or(0) as Id
}

/// How fast a player lets time pass: not at all while it is paused.
pub(super) fn player_rate(player: Id) -> f64 {
    if player_paused(player, 0) {
        0.0
    } else {
        player_speed(player, 0)
    }
}

/// Whether the game stopped this player, so that its animation shows nothing.
pub(super) fn is_stopped(player: Id) -> bool {
    property_get(player, "scnPlayerStopped") == Some(1)
}

extern "C" fn player_play(this: Id, _: Sel) {
    property_set(this, "scnPlayerStopped", 0);
    player_set_paused(this, 0, 0);
    node_animations::restart(this);
}

extern "C" fn player_stop(this: Id, _: Sel) {
    property_set(this, "scnPlayerStopped", 1);
}

extern "C" fn core_of_cover(_class: Class, _: Sel, cover: Id) -> Id {
    core_of(cover)
}

extern "C" fn cover_new(class: Class, _: Sel) -> Id {
    cover_with_core(class, 0, new_object("CABasicAnimation"))
}

extern "C" fn cover_with_core(_class: Class, _: Sel, animation: Id) -> Id {
    let cover = new_object("SCNAnimation");
    property_set_object(cover, CORE, animation);
    cover
}

extern "C" fn cover_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cover = runtime::send(runtime::class_named("SCNAnimation"), "new", &[]);
    let copy = runtime::send(core(this), "copy", &[]);
    property_set_object(cover, CORE, copy);
    counted::release(copy);
    cover
}

/// A number of the covered animation, read and changed under its own key.
macro_rules! core_number {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            stored_number(core(this), $key, $default)
        }
        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            set_stored_number(core(this), $key, value);
        }
    };
}

/// A yes or no of the covered animation.
macro_rules! core_answer {
    ($get:ident, $set:ident, $key:literal, $default:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            stored_number(core(this), $key, $default) != 0.0
        }
        extern "C" fn $set(this: Id, _: Sel, value: u8) {
            set_stored_number(core(this), $key, f64::from(u8::from(value != 0)));
        }
    };
}

/// An object of the covered animation; `$how` says what is stored for the given one.
macro_rules! core_object {
    ($get:ident, $set:ident, $key:literal, $how:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            stored_object(core(this), $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            let how: fn(Id) -> Id = $how;
            hold_stored(core(this), $key, how(value));
        }
    };
}

core_number!(cover_duration, cover_set_duration, "duration", 0.0);
core_number!(cover_offset, cover_set_offset, "timeOffset", 0.0);
core_number!(cover_delay, cover_set_delay, "startDelay", 0.0);
core_number!(cover_repeats, cover_set_repeats, "repeatCount", 0.0);
core_number!(cover_blend_in, cover_set_blend_in, "fadeInDuration", 0.0);
core_number!(cover_blend_out, cover_set_blend_out, "fadeOutDuration", 0.0);
core_answer!(cover_reverses, cover_set_reverses, "autoreverses", 0.0);
core_answer!(cover_removed, cover_set_removed, "removedOnCompletion", 1.0);
core_answer!(cover_additive, cover_set_additive, "additive", 0.0);
core_answer!(cover_cumulative, cover_set_cumulative, "cumulative", 0.0);
core_answer!(cover_applied, cover_set_applied, "appliedOnCompletion", 0.0);
core_answer!(cover_scene_time, cover_set_scene_time, "usesSceneTimeBase", 0.0);
core_object!(cover_key_path, cover_set_key_path, "keyPath", |path| path);
core_object!(cover_events, cover_set_events, "animationEvents", |events| events);
core_object!(cover_on_start, cover_set_on_start, "animationDidStart", copy_for_pool);
core_object!(cover_on_stop, cover_set_on_stop, "animationDidStop", copy_for_pool);

/// A block the game may have on its stack is copied before it is kept.
fn copy_of(block: Id) -> Id {
    block_copy(block as *mut BlockHeader) as Id
}

/// The same for a caller who holds what it stores itself.
fn copy_for_pool(block: Id) -> Id {
    counted::autorelease(copy_of(block))
}

extern "C" fn cover_timing(this: Id, _: Sel) -> Id {
    let curve = stored_object(core(this), "timingFunction");
    if curve == 0 {
        0
    } else {
        timing_with_curve(0, 0, curve)
    }
}

extern "C" fn cover_set_timing(this: Id, _: Sel, value: Id) {
    let curve = property_get(value, "scnTimingCurve").unwrap_or(0) as Id;
    hold_stored(core(this), "timingFunction", curve);
}

/// Which ways the animation keeps showing: after its end, and before its start.
fn fills(this: Id) -> (bool, bool) {
    let mode = string::get(stored_object(core(this), "fillMode"));
    (
        matches!(mode.as_str(), "forwards" | "both"),
        matches!(mode.as_str(), "backwards" | "both"),
    )
}

fn set_fills(this: Id, forward: bool, backward: bool) {
    let mode = match (forward, backward) {
        (true, true) => "both",
        (true, false) => "forwards",
        (false, true) => "backwards",
        (false, false) => "removed",
    };
    hold_stored(core(this), "fillMode", string::make(mode));
}

extern "C" fn cover_fills_forward(this: Id, _: Sel) -> bool {
    fills(this).0
}

extern "C" fn cover_set_fills_forward(this: Id, _: Sel, value: u8) {
    set_fills(this, value != 0, fills(this).1);
}

extern "C" fn cover_fills_backward(this: Id, _: Sel) -> bool {
    fills(this).1
}

extern "C" fn cover_set_fills_backward(this: Id, _: Sel, value: u8) {
    set_fills(this, fills(this).0, value != 0);
}

/// Makes a property SceneKit adds to `CAAnimation`, stored where copies of the animation find it.
macro_rules! added_number {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            stored_number(this, $key, 0.0)
        }
        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            set_stored_number(this, $key, value);
        }
    };
}

added_number!(fade_in, set_fade_in, "fadeInDuration");
added_number!(fade_out, set_fade_out, "fadeOutDuration");

extern "C" fn uses_scene_time(this: Id, _: Sel) -> bool {
    stored_number(this, "usesSceneTimeBase", 0.0) != 0.0
}

extern "C" fn set_uses_scene_time(this: Id, _: Sel, value: u8) {
    set_stored_number(this, "usesSceneTimeBase", f64::from(u8::from(value != 0)));
}

extern "C" fn animation_events(this: Id, _: Sel) -> Id {
    stored_object(this, "animationEvents")
}

extern "C" fn set_animation_events(this: Id, _: Sel, events: Id) {
    hold_stored(this, "animationEvents", events);
}

/// `SCNActionTimingMode`: even, slow start, slow end, or both slow.
extern "C" fn timing_with_mode(_class: Class, _: Sel, mode: isize) -> Id {
    let name = match mode {
        1 => "easeIn",
        2 => "easeOut",
        3 => "easeInEaseOut",
        _ => "linear",
    };
    timing_with_curve(0, 0, timing_function(Curve::named(name).unwrap_or(Curve::LINEAR)))
}

extern "C" fn timing_with_curve(_class: Class, _: Sel, curve: Id) -> Id {
    let timing = new_object("SCNTimingFunction");
    if curve_of(curve).is_some() {
        property_set_object(timing, "scnTimingCurve", curve);
    }
    timing
}

extern "C" fn event_with_time(_class: Class, _: Sel, time: f64, block: Id) -> Id {
    let event = new_object("SCNAnimationEvent");
    property_set(event, "scnKeyTime", time.to_bits());
    let copied = copy_of(block);
    property_set_object(event, "scnEventBlock", copied);
    counted::release(copied);
    event
}
