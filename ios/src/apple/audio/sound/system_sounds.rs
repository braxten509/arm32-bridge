//! System Sound Services (`AudioServices*`) one-shot file playback and mixing.
//!
//! Used by `sound::register` and `sound::mix` to register and play short sound files one at a
//! time; the built-in IDs that vibrate are felt. Uses `sound::music_decode`, `sound::music_player`,
//! `services::haptics::output`, `apple_objects::runtime`, `apple_system::mach`, `fw::string`, and
//! `loader::symbols`.
//!
//! Main parts, in order: ID/error constants and statics, `register()` and mixing/playback helpers,
//! and private `AudioServices*` C ABI entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::music_decode::{open, Source};
use super::music_player::Player;
use super::{soon_free, start};
use crate::apple::core_data::{run_loop, string};
use crate::apple::services::haptics::output::{self, Touch};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{self, BlockHeader};
use crate::loader::symbols::Registry;

/// First ID handed out; Apple's IDs start above built-in system sound IDs.
const FIRST_SYSTEM_SOUND: u32 = 4097;
/// `kAudioServicesSystemSoundUnspecifiedError`.
const SYSTEM_SOUND_UNSPECIFIED_ERROR: i32 = -1500;
const UNSUPPORTED_PROPERTY: i32 = u32::from_be_bytes(*b"pty?") as i32;
const BAD_PROPERTY_SIZE: i32 = u32::from_be_bytes(*b"!siz") as i32;
const IS_UI_SOUND_PROPERTY: u32 = u32::from_be_bytes(*b"isui");
const COMPLETE_PLAYBACK_PROPERTY: u32 = u32::from_be_bytes(*b"ifdi");

type CompletionCallback = extern "C" fn(u32, usize);

#[derive(Clone, Copy)]
struct CompletionEntry {
    run_loop: Id,
    callback: usize,
    client_data: usize,
    generation: u64,
}

/// `kSystemSoundID_Vibrate` and the other built-in IDs that vibrate instead of playing.
const VIBRATE: u32 = 4095;
const RINGER_VIBRATE: u32 = 1011;
const PEEK: u32 = 1519;
const POP: u32 = 1520;
const CANCELLED: u32 = 1521;

static NEXT_COMPLETION_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Sounds created from files, keyed by `SystemSoundID`.
static SYSTEM_SOUNDS: Mutex<Option<HashMap<u32, Source>>> = Mutex::new(None);
/// Completion callbacks registered per `SystemSoundID`.
static COMPLETIONS: Mutex<Option<HashMap<u32, CompletionEntry>>> = Mutex::new(None);
/// Per-sound boolean properties (`isui`, `ifdi`).
static SOUND_PROPERTIES: Mutex<Option<HashMap<(u32, u32), u32>>> = Mutex::new(None);
/// Blocks to run when a playback ends: `(player address, heap block)`.
static PLAYBACK_BLOCKS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
/// The system sound currently playing, if any: `(sound_id, player)`.
pub(super) static SOUNDING: Mutex<Option<(u32, Arc<Player>)>> = Mutex::new(None);

/// Registers the `AudioServices*` C functions in the symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioServicesCreateSystemSoundID", create_system_sound as usize);
    registry.function("AudioServicesDisposeSystemSoundID", dispose_system_sound as usize);
    registry.function("AudioServicesPlaySystemSound", play_system_sound as usize);
    registry.function(
        "AudioServicesPlaySystemSoundWithCompletion",
        play_system_sound_with_completion as usize,
    );
    registry.function("AudioServicesPlayAlertSound", play_alert_sound as usize);
    registry.function(
        "AudioServicesPlayAlertSoundWithCompletion",
        play_alert_sound_with_completion as usize,
    );
    registry.function(
        "AudioServicesAddSystemSoundCompletion",
        add_system_sound_completion as usize,
    );
    registry.function(
        "AudioServicesRemoveSystemSoundCompletion",
        remove_system_sound_completion as usize,
    );
    registry.function("AudioServicesStopSystemSound", stop_system_sound as usize);
    registry.function(
        "AudioServicesPlaySystemSoundWithVibration",
        play_with_vibration as usize,
    );
    registry.function("AudioServicesGetPropertyInfo", get_property_info as usize);
    registry.function("AudioServicesGetProperty", get_property as usize);
    registry.function("AudioServicesSetProperty", set_property as usize);
}

/// Starts playing `source` as the single active system sound, retiring any previous one.
#[cfg(feature = "own_tests")]
pub(super) fn play_system_source(source: Source) -> Option<Arc<Player>> {
    play_system_source_with_id(0, source, 0)
}

/// Plays `source`; `block` (a heap block this takes over, or 0) runs when the playback ends.
fn play_system_source_with_id(sound_id: u32, source: Source, block: usize) -> Option<Arc<Player>> {
    let rate = match open(&source) {
        Ok((_, rate)) => rate,
        Err(error) => {
            crate::log!("AudioServicesPlaySystemSound: {error}");
            run_later(block);
            return None;
        }
    };
    let player = Player::new(source, rate);
    player.ensure_worker();
    player.playing.store(true, Ordering::Relaxed);
    // Noted before the mixer can see the player, so a very short sound can't end unheard of.
    if block != 0 {
        PLAYBACK_BLOCKS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((Arc::as_ptr(&player) as usize, block));
    }
    let old = SOUNDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .replace((sound_id, player.clone()));
    if let Some((_, old_player)) = old {
        retire(&old_player);
    }
    Some(player)
}

/// Stops a system sound permanently so its worker thread exits.
pub(super) fn retire(player: &Player) {
    player.playing.store(false, Ordering::Relaxed);
    player.queue().quit = true;
    player.wake.notify_all();
    let ended: Vec<usize> = {
        let mut blocks = PLAYBACK_BLOCKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let address = player as *const Player as usize;
        let ended = blocks
            .iter()
            .filter(|(owner, _)| *owner == address)
            .map(|&(_, block)| block)
            .collect();
        blocks.retain(|(owner, _)| *owner != address);
        ended
    };
    for block in ended {
        run_later(block);
    }
}

/// Runs a heap block this owns on a background queue, then lets it go.
fn run_later(block: usize) {
    if block == 0 {
        return;
    }
    mach::dispatch_async(mach::dispatch_get_global_queue(0, 0), block);
    mach::block_release(block as *mut BlockHeader);
}

/// Mixes the currently active system sound into `out`, retiring it once it finishes.
pub(super) fn mix_system_sounds(out: &mut [f32], frames: usize, out_rate: f64) {
    let finished_id = {
        let Some(mut sounding) = soon_free(&SOUNDING) else {
            return;
        };
        let Some((sound_id, player)) = sounding.as_ref() else {
            return;
        };
        if player.mix_into(out, frames, out_rate) {
            let done_id = *sound_id;
            retire(player);
            *sounding = None;
            Some(done_id)
        } else {
            None
        }
    };
    if let Some(sound_id) = finished_id {
        notify_completion(sound_id);
    }
}

fn notify_completion(sound_id: u32) {
    if sound_id == 0 {
        return;
    }
    let entry = COMPLETIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&sound_id).copied());
    let Some(entry) = entry else { return };
    if entry.callback == 0 {
        return;
    }
    let expected_generation = entry.generation;
    let work = run_loop::Work::Native(Box::new(move || {
        let current = COMPLETIONS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|table| table.get(&sound_id).copied())
            .filter(|live| live.generation == expected_generation && live.callback != 0);
        if let Some(live) = current {
            let call: CompletionCallback = unsafe { std::mem::transmute(live.callback) };
            call(sound_id, live.client_data);
        }
    }));
    if entry.run_loop != 0 {
        run_loop::post_to_object(entry.run_loop, work);
    } else {
        run_loop::post(work);
    }
}

extern "C" fn create_system_sound(url: Id, out: *mut u32) -> i32 {
    if url == 0 || out.is_null() {
        return SYSTEM_SOUND_UNSPECIFIED_ERROR;
    }
    let source = Source::File(string::get(runtime::send(url, "path", &[])));
    if let Err(error) = open(&source) {
        crate::log!("AudioServicesCreateSystemSoundID: {error}");
        return SYSTEM_SOUND_UNSPECIFIED_ERROR;
    }
    let mut sounds = SYSTEM_SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sounds = sounds.get_or_insert_with(HashMap::new);
    let id = (FIRST_SYSTEM_SOUND..)
        .find(|id| !sounds.contains_key(id))
        .unwrap_or(FIRST_SYSTEM_SOUND);
    sounds.insert(id, source);
    unsafe { *out = id };
    0
}

extern "C" fn dispose_system_sound(id: u32) -> i32 {
    if let Some(table) = COMPLETIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&id);
    }
    if let Some(table) = SOUND_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.retain(|&(sound_id, _), _| sound_id != id);
    }
    let removed = SYSTEM_SOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|sounds| sounds.remove(&id));
    if removed.is_some() {
        0
    } else {
        SYSTEM_SOUND_UNSPECIFIED_ERROR
    }
}

/// Stops a sound that is being heard; a vibration here is too short to stop.
extern "C" fn stop_system_sound(id: u32) {
    let mut sounding = SOUNDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let stopped = if sounding.as_ref().is_some_and(|(playing, _)| *playing == id) {
        sounding.take()
    } else {
        None
    };
    drop(sounding);
    if let Some((_, player)) = stopped {
        retire(&player);
    }
}

/// `AudioServicesPlaySystemSoundWithVibration(sound, reserved, pattern)`: the pattern becomes one buzz.
extern "C" fn play_with_vibration(id: u32, _reserved: usize, _pattern: usize) {
    play_alert_sound(id);
}

/// Makes the phone felt for the built-in IDs that only vibrate.
fn vibrate(id: u32) {
    const LIGHT: Touch = Touch {
        intensity: 0.5,
        sharpness: 0.6,
    };
    const STRONG: Touch = Touch {
        intensity: 1.0,
        sharpness: 0.6,
    };
    match id {
        VIBRATE | RINGER_VIBRATE => output::plain_vibration(),
        PEEK => output::taps(&[(0.0, LIGHT)]),
        POP => output::taps(&[(0.0, STRONG)]),
        CANCELLED => output::taps(&[(0.0, LIGHT), (0.1, LIGHT), (0.2, LIGHT)]),
        _ => {}
    }
}

/// An alert vibrates along with its sound.
extern "C" fn play_alert_sound(id: u32) {
    if ![VIBRATE, RINGER_VIBRATE].contains(&id) {
        output::plain_vibration();
    }
    play_system_sound(id);
}

extern "C" fn play_alert_sound_with_completion(id: u32, block: usize) {
    if ![VIBRATE, RINGER_VIBRATE].contains(&id) {
        output::plain_vibration();
    }
    play_system_sound_with_completion(id, block);
}

extern "C" fn play_system_sound(id: u32) {
    let source = SYSTEM_SOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|sounds| sounds.get(&id).cloned());
    let Some(source) = source else {
        vibrate(id);
        notify_completion(id);
        return;
    };
    start();
    play_system_source_with_id(id, source, 0);
}

/// Like `AudioServicesPlaySystemSound`, then runs `block` once the sound is over (at once for
/// an ID with no sound file, such as vibration).
extern "C" fn play_system_sound_with_completion(id: u32, block: usize) {
    let block = if block == 0 {
        0
    } else {
        mach::block_copy(block as *mut BlockHeader) as usize
    };
    let source = SYSTEM_SOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|sounds| sounds.get(&id).cloned());
    let Some(source) = source else {
        vibrate(id);
        notify_completion(id);
        run_later(block);
        return;
    };
    start();
    play_system_source_with_id(id, source, block);
}

extern "C" fn add_system_sound_completion(
    sound_id: u32,
    target_run_loop: Id,
    _run_loop_mode: Id,
    callback: usize,
    client_data: usize,
) -> i32 {
    if callback == 0 {
        return SYSTEM_SOUND_UNSPECIFIED_ERROR;
    }
    let generation = NEXT_COMPLETION_GENERATION.fetch_add(1, Ordering::Relaxed);
    COMPLETIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            sound_id,
            CompletionEntry {
                run_loop: target_run_loop,
                callback,
                client_data,
                generation,
            },
        );
    0
}

extern "C" fn remove_system_sound_completion(sound_id: u32) {
    if let Some(table) = COMPLETIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&sound_id);
    }
}

fn specifier_sound_id(specifier_size: u32, specifier: *const u8) -> u32 {
    if !specifier.is_null() && specifier_size >= 4 {
        unsafe { *(specifier as *const u32) }
    } else {
        0
    }
}

extern "C" fn get_property_info(
    property_id: u32,
    _specifier_size: u32,
    _specifier: *const u8,
    out_size: *mut u32,
    out_writable: *mut u8,
) -> i32 {
    if !matches!(property_id, IS_UI_SOUND_PROPERTY | COMPLETE_PLAYBACK_PROPERTY) {
        return UNSUPPORTED_PROPERTY;
    }
    if !out_size.is_null() {
        unsafe { *out_size = 4 };
    }
    if !out_writable.is_null() {
        unsafe { *out_writable = 1 };
    }
    0
}

extern "C" fn get_property(
    property_id: u32,
    specifier_size: u32,
    specifier: *const u8,
    io_size: *mut u32,
    out_data: *mut u8,
) -> i32 {
    if !matches!(property_id, IS_UI_SOUND_PROPERTY | COMPLETE_PLAYBACK_PROPERTY) {
        return UNSUPPORTED_PROPERTY;
    }
    if io_size.is_null() || out_data.is_null() {
        return SYSTEM_SOUND_UNSPECIFIED_ERROR;
    }
    if unsafe { *io_size } < 4 {
        return BAD_PROPERTY_SIZE;
    }
    let sound_id = specifier_sound_id(specifier_size, specifier);
    let default_value = u32::from(property_id == IS_UI_SOUND_PROPERTY);
    let value = SOUND_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&(sound_id, property_id)).copied())
        .unwrap_or(default_value);
    unsafe {
        *(out_data as *mut u32) = value;
        *io_size = 4;
    }
    0
}

extern "C" fn set_property(
    property_id: u32,
    specifier_size: u32,
    specifier: *const u8,
    data_size: u32,
    data: *const u8,
) -> i32 {
    if !matches!(property_id, IS_UI_SOUND_PROPERTY | COMPLETE_PLAYBACK_PROPERTY) {
        return UNSUPPORTED_PROPERTY;
    }
    if data.is_null() || data_size < 4 {
        return BAD_PROPERTY_SIZE;
    }
    let sound_id = specifier_sound_id(specifier_size, specifier);
    let value = unsafe { *(data as *const u32) };
    SOUND_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((sound_id, property_id), value);
    0
}
