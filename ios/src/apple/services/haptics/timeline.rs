//! CoreHaptics playback timeline scheduler, parameter/curve evaluator, and completion dispatch.
//!
//! Used by `super::players` to schedule haptic events onto the main run loop, evaluate dynamic
//! parameters and linear parameter curves at event timestamps, emit pulses to the host sink, and
//! call completion blocks outside locks.
//!
//! Uses `super::{engine, pattern, players}`, `super`'s pulse and clock helpers,
//! `crate::apple::core_data::run_loop`, `crate::apple::shared::handler_blocks`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: playback constants, internal `delay_until`, `schedule_iteration`, and
//! `finish_player` helpers, and private event dispatch and curve interpolation helpers.

use std::sync::Arc;

use super::pattern::{EventSpec, ParameterCurveSpec};
use super::players::{next_number, players, PlayerState, HANDLER_COMPLETION, MINIMUM_PLAYBACK_RATE};
use super::{
    emit_haptic_pulse, engine, monotonic_seconds, HapticPulse, DYNAMIC_INTENSITY_CONTROL, DYNAMIC_SHARPNESS_CONTROL,
    EVENT_HAPTIC_CONTINUOUS, EVENT_HAPTIC_TRANSIENT, HAPTIC_TIME_IMMEDIATE, PARAMETER_HAPTIC_INTENSITY,
    PARAMETER_HAPTIC_SHARPNESS,
};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::shared::handler_blocks;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

const DEFAULT_INTENSITY: f32 = 1.0;
const DEFAULT_SHARPNESS: f32 = 0.5;
const MINIMUM_LOOP_DURATION: f64 = 0.001;
/// An event this little before the starting place still plays, so that changing the rate just
/// after a start does not drop the first tap.
const EVENT_TIME_TOLERANCE: f64 = 0.001;

/// Converts an Apple `CHHapticTime` (`0.0` = immediate or absolute engine time) to a delay.
pub(super) fn delay_until(at_time: f64) -> Result<f64, &'static str> {
    if !at_time.is_finite() || at_time < 0.0 {
        return Err("Haptic time must be non-negative and finite.");
    }
    if at_time <= HAPTIC_TIME_IMMEDIATE {
        Ok(0.0)
    } else {
        Ok((at_time - monotonic_seconds()).max(0.0))
    }
}

/// Schedules one playback pass of `player` starting after `start_delay` at `offset_seconds`.
pub(super) fn schedule_iteration(player: Id, start_delay: f64, offset_seconds: f64) {
    let (engine_id, generation, rate, end_time, looping, start_offset, spec) = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&player)) else {
            return;
        };
        state.generation = next_number();
        state.playing = true;
        state.paused = false;
        state.offset_seconds = offset_seconds.max(0.0);
        state.start_clock = monotonic_seconds() + start_delay;
        let rate = f64::from(state.playback_rate.max(MINIMUM_PLAYBACK_RATE));
        let looping = state.loop_enabled && state.loop_end > 0.0;
        let end_time = if looping { state.loop_end } else { state.spec.duration };
        (
            state.engine,
            state.generation,
            rate,
            end_time,
            looping,
            state.offset_seconds,
            Arc::clone(&state.spec),
        )
    };
    engine::engine_player_started(engine_id, player);

    for (index, event) in spec.events.iter().enumerate() {
        // Events past a loop's end never play; queuing them would only pile up each pass.
        if event.relative_time + EVENT_TIME_TOLERANCE < start_offset || (looping && event.relative_time > end_time) {
            continue;
        }
        if event.event_type != EVENT_HAPTIC_TRANSIENT && event.event_type != EVENT_HAPTIC_CONTINUOUS {
            continue;
        }
        let fire_delay = start_delay + (event.relative_time - start_offset).max(0.0) / rate;
        let spec = Arc::clone(&spec);
        run_loop::post_after(
            fire_delay,
            Box::new(move || dispatch_scheduled_event(player, generation, &spec.events[index], rate)),
        );
    }

    let completion_delay = start_delay + (end_time - start_offset).max(0.0) / rate;
    run_loop::post_after(
        completion_delay,
        Box::new(move || handle_iteration_finished(player, generation)),
    );
}

/// Reports a playback of `player` as over: its completion handler, then its engine.
///
/// The handler runs on a later turn of the main run loop, never inside the call that stopped it.
pub(super) fn finish_player(engine_id: Id, player: Id) {
    let block = handler_blocks::copy_for_call(player, HANDLER_COMPLETION);
    if block != 0 {
        run_loop::post(Work::Native(Box::new(move || {
            let header = block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(block, 0);
            handler_blocks::release(block);
        })));
    }
    {
        let mut table = players();
        if let Some(map) = table.as_mut() {
            if map.get(&player).is_some_and(|state| state.transient) {
                map.remove(&player);
            }
        }
    }
    engine::engine_player_finished(engine_id, player);
}

fn dispatch_scheduled_event(player: Id, expected_generation: u64, event: &EventSpec, rate: f64) {
    let (engine_id, pulse) = {
        let table = players();
        let Some(state) = table.as_ref().and_then(|map| map.get(&player)) else {
            return;
        };
        if state.generation != expected_generation || !state.playing || state.paused || state.muted {
            return;
        }
        let (intensity, sharpness) = evaluate_event_parameters(state, event);
        let pulse = HapticPulse {
            event_type: event.event_type.clone(),
            intensity,
            sharpness,
            duration: (event.duration.max(0.0)) / rate,
        };
        (state.engine, pulse)
    };
    if engine::engine_allows_haptic_output(engine_id) {
        emit_haptic_pulse(pulse);
    }
}

fn handle_iteration_finished(player: Id, expected_generation: u64) {
    let outcome = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&player)) else {
            return;
        };
        if state.generation != expected_generation || !state.playing || state.paused {
            return;
        }
        let loop_duration = if state.loop_end > 0.0 {
            state.loop_end
        } else {
            state.spec.duration
        };
        if state.loop_enabled && loop_duration >= MINIMUM_LOOP_DURATION {
            None
        } else {
            state.playing = false;
            state.offset_seconds = 0.0;
            Some(state.engine)
        }
    };
    match outcome {
        None => schedule_iteration(player, 0.0, 0.0),
        Some(engine_id) => finish_player(engine_id, player),
    }
}

/// The intensity and sharpness an event plays at.
///
/// A dynamic control holds the latest value given for it, and so does a curve; neither adds to
/// the values it replaced.
fn evaluate_event_parameters(state: &PlayerState, event: &EventSpec) -> (f32, f32) {
    let mut intensity = DEFAULT_INTENSITY;
    let mut sharpness = DEFAULT_SHARPNESS;
    for parameter in &event.parameters {
        if parameter.parameter_id == PARAMETER_HAPTIC_INTENSITY {
            intensity = parameter.value;
        } else if parameter.parameter_id == PARAMETER_HAPTIC_SHARPNESS {
            sharpness = parameter.value;
        }
    }
    let at_time = event.relative_time;
    let dynamic = |control: &str| {
        state
            .spec
            .dynamic_parameters
            .iter()
            .chain(&state.sent_parameters)
            .filter(|parameter| parameter.parameter_id == control && parameter.relative_time <= at_time)
            .max_by(|first, second| first.relative_time.total_cmp(&second.relative_time))
            .map(|parameter| parameter.value)
    };
    let curve = |control: &str| {
        state
            .spec
            .parameter_curves
            .iter()
            .chain(&state.scheduled_curves)
            .filter(|curve| curve.parameter_id == control && curve.relative_time <= at_time)
            .max_by(|first, second| first.relative_time.total_cmp(&second.relative_time))
            .and_then(|curve| sample_curve(curve, at_time))
    };
    for value in [dynamic(DYNAMIC_INTENSITY_CONTROL), curve(DYNAMIC_INTENSITY_CONTROL)]
        .into_iter()
        .flatten()
    {
        intensity *= value.clamp(0.0, 1.0);
    }
    for value in [dynamic(DYNAMIC_SHARPNESS_CONTROL), curve(DYNAMIC_SHARPNESS_CONTROL)]
        .into_iter()
        .flatten()
    {
        sharpness += value;
    }
    (intensity.clamp(0.0, 1.0), sharpness.clamp(0.0, 1.0))
}

fn sample_curve(curve: &ParameterCurveSpec, pattern_time: f64) -> Option<f32> {
    if curve.control_points.is_empty() || pattern_time < curve.relative_time {
        return None;
    }
    let local_time = pattern_time - curve.relative_time;
    let first = &curve.control_points[0];
    if local_time <= first.relative_time {
        return Some(first.value);
    }
    for window in curve.control_points.windows(2) {
        let left = &window[0];
        let right = &window[1];
        if local_time <= right.relative_time {
            let span = right.relative_time - left.relative_time;
            if span <= f64::EPSILON {
                return Some(right.value);
            }
            let fraction = ((local_time - left.relative_time) / span) as f32;
            return Some(left.value + (right.value - left.value) * fraction);
        }
    }
    curve.control_points.last().map(|point| point.value)
}
