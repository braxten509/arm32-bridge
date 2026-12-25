//! `CAMediaTiming` time conversions and local/global clock mapping for `CALayer`.
//!
//! Used by `super::register`, `graphics::animation` (to evaluate animations in layer time and wake
//! timers in media time), and `graphics::pictures`. Uses `super::{hierarchy, state}`,
//! `super::super::animation`, `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: chain-depth constant, public `local_time` and `global_time` converters,
//! `register`, private ancestor time-chain helper, and Objective-C `CAMediaTiming` methods.

use super::super::animation;
use super::hierarchy::parent_of;
use super::state::{read, with};
use crate::apple::shared::object::methods;
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{Class, Id, Sel};

const MAX_TIMING_CHAIN: usize = 64;

/// Converts media time `global` (`CACurrentMediaTime`) into `layer`'s local time.
pub fn local_time(layer: Id, global: f64) -> f64 {
    time_chain(layer)
        .into_iter()
        .fold(global, |time, (begin, speed, offset)| (time - begin) * speed + offset)
}

/// Converts `layer`'s `local` time back into global media time, returning `None` if paused (`speed == 0`).
pub fn global_time(layer: Id, local: f64) -> Option<f64> {
    let mut time = local;
    for (begin, speed, offset) in time_chain(layer).into_iter().rev() {
        if speed == 0.0 {
            return None;
        }
        time = (time - offset) / speed + begin;
    }
    Some(time)
}

/// Registers `CALayer`'s `CAMediaTiming` properties and time-conversion Objective-C methods.
pub(super) fn register(layer: Class) {
    methods(
        layer,
        &[
            ("convertTime:fromLayer:", layer_convert_time as usize),
            ("convertTime:toLayer:", layer_convert_time_to as usize),
            ("beginTime", layer_begin as usize),
            ("setBeginTime:", layer_set_begin as usize),
            ("speed", layer_speed as usize),
            ("setSpeed:", layer_set_speed as usize),
            ("timeOffset", layer_offset as usize),
            ("setTimeOffset:", layer_set_offset as usize),
        ],
    );
    // A layer lasts as long as its parent unless told otherwise.
    stored_settings(
        layer,
        &[
            ("duration", Setting::Number(f64::INFINITY)),
            ("repeatDuration", Setting::Number(0.0)),
            ("repeatCount", Setting::Single(0.0)),
            ("autoreverses", Setting::Flag(false)),
            // All four; ours always rounds them all.
            ("maskedCorners", Setting::Integer(0b1111)),
        ],
    );
}

/// Updates `layer`'s `CAMediaTiming` speed and asks the animation scheduler to recheck due times.
pub(crate) extern "C" fn layer_set_speed(this: Id, _: Sel, value: f32) {
    with(this, |state| state.speed = value as f64);
    animation::reschedule();
}

/// Collects `(begin, speed, offset)` from the topmost ancestor down to `layer`.
fn time_chain(layer: Id) -> Vec<(f64, f64, f64)> {
    let mut chain = Vec::new();
    let mut current = layer;
    for _ in 0..MAX_TIMING_CHAIN {
        if current == 0 {
            break;
        }
        chain.push(read(current, |state| (state.begin, state.speed, state.offset)));
        current = parent_of(current);
    }
    chain.reverse();
    chain
}

pub(super) extern "C" fn layer_convert_time(this: Id, _: Sel, time: f64, from: Id) -> f64 {
    let global = if from == 0 { Some(time) } else { global_time(from, time) };
    local_time(this, global.unwrap_or(time))
}

pub(super) extern "C" fn layer_convert_time_to(this: Id, _: Sel, time: f64, to: Id) -> f64 {
    let global = global_time(this, time).unwrap_or(time);
    if to == 0 {
        global
    } else {
        local_time(to, global)
    }
}

extern "C" fn layer_begin(this: Id, _: Sel) -> f64 {
    read(this, |state| state.begin)
}

pub(super) extern "C" fn layer_set_begin(this: Id, _: Sel, value: f64) {
    with(this, |state| state.begin = value);
    animation::reschedule();
}

extern "C" fn layer_speed(this: Id, _: Sel) -> f32 {
    read(this, |state| state.speed) as f32
}

extern "C" fn layer_offset(this: Id, _: Sel) -> f64 {
    read(this, |state| state.offset)
}

pub(super) extern "C" fn layer_set_offset(this: Id, _: Sel, value: f64) {
    with(this, |state| state.offset = value);
    animation::reschedule();
}
