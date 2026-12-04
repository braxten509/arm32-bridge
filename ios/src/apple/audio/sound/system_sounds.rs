//! System Sound Services (`AudioServices*`) one-shot file playback and mixing.
//!
//! Used by `sound::register` and `sound::mix` to register and play short sound files one at a
//! time (built-in phone IDs like vibrate are no-ops). Uses `sound::music_decode`,
//! `sound::music_player`, `apple_objects::runtime`, `fw::string`, and `loader::symbols`.
//!
//! Main parts, in order: ID/error constants and statics, `register()` and mixing/playback helpers,
//! and private `AudioServices*` C ABI entry points.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::music_decode::{open, Source};
use super::music_player::Player;
use super::start;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// First ID handed out; Apple's IDs start above built-in system sound IDs.
const FIRST_SYSTEM_SOUND: u32 = 4097;
/// `kAudioServicesSystemSoundUnspecifiedError`.
const SYSTEM_SOUND_UNSPECIFIED_ERROR: i32 = -1500;

/// Sounds created from files, keyed by `SystemSoundID`.
static SYSTEM_SOUNDS: Mutex<Option<HashMap<u32, Source>>> = Mutex::new(None);
/// The system sound currently playing, if any.
pub(super) static SOUNDING: Mutex<Option<Arc<Player>>> = Mutex::new(None);

/// Registers the `AudioServices*` C functions in the symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioServicesCreateSystemSoundID", create_system_sound as usize);
    registry.function("AudioServicesDisposeSystemSoundID", dispose_system_sound as usize);
    registry.function("AudioServicesPlaySystemSound", play_system_sound as usize);
    // An alert sound also vibrates on iPhone; here it only plays.
    registry.function("AudioServicesPlayAlertSound", play_system_sound as usize);
}

/// Starts playing `source` as the single active system sound, retiring any previous one.
pub(super) fn play_system_source(source: Source) -> Option<Arc<Player>> {
    let rate = match open(&source) {
        Ok((_, rate)) => rate,
        Err(error) => {
            crate::log!("AudioServicesPlaySystemSound: {error}");
            return None;
        }
    };
    let player = Player::new(source, rate);
    player.ensure_worker();
    player.playing.store(true, Ordering::Relaxed);
    let old = SOUNDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .replace(player.clone());
    if let Some(old) = old {
        retire(&old);
    }
    Some(player)
}

/// Stops a system sound permanently so its worker thread exits.
pub(super) fn retire(player: &Player) {
    player.playing.store(false, Ordering::Relaxed);
    player.queue().quit = true;
    player.wake.notify_all();
}

/// Mixes the currently active system sound into `out`, retiring it once it finishes.
pub(super) fn mix_system_sounds(out: &mut [f32], frames: usize, out_rate: f64) {
    let Ok(mut sounding) = SOUNDING.try_lock() else {
        return;
    };
    let Some(player) = sounding.as_ref() else { return };
    if player.mix_into(out, frames, out_rate) {
        // Played to its end.
        retire(player);
        *sounding = None;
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

extern "C" fn play_system_sound(id: u32) {
    let source = SYSTEM_SOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|sounds| sounds.get(&id).cloned());
    let Some(source) = source else { return };
    start();
    play_system_source(source);
}
