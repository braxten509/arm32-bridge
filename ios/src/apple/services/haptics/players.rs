//! Concrete `CHHapticPatternPlayer` and `CHHapticAdvancedPatternPlayer` classes and state.
//!
//! Used by `super::{register, engine, timeline}` to create and control pattern players and to
//! manage their mute, loop, rate, pause, resume, seek, and dynamic parameter state.
//!
//! Uses `super::{engine, pattern, timeline}`, `super`'s error helpers,
//! `crate::apple::core_data::run_loop`, `crate::apple::shared::{handler_blocks, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: player state types and global table, `register`, internal creation,
//! cancellation, and position helpers, and Objective-C basic and advanced player methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::output::Touch;
use super::pattern::{DynamicParameterSpec, ParameterCurveSpec, PatternSpec};
use super::{
    clear_error, engine, monotonic_seconds, pattern, timeline, write_error, ERROR_ENGINE_NOT_RUNNING,
    ERROR_INVALID_PARAMETER, ERROR_INVALID_PATTERN_DATA, ERROR_INVALID_PATTERN_PLAYER, ERROR_INVALID_TIME,
    HAPTIC_TIME_IMMEDIATE, INSTANCE_SIZE,
};
use crate::apple::core_data::run_loop;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods, register_empty_protocol};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const HANDLER_COMPLETION: &str = "chPlayerCompletionHandler";
const DEFAULT_PLAYBACK_RATE: f32 = 1.0;
/// The most curves remembered for one player; past it the oldest goes.
const MOST_CURVES: usize = 64;
pub(super) const MINIMUM_PLAYBACK_RATE: f32 = 0.01;

pub(super) struct PlayerState {
    pub engine: Id,
    pub spec: Arc<PatternSpec>,
    /// Names the pass now scheduled; queued work from any other pass does nothing.
    pub generation: u64,
    /// Changes on each start, stop, and cancel, but not when a loop repeats.
    pub session: u64,
    pub playing: bool,
    pub paused: bool,
    pub muted: bool,
    pub loop_enabled: bool,
    pub loop_end: f64,
    pub playback_rate: f32,
    pub start_clock: f64,
    pub offset_seconds: f64,
    /// Values sent while playing, each with the engine time it holds from (0: always).
    pub sent_parameters: Vec<DynamicParameterSpec>,
    /// Curves sent, each with the engine time it begins at.
    pub scheduled_curves: Vec<ParameterCurveSpec>,
    /// Curves sent before the start, counted from it.
    pub waiting_curves: Vec<ParameterCurveSpec>,
    /// Long events going on now.
    pub long_events: Vec<LongEvent>,
    /// Made by `playPatternFrom...`, which never hands the player out: forgotten when it ends.
    pub transient: bool,
}

/// A long event of the pattern that has begun.
pub(super) struct LongEvent {
    /// Its name at `super::output`.
    pub number: u64,
    /// The pass it belongs to.
    pub generation: u64,
    /// Its place in the pattern's events.
    pub index: usize,
    /// What the output last heard about it.
    pub felt: Option<Touch>,
}

type Table = Option<HashMap<Id, PlayerState>>;

static PLAYERS: Mutex<Table> = Mutex::new(None);

/// Registers `CHHapticPatternPlayer` and `CHHapticAdvancedPatternPlayer` protocols and classes.
pub(super) fn register() {
    let basic_protocol = register_empty_protocol("CHHapticPatternPlayer");
    let advanced_protocol = register_empty_protocol("CHHapticAdvancedPatternPlayer");

    let basic = define_class("CHHapticConcretePatternPlayer", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(basic, &[basic_protocol]);
    methods(
        basic,
        &[
            ("startAtTime:error:", player_start_at_time as usize),
            ("stopAtTime:error:", player_stop_at_time as usize),
            ("sendParameters:atTime:error:", player_send_parameters as usize),
            ("scheduleParameterCurve:atTime:error:", player_schedule_curve as usize),
            ("cancelAndReturnError:", player_cancel as usize),
            ("isMuted", player_is_muted as usize),
            ("setIsMuted:", player_set_is_muted as usize),
            ("setMuted:", player_set_is_muted as usize),
        ],
    );

    let advanced = define_class(
        "CHHapticConcreteAdvancedPatternPlayer",
        "CHHapticConcretePatternPlayer",
        INSTANCE_SIZE,
    );
    runtime::add_protocols(advanced, &[basic_protocol, advanced_protocol]);
    methods(
        advanced,
        &[
            ("loopEnabled", player_loop_enabled as usize),
            ("setLoopEnabled:", player_set_loop_enabled as usize),
            ("loopEnd", player_loop_end as usize),
            ("setLoopEnd:", player_set_loop_end as usize),
            ("playbackRate", player_playback_rate as usize),
            ("setPlaybackRate:", player_set_playback_rate as usize),
            ("pauseAtTime:error:", player_pause_at_time as usize),
            ("resumeAtTime:error:", player_resume_at_time as usize),
            ("seekToOffset:error:", player_seek_to_offset as usize),
            ("completionHandler", player_completion_handler as usize),
            ("setCompletionHandler:", player_set_completion_handler as usize),
        ],
    );
}

/// The player table, locked.
pub(super) fn players() -> MutexGuard<'static, Table> {
    PLAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A number never used before, for passes and sessions.
pub(super) fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Creates a basic or advanced pattern player owned by `engine_id`.
pub(super) fn create_player(engine_id: Id, haptic_pattern: Id, advanced: bool, out_error: *mut Id) -> Id {
    let Some(spec) = pattern::pattern_spec(haptic_pattern) else {
        write_error(
            out_error,
            ERROR_INVALID_PATTERN_DATA,
            "Cannot create player from an uninitialized or nil pattern.",
        );
        return 0;
    };
    clear_error(out_error);
    add_player(engine_id, spec, advanced, false)
}

/// Plays `spec` once on `engine_id` through a player that is forgotten when it ends.
pub(super) fn play_once(engine_id: Id, spec: PatternSpec, out_error: *mut Id) -> bool {
    let player = add_player(engine_id, Arc::new(spec), false, true);
    player_start_at_time(player, 0, HAPTIC_TIME_IMMEDIATE, out_error)
}

/// Cancels any active timeline for `player` without invoking its completion handler.
pub(super) fn cancel_player_silent(player: Id) {
    change(player, halt);
    timeline::refresh(player);
    let mut table = players();
    if let Some(map) = table.as_mut() {
        if map.get(&player).is_some_and(|state| state.transient) {
            map.remove(&player);
        }
    }
}

fn add_player(engine_id: Id, spec: Arc<PatternSpec>, advanced: bool, transient: bool) -> Id {
    let class_name = if advanced {
        "CHHapticConcreteAdvancedPatternPlayer"
    } else {
        "CHHapticConcretePatternPlayer"
    };
    let player = runtime::alloc_instance(runtime::class_named(class_name));
    let loop_end = spec.duration;
    let state = PlayerState {
        engine: engine_id,
        spec,
        generation: 0,
        session: 0,
        playing: false,
        paused: false,
        muted: false,
        loop_enabled: false,
        loop_end,
        playback_rate: DEFAULT_PLAYBACK_RATE,
        start_clock: 0.0,
        offset_seconds: 0.0,
        sent_parameters: Vec::new(),
        scheduled_curves: Vec::new(),
        waiting_curves: Vec::new(),
        long_events: Vec::new(),
        transient,
    };
    players().get_or_insert_with(HashMap::new).insert(player, state);
    player
}

impl PlayerState {
    /// Lets go of the changes sent while it played: the next start begins with the pattern as made.
    pub(super) fn forget_changes(&mut self) {
        self.sent_parameters.clear();
        self.scheduled_curves.clear();
    }
}

/// Stops `state` and winds it back to the start of the pattern.
fn halt(state: &mut PlayerState) {
    state.generation = next_number();
    state.session = next_number();
    state.playing = false;
    state.paused = false;
    state.offset_seconds = 0.0;
    state.forget_changes();
}

/// The place in the pattern that a playing `state` reaches at engine time `clock`.
pub(super) fn position_at(state: &PlayerState, clock: f64) -> f64 {
    let elapsed = (clock - state.start_clock).max(0.0);
    let rate = f64::from(state.playback_rate.max(MINIMUM_PLAYBACK_RATE));
    state.offset_seconds + elapsed * rate
}

/// Stops `this` if it is playing, then tells its completion handler and its engine.
///
/// `session` limits this to the playback that was running when a later stop was asked for.
fn stop_now(this: Id, session: Option<u64>) -> bool {
    let engine_id = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) else {
            return false;
        };
        if session.is_some_and(|session| session != state.session) {
            return true;
        }
        let was_playing = state.playing;
        halt(state);
        was_playing.then_some(state.engine)
    };
    if let Some(engine_id) = engine_id {
        timeline::refresh(this);
        timeline::finish_player(engine_id, this);
    }
    true
}

fn invalid_player(out_error: *mut Id) -> bool {
    write_error(
        out_error,
        ERROR_INVALID_PATTERN_PLAYER,
        "Invalid haptic pattern player.",
    );
    false
}

extern "C" fn player_start_at_time(this: Id, _: Sel, at_time: f64, out_error: *mut Id) -> bool {
    let delay = match timeline::delay_until(at_time) {
        Ok(delay) => delay,
        Err(reason) => {
            write_error(out_error, ERROR_INVALID_TIME, reason);
            return false;
        }
    };
    let Some(engine_id) = engine_of(this) else {
        return invalid_player(out_error);
    };
    if !engine::engine_is_running(engine_id) {
        write_error(
            out_error,
            ERROR_ENGINE_NOT_RUNNING,
            "CHHapticEngine must be started before starting a player.",
        );
        return false;
    }
    let offset = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) else {
            return invalid_player(out_error);
        };
        // A new start begins at the top; only a seek made while stopped moves it.
        if state.playing || state.paused {
            state.offset_seconds = 0.0;
        }
        state.session = next_number();
        let begins = monotonic_seconds() + delay;
        for mut curve in std::mem::take(&mut state.waiting_curves) {
            curve.relative_time += begins;
            state.scheduled_curves.push(curve);
        }
        state.offset_seconds
    };
    timeline::schedule_iteration(this, delay, offset);
    timeline::refresh(this);
    clear_error(out_error);
    true
}

extern "C" fn player_stop_at_time(this: Id, _: Sel, at_time: f64, out_error: *mut Id) -> bool {
    let delay = match timeline::delay_until(at_time) {
        Ok(delay) => delay,
        Err(reason) => {
            write_error(out_error, ERROR_INVALID_TIME, reason);
            return false;
        }
    };
    let Some(session) = players()
        .as_ref()
        .and_then(|map| map.get(&this))
        .map(|state| state.session)
    else {
        return invalid_player(out_error);
    };
    if delay == 0.0 {
        stop_now(this, None);
    } else {
        run_loop::post_after(
            delay,
            Box::new(move || {
                stop_now(this, Some(session));
            }),
        );
    }
    clear_error(out_error);
    true
}

extern "C" fn player_send_parameters(this: Id, _: Sel, parameters: Id, at_time: f64, out_error: *mut Id) -> bool {
    if timeline::delay_until(at_time).is_err() {
        write_error(
            out_error,
            ERROR_INVALID_TIME,
            "Dynamic parameter time must be non-negative and finite.",
        );
        return false;
    }
    let incoming = pattern::extract_dynamic_parameters(parameters);
    {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) else {
            return invalid_player(out_error);
        };
        let now = monotonic_seconds();
        for mut item in incoming {
            // Only a playing player has a later time; otherwise the value holds throughout.
            item.relative_time = if state.playing {
                at_time.max(now) + item.relative_time.max(0.0)
            } else {
                0.0
            };
            // A newer value replaces what was sent for the same control from that time on, and what
            // is over by now.
            let holding = state
                .sent_parameters
                .iter()
                .filter(|old| old.parameter_id == item.parameter_id && old.relative_time <= now)
                .map(|old| old.relative_time)
                .fold(f64::NEG_INFINITY, f64::max);
            state.sent_parameters.retain(|old| {
                old.parameter_id != item.parameter_id
                    || (old.relative_time < item.relative_time && old.relative_time >= holding)
            });
            state.sent_parameters.push(item);
        }
    }
    timeline::refresh(this);
    clear_error(out_error);
    true
}

extern "C" fn player_schedule_curve(this: Id, _: Sel, curve: Id, at_time: f64, out_error: *mut Id) -> bool {
    if timeline::delay_until(at_time).is_err() {
        write_error(
            out_error,
            ERROR_INVALID_TIME,
            "Parameter curve time must be non-negative and finite.",
        );
        return false;
    }
    let Some(mut spec) = pattern::extract_parameter_curve(curve) else {
        write_error(out_error, ERROR_INVALID_PARAMETER, "Parameter curve cannot be nil.");
        return false;
    };
    {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) else {
            return invalid_player(out_error);
        };
        let curves = if state.playing {
            spec.relative_time += at_time.max(monotonic_seconds());
            &mut state.scheduled_curves
        } else {
            &mut state.waiting_curves
        };
        curves.retain(|old| old.parameter_id != spec.parameter_id || old.relative_time < spec.relative_time);
        if curves.len() >= MOST_CURVES {
            curves.remove(0);
        }
        curves.push(spec);
    }
    timeline::refresh(this);
    clear_error(out_error);
    true
}

extern "C" fn player_cancel(this: Id, _: Sel, out_error: *mut Id) -> bool {
    if !stop_now(this, None) {
        return invalid_player(out_error);
    }
    clear_error(out_error);
    true
}

pub(super) fn engine_of(this: Id) -> Option<Id> {
    players()
        .as_ref()
        .and_then(|map| map.get(&this))
        .map(|state| state.engine)
}

fn read<T>(this: Id, missing: T, get: impl FnOnce(&PlayerState) -> T) -> T {
    players().as_ref().and_then(|map| map.get(&this)).map_or(missing, get)
}

fn change(this: Id, set: impl FnOnce(&mut PlayerState)) {
    if let Some(state) = players().as_mut().and_then(|map| map.get_mut(&this)) {
        set(state);
    }
}

extern "C" fn player_is_muted(this: Id, _: Sel) -> bool {
    read(this, false, |state| state.muted)
}

extern "C" fn player_set_is_muted(this: Id, _: Sel, muted: u8) {
    change(this, |state| state.muted = muted != 0);
    timeline::refresh(this);
}

extern "C" fn player_loop_enabled(this: Id, _: Sel) -> bool {
    read(this, false, |state| state.loop_enabled)
}

extern "C" fn player_set_loop_enabled(this: Id, _: Sel, enabled: u8) {
    change(this, |state| state.loop_enabled = enabled != 0);
}

extern "C" fn player_loop_end(this: Id, _: Sel) -> f64 {
    read(this, 0.0, |state| state.loop_end)
}

extern "C" fn player_set_loop_end(this: Id, _: Sel, loop_end: f64) {
    change(this, |state| state.loop_end = loop_end.max(0.0));
}

extern "C" fn player_playback_rate(this: Id, _: Sel) -> f32 {
    read(this, DEFAULT_PLAYBACK_RATE, |state| state.playback_rate)
}

extern "C" fn player_set_playback_rate(this: Id, _: Sel, rate: f32) {
    if rate <= 0.0 || !rate.is_finite() {
        return;
    }
    // A playing player is scheduled again from where it is, so the new rate holds at once.
    let resume = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) else {
            return;
        };
        let now = monotonic_seconds();
        let position = position_at(state, now);
        state.playback_rate = rate;
        (state.playing && !state.paused).then(|| ((state.start_clock - now).max(0.0), position))
    };
    if let Some((delay, position)) = resume {
        timeline::schedule_iteration(this, delay, position);
        timeline::refresh(this);
    }
}

extern "C" fn player_pause_at_time(this: Id, _: Sel, at_time: f64, out_error: *mut Id) -> bool {
    let delay = match timeline::delay_until(at_time) {
        Ok(delay) => delay,
        Err(reason) => {
            write_error(out_error, ERROR_INVALID_TIME, reason);
            return false;
        }
    };
    let Some(session) = players()
        .as_ref()
        .and_then(|map| map.get(&this))
        .map(|state| state.session)
    else {
        return invalid_player(out_error);
    };
    let pause_now = move || {
        change(this, |state| {
            if state.session != session || !state.playing || state.paused {
                return;
            }
            state.offset_seconds = position_at(state, monotonic_seconds());
            state.generation = next_number();
            state.paused = true;
        });
        timeline::refresh(this);
    };
    if delay == 0.0 {
        pause_now();
    } else {
        run_loop::post_after(delay, Box::new(pause_now));
    }
    clear_error(out_error);
    true
}

extern "C" fn player_resume_at_time(this: Id, _: Sel, at_time: f64, out_error: *mut Id) -> bool {
    let delay = match timeline::delay_until(at_time) {
        Ok(delay) => delay,
        Err(reason) => {
            write_error(out_error, ERROR_INVALID_TIME, reason);
            return false;
        }
    };
    let Some(engine_id) = engine_of(this) else {
        return invalid_player(out_error);
    };
    if !engine::engine_is_running(engine_id) {
        write_error(
            out_error,
            ERROR_ENGINE_NOT_RUNNING,
            "CHHapticEngine must be running to resume a player.",
        );
        return false;
    }
    let session = read(this, 0, |state| state.session);
    let resume_now = move || {
        let paused_at = read(this, None, |state| {
            (state.paused && state.session == session).then_some(state.offset_seconds)
        });
        if let Some(offset) = paused_at {
            timeline::schedule_iteration(this, 0.0, offset);
        }
    };
    if delay == 0.0 {
        resume_now();
    } else {
        // A pause asked for an earlier moment has come by then.
        run_loop::post_after(delay, Box::new(resume_now));
    }
    clear_error(out_error);
    true
}

extern "C" fn player_seek_to_offset(this: Id, _: Sel, offset: f64, out_error: *mut Id) -> bool {
    if !offset.is_finite() || offset < 0.0 {
        write_error(out_error, ERROR_INVALID_TIME, "Seek offset must be non-negative.");
        return false;
    }
    let reschedule = {
        let mut table = players();
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) else {
            return invalid_player(out_error);
        };
        state.offset_seconds = offset;
        state.playing && !state.paused
    };
    if reschedule {
        timeline::schedule_iteration(this, 0.0, offset);
        timeline::refresh(this);
    }
    clear_error(out_error);
    true
}

extern "C" fn player_completion_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_COMPLETION)
}

extern "C" fn player_set_completion_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_COMPLETION, block);
}
