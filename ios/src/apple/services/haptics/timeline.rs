//! CoreHaptics playback timeline scheduler, parameter/curve evaluator, and completion dispatch.
//!
//! Used by `super::players` to schedule haptic events onto the main run loop, follow dynamic
//! parameters and linear parameter curves while a long event goes on, and call completion
//! blocks outside locks.
//!
//! Uses `super::{engine, output, pattern, players}`, `super`'s clock helpers,
//! `crate::apple::core_data::run_loop`, `crate::apple::shared::handler_blocks`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: playback constants, internal `delay_until`, `schedule_iteration`, and
//! `finish_player` helpers, `refresh` (how each long event feels now), and private event
//! dispatch and curve interpolation helpers.

use std::sync::Arc;

use super::pattern::{EventSpec, ParameterCurveSpec};
use super::players::{
    engine_of, next_number, players, position_at, LongEvent, PlayerState, HANDLER_COMPLETION, MINIMUM_PLAYBACK_RATE,
};
use super::{
    engine, monotonic_seconds, output, DYNAMIC_INTENSITY_CONTROL, DYNAMIC_SHARPNESS_CONTROL, EVENT_HAPTIC_CONTINUOUS,
    EVENT_HAPTIC_TRANSIENT, HAPTIC_TIME_IMMEDIATE, PARAMETER_HAPTIC_INTENSITY, PARAMETER_HAPTIC_SHARPNESS,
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
/// How often a long event's strength is looked at again, in seconds.
const REFRESH_INTERVAL: f64 = 1.0 / 30.0;
/// A smaller change of strength or sharpness than this is not passed on.
const SMALLEST_CHANGE: f32 = 0.03;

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
        let last_moment = match event.event_type.as_str() {
            EVENT_HAPTIC_TRANSIENT => event.relative_time,
            // A long event already begun at the starting place goes on from there.
            EVENT_HAPTIC_CONTINUOUS => event.relative_time + event.duration.max(0.0),
            _ => continue,
        };
        if last_moment + EVENT_TIME_TOLERANCE < start_offset || (looping && event.relative_time > end_time) {
            continue;
        }
        let fire_delay = start_delay + (event.relative_time - start_offset).max(0.0) / rate;
        let spec = Arc::clone(&spec);
        run_loop::post_after(
            fire_delay,
            Box::new(move || begin_event(player, generation, &spec.events[index], index)),
        );
    }

    let completion_delay = start_delay + (end_time - start_offset).max(0.0) / rate;
    run_loop::post_after(
        completion_delay,
        Box::new(move || handle_iteration_finished(player, generation)),
    );
}

/// Tells the output how each long event of `player` feels at this moment, and ends those that
/// are over, stopped, or paused.
pub(super) fn refresh(player: Id) {
    enum Step {
        Change(output::Touch, f64),
        End,
    }
    let Some(engine_id) = engine_of(player) else {
        return;
    };
    let heard = engine::engine_allows_haptic_output(engine_id);
    let now = monotonic_seconds();
    let steps = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&player)) else {
            return;
        };
        let mut steps = Vec::new();
        let mut going = std::mem::take(&mut state.long_events);
        let spec = Arc::clone(&state.spec);
        let rate = f64::from(state.playback_rate.max(MINIMUM_PLAYBACK_RATE));
        let position = position_at(state, now);
        going.retain_mut(|long| {
            let event = &spec.events[long.index];
            let left = (event.relative_time + event.duration - position) / rate;
            if long.generation != state.generation || !state.playing || state.paused || left <= 0.0 {
                steps.push((long.number, Step::End));
                return false;
            }
            let mut touch = touch_of(state, event, position);
            if state.muted || !heard {
                touch.intensity = 0.0;
            }
            let changed = long.felt.is_none_or(|felt| {
                (felt.intensity - touch.intensity).abs() >= SMALLEST_CHANGE
                    || (felt.sharpness - touch.sharpness).abs() >= SMALLEST_CHANGE
                    || (touch.intensity == 0.0 && felt.intensity != 0.0)
            });
            if changed {
                long.felt = Some(touch);
                steps.push((long.number, Step::Change(touch, left)));
            }
            true
        });
        state.long_events = going;
        steps
    };
    if steps.is_empty() {
        return;
    }
    let device = engine::engine_device(engine_id);
    for (number, step) in steps {
        match step {
            Step::Change(touch, left) => {
                output::buzz(device, number, touch.intensity, touch.sharpness, left);
            }
            Step::End => output::end_buzz(number),
        }
    }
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

/// Plays the event at `index` of the pattern: a tap at once, a long event until it is over.
fn begin_event(player: Id, expected_generation: u64, event: &EventSpec, index: usize) {
    let (engine_id, tap) = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&player)) else {
            return;
        };
        if state.generation != expected_generation || !state.playing || state.paused {
            return;
        }
        if event.event_type == EVENT_HAPTIC_CONTINUOUS {
            state.long_events.push(LongEvent {
                number: next_number(),
                generation: expected_generation,
                index,
                felt: None,
            });
            (state.engine, None)
        } else if state.muted {
            return;
        } else {
            (state.engine, Some(touch_of(state, event, event.relative_time)))
        }
    };
    match tap {
        None => follow(player, expected_generation),
        Some(touch) => {
            if engine::engine_allows_haptic_output(engine_id) {
                output::tap(engine::engine_device(engine_id), touch.intensity, touch.sharpness);
            }
        }
    }
}

/// Keeps the long events of one pass of `player` up to date until none is left.
fn follow(player: Id, generation: u64) {
    refresh(player);
    let goes_on = players()
        .as_ref()
        .and_then(|map| map.get(&player))
        .is_some_and(|state| state.generation == generation && !state.long_events.is_empty());
    if goes_on {
        run_loop::post_after(REFRESH_INTERVAL, Box::new(move || follow(player, generation)));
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
            state.forget_changes();
            Some(state.engine)
        }
    };
    match outcome {
        None => {
            schedule_iteration(player, 0.0, 0.0);
            refresh(player);
        }
        Some(engine_id) => {
            refresh(player);
            finish_player(engine_id, player);
        }
    }
}

/// How `event` feels when the pattern is at `position`.
///
/// A dynamic control holds the latest value given for it, and so does a curve; neither adds to
/// the values it replaced.
fn touch_of(state: &PlayerState, event: &EventSpec, position: f64) -> output::Touch {
    let mut intensity = DEFAULT_INTENSITY;
    let mut sharpness = DEFAULT_SHARPNESS;
    for parameter in &event.parameters {
        if parameter.parameter_id == PARAMETER_HAPTIC_INTENSITY {
            intensity = parameter.value;
        } else if parameter.parameter_id == PARAMETER_HAPTIC_SHARPNESS {
            sharpness = parameter.value;
        }
    }
    let clock = clock_at(state, position);
    let dynamic = |control: &str| {
        state
            .spec
            .dynamic_parameters
            .iter()
            .map(|parameter| (clock_at(state, parameter.relative_time), parameter))
            .chain(state.sent_parameters.iter().map(|sent| (sent.relative_time, sent)))
            .filter(|(from, parameter)| parameter.parameter_id == control && *from <= clock + EVENT_TIME_TOLERANCE)
            .max_by(|first, second| first.0.total_cmp(&second.0))
            .map(|(_, parameter)| parameter.value)
    };
    let curve = |control: &str| {
        state
            .spec
            .parameter_curves
            .iter()
            .map(|curve| (clock_at(state, curve.relative_time), curve))
            .chain(state.scheduled_curves.iter().map(|sent| (sent.relative_time, sent)))
            .filter(|(from, curve)| curve.parameter_id == control && *from <= clock + EVENT_TIME_TOLERANCE)
            .max_by(|first, second| first.0.total_cmp(&second.0))
            .and_then(|(from, curve)| sample_curve(curve, (clock - from).max(0.0)))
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
    output::Touch {
        intensity: intensity.clamp(0.0, 1.0),
        sharpness: sharpness.clamp(0.0, 1.0),
    }
}

/// The engine time at which the pass now playing is (or was, or will be) at `position`.
fn clock_at(state: &PlayerState, position: f64) -> f64 {
    let rate = f64::from(state.playback_rate.max(MINIMUM_PLAYBACK_RATE));
    state.start_clock + (position - state.offset_seconds) / rate
}

/// The value of `curve` this many seconds after it began.
fn sample_curve(curve: &ParameterCurveSpec, local_time: f64) -> Option<f32> {
    let first = curve.control_points.first()?;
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
