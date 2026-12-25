//! `CHHapticCapabilities` and `CHHapticEngine`: lifecycle, audio resources, and player factory.
//!
//! Used by `super::{register, players}` and `game_controller::devices` (`GCDeviceHaptics`).
//! Tracks engine running/mute state, registered audio resources, active players, and completion
//! handlers while ensuring no lock is held during Objective-C callbacks.
//!
//! Uses `super::{pattern_format, players}`, `super`'s error, sink, and clock helpers,
//! `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::shared::{handler_blocks, object, properties}`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: handler keys and engine state structs, global engine table, `register`,
//! internal player-tracking hooks, and Objective-C capability and engine methods.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::pattern::PatternSpec;
use super::{
    clear_error, monotonic_seconds, output, pattern_format, phone_vibrates, players, write_error,
    ERROR_INVALID_AUDIO_RESOURCE, INSTANCE_SIZE,
};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::string;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const KEY_MUTED_HAPTICS: &str = "chMutedForHaptics";
const KEY_AUDIO_ONLY: &str = "chPlaysAudioOnly";
/// The controller an engine makes felt, as its device number plus `DEVICE_BASE`; none: the phone.
const KEY_DEVICE: &str = "chDevice";
const DEVICE_BASE: i64 = 1;

const HANDLER_STOPPED: &str = "chEngineStoppedHandler";
const HANDLER_RESET: &str = "chEngineResetHandler";
const HANDLER_FINISHED: &str = "chEnginePlayersFinishedHandler";

/// `CHHapticEngineFinishedActionStopEngine`.
const FINISHED_ACTION_STOP_ENGINE: isize = 1;

#[derive(Default)]
struct EngineState {
    running: bool,
    /// Players with a playback under way (or paused); a finished one is not remembered.
    active_players: HashSet<Id>,
    audio_resources: HashMap<usize, String>,
}

static ENGINES: Mutex<Option<HashMap<Id, EngineState>>> = Mutex::new(None);
static NEXT_AUDIO_RESOURCE: AtomicUsize = AtomicUsize::new(1);
static CAPABILITIES_SINGLETON: OnceLock<Id> = OnceLock::new();

/// Registers `CHHapticCapabilities` and `CHHapticEngine`.
pub(super) fn register() {
    let capability_protocol = register_empty_protocol("CHHapticDeviceCapability");

    let capabilities = define_class("CHHapticCapabilities", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(capabilities, &[capability_protocol]);
    methods(
        capabilities,
        &[
            ("supportsHaptics", capabilities_supports_haptics as usize),
            ("supportsAudio", capabilities_supports_audio as usize),
        ],
    );

    let engine = define_class("CHHapticEngine", "NSObject", INSTANCE_SIZE);
    class_methods(engine, &[("capabilitiesForHardware", engine_capabilities as usize)]);
    methods(
        engine,
        &[
            ("init", engine_init as usize),
            ("initAndReturnError:", engine_init_error as usize),
            ("initWithAudioSession:error:", engine_init_audio_session as usize),
            ("startAndReturnError:", engine_start as usize),
            ("startWithCompletionHandler:", engine_start_completion as usize),
            ("stopWithCompletionHandler:", engine_stop_completion as usize),
            ("notifyWhenPlayersFinished:", engine_notify_finished as usize),
            ("createPlayerWithPattern:error:", engine_create_player as usize),
            (
                "createAdvancedPlayerWithPattern:error:",
                engine_create_advanced_player as usize,
            ),
            (
                "registerAudioResource:options:error:",
                engine_register_audio_resource as usize,
            ),
            (
                "unregisterAudioResource:error:",
                engine_unregister_audio_resource as usize,
            ),
            ("playPatternFromURL:error:", engine_play_from_url as usize),
            ("playPatternFromData:error:", engine_play_from_data as usize),
            ("currentTime", engine_current_time as usize),
            ("isMutedForAudio", engine_muted_audio as usize),
            ("setMutedForAudio:", engine_set_muted_audio as usize),
            ("setIsMutedForAudio:", engine_set_muted_audio as usize),
            ("isMutedForHaptics", engine_muted_haptics as usize),
            ("setMutedForHaptics:", engine_set_muted_haptics as usize),
            ("setIsMutedForHaptics:", engine_set_muted_haptics as usize),
            ("isAutoShutdownEnabled", engine_auto_shutdown as usize),
            ("setAutoShutdownEnabled:", engine_set_auto_shutdown as usize),
            ("setIsAutoShutdownEnabled:", engine_set_auto_shutdown as usize),
            ("playsHapticsOnly", engine_haptics_only as usize),
            ("setPlaysHapticsOnly:", engine_set_haptics_only as usize),
            ("playsAudioOnly", engine_audio_only as usize),
            ("setPlaysAudioOnly:", engine_set_audio_only as usize),
            ("stoppedHandler", engine_stopped_handler as usize),
            ("setStoppedHandler:", engine_set_stopped_handler as usize),
            ("resetHandler", engine_reset_handler as usize),
            ("setResetHandler:", engine_set_reset_handler as usize),
        ],
    );
}

/// Looks up the registered file path for a previously registered audio resource identifier.
pub(super) fn audio_resource_path(resource_id: usize) -> Option<String> {
    ENGINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .values()
        .find_map(|state| state.audio_resources.get(&resource_id).cloned())
}

/// Reports whether `engine` has been started and not stopped.
pub(super) fn engine_is_running(engine: Id) -> bool {
    ENGINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&engine))
        .is_some_and(|state| state.running)
}

/// Reports whether `engine` currently allows haptic pulses to be emitted to the host sink.
pub(super) fn engine_allows_haptic_output(engine: Id) -> bool {
    let muted_haptics = property_get(engine, KEY_MUTED_HAPTICS).is_some_and(|value| value != 0);
    let audio_only = property_get(engine, KEY_AUDIO_ONLY).is_some_and(|value| value != 0);
    engine_is_running(engine) && !muted_haptics && !audio_only
}

/// Makes `engine` be felt in the controller with this device number.
pub(crate) fn play_on_device(engine: Id, device: i32) {
    property_set(engine, KEY_DEVICE, (i64::from(device) + DEVICE_BASE) as u64);
}

/// The device number `engine` is felt on.
pub(super) fn engine_device(engine: Id) -> i32 {
    property_get(engine, KEY_DEVICE).map_or(output::PHONE, |kept| (kept as i64 - DEVICE_BASE) as i32)
}

/// Marks `player` as actively playing on `engine`.
pub(super) fn engine_player_started(engine: Id, player: Id) {
    let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.get_or_insert_with(HashMap::new).entry(engine).or_default();
    state.active_players.insert(player);
}

/// Marks `player` as finished and fires any `notifyWhenPlayersFinished:` block when idle.
pub(super) fn engine_player_finished(engine: Id, player: Id) {
    let became_idle = {
        let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&engine)) else {
            return;
        };
        state.active_players.remove(&player);
        state.active_players.is_empty()
    };
    if became_idle {
        fire_finished_handler_if_set(engine);
    }
}

fn ensure_engine_entry(engine: Id) {
    let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.get_or_insert_with(HashMap::new).entry(engine).or_default();
}

fn stop_engine_internal(engine: Id) {
    let playing: Vec<Id> = {
        let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.as_mut().and_then(|map| map.get_mut(&engine)) else {
            return;
        };
        state.running = false;
        state.active_players.drain().collect()
    };
    for player in playing {
        players::cancel_player_silent(player);
    }
}

fn fire_finished_handler_if_set(engine: Id) {
    // Taken, not copied, so that two threads cannot both call it.
    let block = handler_blocks::take(engine, HANDLER_FINISHED);
    if block == 0 {
        return;
    }
    run_loop::post(Work::Native(Box::new(move || {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) -> isize = unsafe { std::mem::transmute((*header).invoke) };
        let action = invoke(block, 0);
        handler_blocks::release(block);
        if action == FINISHED_ACTION_STOP_ENGINE {
            stop_engine_internal(engine);
        }
    })));
}

fn invoke_error_completion_async(completion: usize, error: Id) {
    if completion == 0 {
        return;
    }
    let copied = block_copy(completion as *mut BlockHeader) as usize;
    run_loop::post(Work::Native(Box::new(move || {
        let header = copied as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied, error);
        block_release(copied as *mut BlockHeader);
    })));
}

define_property!(
    engine_muted_audio,
    engine_set_muted_audio,
    "chMutedForAudio",
    bool,
    false
);
define_property!(
    engine_muted_haptics,
    engine_set_muted_haptics,
    "chMutedForHaptics",
    bool,
    false
);
define_property!(
    engine_auto_shutdown,
    engine_set_auto_shutdown,
    "chAutoShutdownEnabled",
    bool,
    false
);
define_property!(
    engine_haptics_only,
    engine_set_haptics_only,
    "chPlaysHapticsOnly",
    bool,
    false
);
define_property!(
    engine_audio_only,
    engine_set_audio_only,
    "chPlaysAudioOnly",
    bool,
    false
);

extern "C" fn capabilities_supports_haptics(_this: Id, _: Sel) -> bool {
    phone_vibrates()
}

/// Audio events and custom waveforms are not played yet.
extern "C" fn capabilities_supports_audio(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn engine_capabilities(_class: Class, _: Sel) -> Id {
    *CAPABILITIES_SINGLETON.get_or_init(|| runtime::alloc_instance(runtime::class_named("CHHapticCapabilities")))
}

extern "C" fn engine_init(this: Id, _: Sel) -> Id {
    engine_init_error(this, 0, std::ptr::null_mut())
}

extern "C" fn engine_init_error(this: Id, _: Sel, out_error: *mut Id) -> Id {
    clear_error(out_error);
    ensure_engine_entry(this);
    this
}

extern "C" fn engine_init_audio_session(this: Id, _: Sel, _audio_session: Id, out_error: *mut Id) -> Id {
    engine_init_error(this, 0, out_error)
}

extern "C" fn engine_start(this: Id, _: Sel, out_error: *mut Id) -> bool {
    clear_error(out_error);
    let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.get_or_insert_with(HashMap::new).entry(this).or_default().running = true;
    true
}

extern "C" fn engine_start_completion(this: Id, _: Sel, completion: usize) {
    {
        let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_or_insert_with(HashMap::new).entry(this).or_default().running = true;
    }
    invoke_error_completion_async(completion, 0);
}

extern "C" fn engine_stop_completion(this: Id, _: Sel, completion: usize) {
    stop_engine_internal(this);
    invoke_error_completion_async(completion, 0);
}

extern "C" fn engine_notify_finished(this: Id, _: Sel, handler: usize) {
    handler_blocks::set(this, HANDLER_FINISHED, handler);
    if handler == 0 {
        return;
    }
    let is_idle = ENGINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .is_none_or(|state| state.active_players.is_empty());
    if is_idle {
        fire_finished_handler_if_set(this);
    }
}

extern "C" fn engine_create_player(this: Id, _: Sel, haptic_pattern: Id, out_error: *mut Id) -> Id {
    players::create_player(this, haptic_pattern, false, out_error)
}

extern "C" fn engine_create_advanced_player(this: Id, _: Sel, haptic_pattern: Id, out_error: *mut Id) -> Id {
    players::create_player(this, haptic_pattern, true, out_error)
}

extern "C" fn engine_register_audio_resource(
    this: Id,
    _: Sel,
    resource_url: Id,
    _options: Id,
    out_error: *mut Id,
) -> usize {
    if resource_url == 0 {
        write_error(
            out_error,
            ERROR_INVALID_AUDIO_RESOURCE,
            "Audio resource URL cannot be nil.",
        );
        return 0;
    }
    let path_object = runtime::send(resource_url, "path", &[]);
    let path_text = if path_object == 0 {
        String::new()
    } else {
        string::get(path_object)
    };
    let identifier = NEXT_AUDIO_RESOURCE.fetch_add(1, Ordering::Relaxed);
    let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .audio_resources
        .insert(identifier, path_text);
    drop(table);
    clear_error(out_error);
    identifier
}

extern "C" fn engine_unregister_audio_resource(this: Id, _: Sel, resource_id: usize, out_error: *mut Id) -> bool {
    let removed = {
        let mut table = ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_mut()
            .and_then(|map| map.get_mut(&this))
            .is_some_and(|state| state.audio_resources.remove(&resource_id).is_some())
    };
    if removed {
        clear_error(out_error);
    } else {
        write_error(
            out_error,
            ERROR_INVALID_AUDIO_RESOURCE,
            "Audio resource identifier is not registered.",
        );
    }
    removed
}

extern "C" fn engine_play_from_url(this: Id, _: Sel, url: Id, out_error: *mut Id) -> bool {
    pattern_format::spec_from_url(url, out_error).is_some_and(|spec| play_now(this, spec, out_error))
}

extern "C" fn engine_play_from_data(this: Id, _: Sel, bytes: Id, out_error: *mut Id) -> bool {
    pattern_format::spec_from_data(bytes, out_error).is_some_and(|spec| play_now(this, spec, out_error))
}

fn play_now(engine: Id, spec: PatternSpec, out_error: *mut Id) -> bool {
    if !engine_is_running(engine) {
        engine_start(engine, 0, out_error);
    }
    players::play_once(engine, spec, out_error)
}

extern "C" fn engine_current_time(_this: Id, _: Sel) -> f64 {
    monotonic_seconds()
}

extern "C" fn engine_stopped_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_STOPPED)
}

extern "C" fn engine_set_stopped_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_STOPPED, block);
}

extern "C" fn engine_reset_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_RESET)
}

extern "C" fn engine_set_reset_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_RESET, block);
}
