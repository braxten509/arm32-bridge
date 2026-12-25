//! `SKAudioNode`, a sound that belongs to a scene, and the `SKAction`s that steer it.
//!
//! Used by `sprite_kit::register`, `super::view` (once a frame), `super::more_actions` (which holds a
//! `SoundKind`), `super::node_copy` and `super::state`. Uses `super::{action, more_actions, node, node_query, scene}`,
//! `AVAudioPlayer` through messages, `services::paths`, `shared::{object, properties, stored_settings}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the kept sounds, `step_sounds`, what the actions do, `register`, and the methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::action::{make_action, ActionKind, ActionSpec};
use super::more_actions::{MoreKind, Progress};
use super::node::ensure_node;
use super::node_query::{scene_of, world_transform};
use super::scene::{scene_local_rect, scene_state, scene_view};
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::string;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

/// `numberOfLoops` of a sound that starts over until it is stopped.
const FOR_EVER: isize = -1;

struct Sound {
    /// An `AVAudioPlayer`, held.
    player: Id,
    playing: bool,
    /// An action said to play or not; until then `autoplayLooped` decides.
    told: Option<bool>,
    volume: f32,
    rate: f32,
    pan: f32,
}

static SOUNDS: Mutex<Option<HashMap<Id, Sound>>> = Mutex::new(None);

fn with_sound<Answer>(node: Id, work: impl FnOnce(&mut Sound) -> Answer) -> Option<Answer> {
    let mut sounds = SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    sounds.as_mut()?.get_mut(&node).map(work)
}

pub(super) fn forget_sound(node: Id) {
    let mut sounds = SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let gone = sounds.as_mut().and_then(|sounds| sounds.remove(&node));
    drop(sounds);
    if let Some(sound) = gone {
        runtime::send(sound.player, "stop", &[]);
        counted::release(sound.player);
    }
}

fn set_number(player: Id, name: &str, value: f32) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(player, selector) {
        let set: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(implementation) };
        set(player, selector, value);
    }
}

/// Starts the sounds that are part of a shown scene, and stops those that no longer are.
pub(super) fn step_sounds(scene: Id) {
    let nodes: Vec<Id> = {
        let sounds = SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match sounds.as_ref() {
            Some(sounds) => sounds.keys().copied().collect(),
            None => return,
        }
    };
    for node in nodes {
        let own_scene = scene_of(node);
        if own_scene != scene && own_scene != 0 && scene_view(own_scene) != 0 {
            continue;
        }
        let looped = property_get(node, "autoplayLooped").is_none_or(|value| value != 0);
        let heard = own_scene == scene && runtime::send(node, "isPaused", &[]) & 0xFF == 0;
        let side = if heard { side_of(node, scene) } else { 0.0 };
        let next = with_sound(node, |sound| {
            let plays = heard && sound.told.unwrap_or(looped);
            let changes = plays != sound.playing;
            sound.playing = plays;
            (sound.player, changes, plays, sound.pan)
        });
        let Some((player, changes, plays, pan)) = next else {
            continue;
        };
        if plays {
            set_number(player, "setPan:", (pan + side).clamp(-1.0, 1.0));
        }
        if changes && plays {
            runtime::send(
                player,
                "setNumberOfLoops:",
                &[if looped { FOR_EVER as usize } else { 0 }],
            );
            runtime::send(player, "play", &[]);
        } else if changes {
            runtime::send(player, "pause", &[]);
        } else if plays && !looped && runtime::send(player, "isPlaying", &[]) & 0xFF == 0 {
            // It ran out: the next `play` starts it again.
            with_sound(node, |sound| (sound.playing, sound.told) = (false, None));
        }
    }
}

/// How far to the left (-1) or right (1) of the scene's listener a node with a place stands.
fn side_of(node: Id, scene: Id) -> f32 {
    let listener = scene_state(scene).listener;
    if listener == 0 || property_get(node, "positional").is_some_and(|value| value == 0) {
        return 0.0;
    }
    let half = (scene_local_rect(scene).size.width / 2.0).max(1.0);
    ((world_transform(node).tx - world_transform(listener).tx) / half) as f32
}

// ----- What actions do -----

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Quality {
    Volume,
    Rate,
    Pan,
    /// Echo, and what is in the way: heard the same here.
    Unheard,
}

#[derive(Clone, Copy)]
pub(super) enum SoundKind {
    Play,
    Pause,
    Stop,
    Change { what: Quality, value: f64, added: bool },
}

impl SoundKind {
    /// The way back; `None` when Apple only waits instead.
    pub(super) fn reversed(self) -> Option<SoundKind> {
        match self {
            SoundKind::Play => Some(SoundKind::Pause),
            SoundKind::Pause => Some(SoundKind::Play),
            SoundKind::Change {
                what,
                value,
                added: true,
            } => Some(SoundKind::Change {
                what,
                value: -value,
                added: true,
            }),
            _ => None,
        }
    }

    /// The value to start from.
    pub(super) fn begin(self, node: Id) -> f64 {
        let SoundKind::Change { what, .. } = self else {
            return 0.0;
        };
        let value = with_sound(node, |sound| match what {
            Quality::Volume => sound.volume,
            Quality::Rate => sound.rate,
            Quality::Pan => sound.pan,
            Quality::Unheard => 0.0,
        });
        f64::from(value.unwrap_or(0.0))
    }

    pub(super) fn apply(self, began: f64, node: Id, progress: Progress) {
        let Some(player) = with_sound(node, |sound| sound.player) else {
            return;
        };
        match self {
            SoundKind::Play => {
                with_sound(node, |sound| sound.told = Some(true));
            }
            SoundKind::Pause | SoundKind::Stop => {
                with_sound(node, |sound| (sound.told, sound.playing) = (Some(false), false));
                // A stopped player starts from the beginning, a paused one where it was.
                runtime::send(player, "pause", &[]);
                if matches!(self, SoundKind::Stop) {
                    let selector = runtime::sel("setCurrentTime:");
                    if let Some(implementation) = runtime::imp_for(player, selector) {
                        let set: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
                        set(player, selector, 0.0);
                    }
                }
            }
            SoundKind::Change { what, value, added } => {
                let goal = if added { began + value } else { value };
                let now = (began + (goal - began) * progress.share) as f32;
                with_sound(node, |sound| match what {
                    Quality::Volume => sound.volume = now,
                    Quality::Rate => sound.rate = now,
                    Quality::Pan => sound.pan = now,
                    Quality::Unheard => {}
                });
                match what {
                    Quality::Volume => set_number(player, "setVolume:", now),
                    Quality::Rate => {
                        runtime::send(player, "setEnableRate:", &[1]);
                        set_number(player, "setRate:", now);
                    }
                    Quality::Pan | Quality::Unheard => {}
                }
            }
        }
    }
}

// ----- The class -----

pub(super) fn register() {
    let class = define_class("SKAudioNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithFileNamed:", init_file as usize),
            ("initWithURL:", init_url as usize),
            ("initWithAVAudioNode:", init_audio_node as usize),
        ],
    );
    stored_settings(
        class,
        &[
            ("autoplayLooped", Setting::Flag(true)),
            ("avAudioNode", Setting::Object),
        ],
    );
    methods(
        class,
        &[
            ("isPositional", positional as usize),
            ("setPositional:", set_positional as usize),
        ],
    );
    class_methods(
        runtime::class_named("SKAction"),
        &[
            ("play", play as usize),
            ("pause", pause as usize),
            ("stop", stop as usize),
            ("changeVolumeTo:duration:", volume_to as usize),
            ("changeVolumeBy:duration:", volume_by as usize),
            ("changePlaybackRateTo:duration:", rate_to as usize),
            ("changePlaybackRateBy:duration:", rate_by as usize),
            ("stereoPanTo:duration:", pan_to as usize),
            ("stereoPanBy:duration:", pan_by as usize),
            ("changeReverbTo:duration:", unheard as usize),
            ("changeReverbBy:duration:", unheard as usize),
            ("changeObstructionTo:duration:", unheard as usize),
            ("changeObstructionBy:duration:", unheard as usize),
            ("changeOcclusionTo:duration:", unheard as usize),
            ("changeOcclusionBy:duration:", unheard as usize),
        ],
    );
}

extern "C" fn positional(this: Id, _: Sel) -> bool {
    property_get(this, "positional").is_none_or(|value| value != 0)
}

extern "C" fn set_positional(this: Id, _: Sel, on: u8) {
    property_set(this, "positional", u64::from(on != 0));
}

/// A sound file of the app; one without an ending may be any kind of sound.
pub(super) fn sound_file(name: &str) -> Option<std::path::PathBuf> {
    let folder = app_folder();
    ["", ".caf", ".m4a", ".mp3", ".wav", ".aif", ".aiff"]
        .iter()
        .map(|ending| std::path::Path::new(&folder).join(format!("{name}{ending}")))
        .find(|file| file.is_file())
}

fn address_of(name: &str) -> Option<Id> {
    let file = sound_file(name)?;
    let path = counted::autorelease(string::make(&file.to_string_lossy()));
    Some(runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[path],
    ))
}

fn give_sound(node: Id, url: Id) {
    let player = runtime::send(runtime::class_named("AVAudioPlayer"), "alloc", &[]);
    let player = runtime::send(player, "initWithContentsOfURL:error:", &[url, 0]);
    if player == 0 {
        return;
    }
    let sound = Sound {
        player,
        playing: false,
        told: None,
        volume: 1.0,
        rate: 1.0,
        pan: 0.0,
    };
    let mut sounds = SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = sounds.get_or_insert_with(HashMap::new).insert(node, sound);
    drop(sounds);
    if let Some(old) = old {
        runtime::send(old.player, "stop", &[]);
        counted::release(old.player);
    }
}

/// A copied node gets a player of its own.
pub(super) fn copy_sound(from: Id, to: Id) {
    let url = property_get(from, "url").unwrap_or(0) as Id;
    if url != 0 && with_sound(from, |_| ()).is_some() {
        init_url(to, 0, url);
    }
}

extern "C" fn init_file(this: Id, _: Sel, name: Id) -> Id {
    ensure_node(this);
    let name = string::get(name);
    match address_of(&name) {
        Some(url) => return init_url(this, 0, url),
        None => crate::log!("SpriteKit: no sound file \"{name}\""),
    }
    this
}

/// Takes in what Apple's scene editor saved.
pub(super) fn read_saved(node: Id, saved: &Saved) {
    property_set(node, "autoplayLooped", u64::from(saved.flag("_autoplayLooped", true)));
    property_set(node, "positional", u64::from(saved.flag("_positional", true)));
    if let Some(name) = saved.text("_audioName") {
        init_file(node, 0, counted::autorelease(string::make(&name)));
    }
}

extern "C" fn init_url(this: Id, _: Sel, url: Id) -> Id {
    ensure_node(this);
    if url != 0 {
        property_set_object(this, "url", url);
        give_sound(this, url);
    }
    this
}

/// The game connects and plays such a node with the engine itself.
extern "C" fn init_audio_node(this: Id, _: Sel, audio_node: Id) -> Id {
    ensure_node(this);
    runtime::send(this, "setAvAudioNode:", &[audio_node]);
    this
}

// ----- Makers of actions -----

fn make(kind: SoundKind, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::More(MoreKind::Sound(kind)), duration))
}

extern "C" fn play(_: Class, _: Sel) -> Id {
    make(SoundKind::Play, 0.0)
}

extern "C" fn pause(_: Class, _: Sel) -> Id {
    make(SoundKind::Pause, 0.0)
}

extern "C" fn stop(_: Class, _: Sel) -> Id {
    make(SoundKind::Stop, 0.0)
}

fn change(what: Quality, value: f32, added: bool, duration: f64) -> Id {
    let value = f64::from(value);
    make(SoundKind::Change { what, value, added }, duration)
}

extern "C" fn volume_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Volume, value, false, duration)
}

extern "C" fn volume_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Volume, value, true, duration)
}

extern "C" fn rate_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Rate, value, false, duration)
}

extern "C" fn rate_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Rate, value, true, duration)
}

extern "C" fn pan_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Pan, value, false, duration)
}

extern "C" fn pan_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Pan, value, true, duration)
}

extern "C" fn unheard(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    change(Quality::Unheard, value, false, duration)
}
