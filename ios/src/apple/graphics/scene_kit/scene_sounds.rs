//! Sounds of a 3D scene: `SCNAudioSource`, `SCNAudioPlayer`, and the players of a node.
//!
//! Used by `super::register` and `super::scene_view`, once a frame. Uses `super::{math, node, scene_queries}`,
//! `AVAudioPlayer` through messages, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! A sound with a place gets quieter with the distance to the camera and pans to its side.
//!
//! Main parts, in order: the playing sounds, `step`, `register`, and the methods.

use crate::apple::core_data::run_loop::later::call_block_later;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::math::{matrix4_transform_point, vector3_dot, vector3_length, vector3_scale, vector3_sub, VECTOR3_ZERO};
use super::node::node_world_matrix;
use super::scene_queries::resolve_camera_matrices;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Nothing, Part};
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

const FOR_EVER: isize = -1;
const ENDINGS: [&str; 7] = ["", ".caf", ".m4a", ".mp3", ".wav", ".aif", ".aiff"];

struct Playing {
    node: Id,
    /// The game's `SCNAudioPlayer`, held.
    player: Id,
    /// An `AVAudioPlayer`, held, or 0 when the file can't be played.
    sound: Id,
}

/// How many there are: most objects that go need look no further.
static COUNT: AtomicUsize = AtomicUsize::new(0);
static PLAYING: Mutex<Vec<Playing>> = Mutex::new(Vec::new());

fn playing() -> MutexGuard<'static, Vec<Playing>> {
    PLAYING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

const CLASSES: &[Described] = &[
    Described {
        name: "SCNAudioSource",
        properties: &[
            ("url", Copied),
            ("positional", Flag(true)),
            ("volume", Single(1.0)),
            ("rate", Single(1.0)),
            ("reverbBlend", Single(0.0)),
            ("loops", Flag(false)),
            ("shouldStream", Flag(false)),
        ],
        of_object: &[("load", Nothing)],
        ..BARE
    },
    Described {
        name: "SCNAudioPlayer",
        properties: &[
            ("audioSource", Strong),
            ("audioNode", Strong),
            ("willStartPlayback", Copied),
            ("didFinishPlayback", Copied),
        ],
        ..BARE
    },
];

const VIEW: &[Described] = &[Described {
    name: "SCNView",
    properties: &[("audioListener", Strong)],
    of_object: &[
        ("audioEngine", Part("AVAudioEngine")),
        ("audioEnvironmentNode", Part("AVAudioEnvironmentNode")),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    extend(VIEW);
    let source = runtime::class_named("SCNAudioSource");
    class_methods(source, &[("audioSourceNamed:", source_named as usize)]);
    methods(
        source,
        &[
            ("initWithFileNamed:", source_file as usize),
            ("initWithURL:", source_url as usize),
        ],
    );
    let player = runtime::class_named("SCNAudioPlayer");
    class_methods(
        player,
        &[
            ("audioPlayerWithSource:", player_with_source as usize),
            ("audioPlayerWithAVAudioNode:", player_with_node as usize),
        ],
    );
    methods(
        player,
        &[
            ("initWithSource:", player_init as usize),
            ("initWithAVAudioNode:", player_init_node as usize),
        ],
    );
    methods(
        runtime::class_named("SCNNode"),
        &[
            ("addAudioPlayer:", add as usize),
            ("removeAudioPlayer:", remove as usize),
            ("removeAllAudioPlayers", remove_all as usize),
            ("audioPlayers", players as usize),
        ],
    );
    runtime::on_object_finished(forget);
}

fn forget(object: Id) {
    let theirs = {
        // Most objects that go have nothing to do with sounds.
        if COUNT.load(Ordering::Relaxed) == 0 {
            return;
        }
        let mut all = playing();
        let (theirs, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|entry| entry.node == object);
        *all = kept;
        COUNT.store(all.len(), Ordering::Relaxed);
        theirs
    };
    theirs.into_iter().for_each(end);
}

fn end(entry: Playing) {
    if entry.sound != 0 {
        runtime::send(entry.sound, "stop", &[]);
        counted::release(entry.sound);
    }
    counted::release(entry.player);
}

fn take(matches: impl Fn(&Playing) -> bool) -> Vec<Playing> {
    let mut all = playing();
    let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut *all).into_iter().partition(matches);
    *all = kept;
    COUNT.store(all.len(), Ordering::Relaxed);
    taken
}

fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

fn number(object: Id, key: &'static str, usual: f64) -> f64 {
    property_get(object, key).map_or(usual, f64::from_bits)
}

fn set_number(player: Id, name: &str, value: f32) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(player, selector) {
        let set: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(implementation) };
        set(player, selector, value);
    }
}

/// Places the sounds around the camera, and ends those that ran out.
pub(super) fn step(root: Id, point_of_view: Id) {
    if playing().is_empty() || root == 0 {
        return;
    }
    let camera = resolve_camera_matrices(root, point_of_view, 1.0, 1.0);
    let sounds: Vec<(Id, Id, Id)> = playing()
        .iter()
        .map(|entry| (entry.node, entry.player, entry.sound))
        .collect();
    let mut over = Vec::new();
    for (node, player, sound) in sounds {
        if sound == 0 {
            // The game's own sound node: only the game knows when it ends.
            continue;
        }
        if runtime::send(sound, "isPlaying", &[]) & 0xFF == 0 {
            over.push(player);
            continue;
        }
        let source = held(player, "audioSource");
        if property_get(source, "positional") == Some(0) {
            continue;
        }
        let away = vector3_sub(
            matrix4_transform_point(node_world_matrix(node), VECTOR3_ZERO),
            camera.eye,
        );
        let far = vector3_length(away);
        let side = vector3_dot(vector3_scale(away, 1.0 / far.max(1.0)), camera.right);
        set_number(sound, "setVolume:", number(source, "volume", 1.0) as f32 / far.max(1.0));
        set_number(sound, "setPan:", side.clamp(-1.0, 1.0));
    }
    for entry in take(|entry| over.contains(&entry.player)) {
        let block = held(entry.player, "didFinishPlayback");
        if block != 0 {
            call_block_later(block, [0, 0, 0]);
        }
        end(entry);
    }
}

// ----- Methods -----

fn file_url(name: &str) -> Id {
    let folder = app_folder();
    let file = ENDINGS
        .iter()
        .map(|ending| std::path::Path::new(&folder).join(format!("{name}{ending}")))
        .find(|file| file.is_file());
    let Some(file) = file else {
        crate::log!("SceneKit: no sound file \"{name}\"");
        return 0;
    };
    let path = counted::autorelease(string::make(&file.to_string_lossy()));
    runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path])
}

extern "C" fn source_named(class: Class, _: Sel, name: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    match runtime::send(made, "initWithFileNamed:", &[name]) {
        0 => 0,
        made => counted::autorelease(made),
    }
}

extern "C" fn source_file(this: Id, selector: Sel, name: Id) -> Id {
    let name = if name == 0 { String::new() } else { string::get(name) };
    source_url(this, selector, file_url(&name))
}

/// Nil when there is no such file.
extern "C" fn source_url(this: Id, _: Sel, url: Id) -> Id {
    if url == 0 {
        counted::release(this);
        return 0;
    }
    property_set_object(this, "url", url);
    this
}

extern "C" fn player_with_source(class: Class, selector: Sel, source: Id) -> Id {
    match player_init(runtime::alloc_instance(class), selector, source) {
        0 => 0,
        made => counted::autorelease(made),
    }
}

extern "C" fn player_with_node(class: Class, selector: Sel, node: Id) -> Id {
    counted::autorelease(player_init_node(runtime::alloc_instance(class), selector, node))
}

/// Nil without a source.
extern "C" fn player_init(this: Id, _: Sel, source: Id) -> Id {
    if source == 0 {
        counted::release(this);
        return 0;
    }
    property_set_object(this, "audioSource", source);
    this
}

extern "C" fn player_init_node(this: Id, _: Sel, node: Id) -> Id {
    property_set_object(this, "audioNode", node);
    this
}

/// Starts the player's sound at this node.
extern "C" fn add(this: Id, _: Sel, player: Id) {
    if player == 0 {
        return;
    }
    let source = held(player, "audioSource");
    let url = if source == 0 { 0 } else { held(source, "url") };
    let mut sound = 0;
    if url != 0 {
        sound = runtime::send(runtime::class_named("AVAudioPlayer"), "alloc", &[]);
        sound = runtime::send(sound, "initWithContentsOfURL:error:", &[url, 0]);
    }
    let block = held(player, "willStartPlayback");
    if block != 0 {
        call_block_later(block, [0, 0, 0]);
    }
    if sound != 0 {
        let loops = property_get(source, "loops").is_some_and(|value| value != 0);
        runtime::send(sound, "setNumberOfLoops:", &[if loops { FOR_EVER as usize } else { 0 }]);
        set_number(sound, "setVolume:", number(source, "volume", 1.0) as f32);
        let rate = number(source, "rate", 1.0) as f32;
        if rate != 1.0 {
            runtime::send(sound, "setEnableRate:", &[1]);
            set_number(sound, "setRate:", rate);
        }
        runtime::send(sound, "play", &[]);
    }
    counted::retain(player);
    let mut all = playing();
    all.push(Playing {
        node: this,
        player,
        sound,
    });
    COUNT.store(all.len(), Ordering::Relaxed);
}

extern "C" fn remove(this: Id, _: Sel, player: Id) {
    take(|entry| entry.node == this && entry.player == player)
        .into_iter()
        .for_each(end);
}

extern "C" fn remove_all(this: Id, _: Sel) {
    take(|entry| entry.node == this).into_iter().for_each(end);
}

extern "C" fn players(this: Id, _: Sel) -> Id {
    let list: Vec<Id> = playing()
        .iter()
        .filter(|entry| entry.node == this)
        .map(|entry| entry.player)
        .collect();
    counted::autorelease(collections::array_from(&list))
}

/// Plays a source at a node, as an action does.
pub(super) fn play_at(node: Id, source: Id) {
    let player = player_with_source(runtime::class_named("SCNAudioPlayer"), 0, source);
    add(node, 0, player);
}

/// How long a source lasts, in seconds.
pub(super) fn length_of(source: Id) -> f64 {
    let known = property_get(source, "scnSoundLength").map(f64::from_bits);
    if let Some(length) = known {
        return length;
    }
    let sound = runtime::send(runtime::class_named("AVAudioPlayer"), "alloc", &[]);
    let sound = runtime::send(sound, "initWithContentsOfURL:error:", &[held(source, "url"), 0]);
    let selector = runtime::sel("duration");
    let length = match runtime::imp_for(sound, selector) {
        Some(implementation) if sound != 0 => {
            let read: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            read(sound, selector)
        }
        _ => 0.0,
    };
    if sound != 0 {
        counted::release(sound);
    }
    property_set(source, "scnSoundLength", length.to_bits());
    length
}
