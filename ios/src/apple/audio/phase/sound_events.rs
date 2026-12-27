//! `PHASESoundEvent`: making one, its transport calls, and what it holds while it plays.
//!
//! Used by `super::{control, engine_mixer, register}`. Uses `super::{event_tree, levels, pull,
//! render, sound_nodes}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, done_blocks, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Event` and the event table, ending events, the control thread's turn,
//! then `register` and the Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::assets::lookup_registry_asset;
use super::engine_mixer::{engine_registry_of, surroundings_of};
use super::event_tree::{Layer, Tree};
use super::levels::set_levels;
use super::render::{Feed, Plan, Played};
use super::sound_nodes::{forget_push_queue, keep_push_queue};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, handler_blocks};
use crate::apple_objects::runtime::{Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
pub(super) const RENDERING_STOPPED: isize = 0;
pub(super) const RENDERING_STARTED: isize = 1;
const RENDERING_PAUSED: isize = 2;
const PREPARE_NOT_STARTED: isize = 0;
const PREPARE_IN_PROGRESS: isize = 1;
const PREPARE_PREPARED: isize = 2;
/// `PHASESoundEventPrepareHandlerReasonPrepared`.
const PREPARED: usize = 1;
/// `PHASESoundEventStartHandlerReason`.
const START_FAILED: usize = 0;
const FINISHED_PLAYING: usize = 1;
const TERMINATED: usize = 2;
/// `PHASESoundEventSeekHandlerReason`.
const SEEK_FAILED: usize = 0;
const SEEK_SUCCESSFUL: usize = 2;
const ERROR_DOMAIN: &str = "com.apple.coreaudio.phase";
/// `PHASESoundEventErrorNotFound`.
const EVENT_NOT_FOUND: isize = 1_346_925_665;

struct Event {
    engine: Id,
    state: isize,
    prepared: bool,
    indefinite: bool,
    layers: Vec<Layer>,
    completion: Option<DoneBlock>,
    push_nodes: Vec<Id>,
    /// Objects the voices read, retained until the event ends.
    held: Vec<Id>,
    /// Whether the event object is retained because it is playing.
    holds_itself: bool,
}

static EVENTS: Mutex<Option<HashMap<Id, Event>>> = Mutex::new(None);

fn events() -> MutexGuard<'static, Option<HashMap<Id, Event>>> {
    EVENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_event<R>(event: Id, action: impl FnOnce(&mut Event) -> R) -> Option<R> {
    events().as_mut().and_then(|table| table.get_mut(&event)).map(action)
}

fn tell_completion(done: Option<DoneBlock>, reason: usize) {
    if let Some(done) = done {
        done_blocks::run(0, move || done.give(&[reason]));
    }
}

/// Takes an event out of the table, tells its handlers, and lets go of all it held.
///
/// Nothing here runs while the table is locked, since a release may come back into it.
pub(super) fn end_event(event: Id, reason: usize) {
    let Some(mut ended) = events().as_mut().and_then(|table| table.remove(&event)) else {
        return;
    };
    super::control::changed();
    for &node in &ended.push_nodes {
        if let Some(queue) = forget_push_queue(node) {
            for done in queue.collect(true) {
                tell_completion(Some(done), 0);
            }
        }
    }
    for layer in &ended.layers {
        if layer.pull_node != 0 {
            handler_blocks::set(layer.pull_node, "renderBlock", 0);
        }
    }
    tell_completion(ended.completion.take(), reason);
    for &held in &ended.held {
        counted::release(held);
    }
    if ended.holds_itself {
        counted::release(event);
    }
}

/// Ends every event of an engine that is stopped or going away.
pub(super) fn end_events_of(engine: Id) {
    for event in events_of(engine) {
        end_event(event, TERMINATED);
    }
}

pub(super) fn events_of(engine: Id) -> Vec<Id> {
    events()
        .as_ref()
        .map(|table| {
            table
                .iter()
                .filter(|(_, event)| event.engine == engine)
                .map(|(&id, _)| id)
                .collect()
        })
        .unwrap_or_default()
}

/// Sets every playing voice's levels and ends the events whose voices are all done.
pub(super) fn refresh() {
    let mut finished = Vec::new();
    let mut surroundings = HashMap::new();
    if let Some(table) = events().as_ref() {
        for (&id, event) in table {
            if event.state != RENDERING_STARTED {
                continue;
            }
            let around = surroundings
                .entry(event.engine)
                .or_insert_with(|| surroundings_of(event.engine));
            for layer in &event.layers {
                set_levels(layer, around);
            }
            if !event.indefinite && event.layers.iter().all(|layer| layer.voice.finished()) {
                finished.push(id);
            }
        }
    }
    for event in finished {
        end_event(event, FINISHED_PLAYING);
    }
}

/// Reports played push buffers and pulls more sound for pull streams.
pub(super) fn serve_streams() {
    let mut pushed = Vec::new();
    let mut pulled = Vec::new();
    if let Some(table) = events().as_ref() {
        for event in table.values() {
            for layer in &event.layers {
                match &layer.feed {
                    Feed::Pushed(queue) => pushed.push(queue.clone()),
                    Feed::Pulled(ring) if event.state == RENDERING_STARTED => {
                        pulled.push((layer.pull_node, ring.clone()));
                    }
                    _ => {}
                }
            }
        }
    }
    // The app's blocks are called here, outside the lock.
    for queue in pushed {
        for done in queue.collect(false) {
            tell_completion(Some(done), 0);
        }
    }
    for (node, ring) in pulled {
        super::pull::fill(node, &ring);
    }
}

/// Adds the voices of an engine's playing events to the sound thread's plan.
pub(super) fn add_to_plan(plan: &mut Plan, engine: Id, room: usize) {
    let guard = events();
    let playing = guard.iter().flat_map(HashMap::values);
    for event in playing.filter(|event| event.engine == engine && event.state == RENDERING_STARTED) {
        plan.voices.extend(event.layers.iter().map(|layer| Played {
            voice: layer.voice.clone(),
            feed: layer.feed.clone(),
            room,
        }));
    }
}

/// Registers `PHASESoundEvent`.
pub(super) fn register() {
    let event = define_class("PHASESoundEvent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        event,
        &[
            (
                "initWithEngine:assetIdentifier:mixerParameters:error:",
                event_init_with_params as usize,
            ),
            ("initWithEngine:assetIdentifier:error:", event_init as usize),
            ("prepareWithCompletion:", event_prepare as usize),
            ("startWithCompletion:", event_start as usize),
            ("startAtTime:completion:", event_start_at_time as usize),
            ("seekToTime:completion:", event_seek as usize),
            ("seekToTime:resumeAtEngineTime:completion:", event_seek_resume as usize),
            ("pause", event_pause as usize),
            ("resume", event_resume as usize),
            ("resumeAtTime:", event_resume_at_time as usize),
            ("stopAndInvalidate", event_stop_invalidate as usize),
            ("renderingState", event_rendering_state as usize),
            ("prepareState", event_prepare_state as usize),
            ("mixers", event_mixers as usize),
            ("metaParameters", event_meta_parameters as usize),
            ("pushStreamNodes", event_push_stream_nodes as usize),
            ("pullStreamNodes", event_pull_stream_nodes as usize),
            ("isIndefinite", event_is_indefinite as usize),
        ],
    );
}

extern "C" fn event_init(this: Id, selector: Sel, engine: Id, asset_identifier: Id, error_out: *mut Id) -> Id {
    event_init_with_params(this, selector, engine, asset_identifier, 0, error_out)
}

/// Stores a dictionary of named objects under one of the event's properties.
fn keep_named(event: Id, property: &'static str, named: &[(String, Id)]) {
    let pairs: Vec<(Id, Id)> = named.iter().map(|(key, value)| (string::make(key), *value)).collect();
    property_set_object(event, property, collections::dictionary_from(&pairs));
}

extern "C" fn event_init_with_params(
    this: Id,
    _: Sel,
    engine: Id,
    asset_identifier: Id,
    mixer_parameters: Id,
    error_out: *mut Id,
) -> Id {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    let registry = engine_registry_of(engine);
    let asset = lookup_registry_asset(registry, asset_identifier);
    if asset == 0 {
        if !error_out.is_null() {
            let failure = extras::error(ERROR_DOMAIN, EVENT_NOT_FOUND, "Sound event asset not found.");
            unsafe { *error_out = counted::autorelease(failure) };
        }
        counted::release(this);
        return 0;
    }
    let mut tree = Tree {
        registry,
        mixer_parameters,
        ..Tree::default()
    };
    tree.walk(property_get(asset, "rootNode").unwrap_or(0) as Id);

    let metas: Vec<(String, Id)> = tree.metas.iter().chain(&tree.shared_metas).cloned().collect();
    keep_named(this, "mixers", &tree.mixers);
    keep_named(this, "metaParameters", &metas);
    keep_named(this, "pushStreamNodes", &tree.push_nodes);
    keep_named(this, "pullStreamNodes", &tree.pull_nodes);

    // Whatever a voice reads later must stay alive until the event ends.
    let mut held: Vec<Id> = tree
        .layers
        .iter()
        .flat_map(|layer| {
            [
                layer.group,
                layer.mixer,
                layer.mixer_definition,
                layer.source,
                layer.listener,
                layer.gain_meta,
                layer.rate_meta,
                layer.pull_node,
            ]
        })
        .chain(metas.iter().map(|&(_, meta)| meta))
        .filter(|&object| object != 0)
        .collect();
    held.sort_unstable();
    held.dedup();
    held.iter().for_each(|&object| counted::keep(object));
    // The dictionaries and the list above now own what the walk made.
    for list in [&tree.mixers, &tree.metas, &tree.push_nodes, &tree.pull_nodes] {
        for &(_, made) in list {
            counted::release(made);
        }
    }
    for (node, queue) in &tree.queues {
        keep_push_queue(*node, queue.clone());
    }

    let event = Event {
        engine,
        state: RENDERING_STOPPED,
        prepared: false,
        indefinite: tree.indefinite,
        layers: tree.layers,
        completion: None,
        push_nodes: tree.queues.iter().map(|&(node, _)| node).collect(),
        held,
        holds_itself: false,
    };
    property_set(this, "prepareState", PREPARE_NOT_STARTED as u64);
    events().get_or_insert_with(HashMap::new).insert(this, event);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| end_event(gone, TERMINATED));
    }
    this
}

extern "C" fn event_prepare(this: Id, _: Sel, completion: usize) {
    let found = with_event(this, |_| ()).is_some();
    let done = DoneBlock::new(completion, &[]);
    if !found {
        tell_completion(done, 0);
        return;
    }
    property_set(this, "prepareState", PREPARE_IN_PROGRESS as u64);
    counted::keep(this);
    done_blocks::run(0, move || {
        property_set(this, "prepareState", PREPARE_PREPARED as u64);
        with_event(this, |event| event.prepared = true);
        if let Some(done) = done {
            done.give(&[PREPARED]);
        }
        counted::release(this);
    });
}

extern "C" fn event_start(this: Id, _: Sel, completion: usize) {
    // Copied now: the caller's block is on its stack.
    let mut done = DoneBlock::new(completion, &[]);
    let started = with_event(this, |event| {
        if event.state != RENDERING_STOPPED {
            return false;
        }
        event.prepared = true;
        event.state = RENDERING_STARTED;
        event.completion = done.take();
        event.holds_itself = true;
        true
    });
    match started {
        // A playing event lives on even when the app lets go of it.
        Some(true) => {
            property_set(this, "prepareState", PREPARE_PREPARED as u64);
            counted::keep(this);
        }
        // Only the first start counts.
        Some(false) => return,
        None => return tell_completion(done, START_FAILED),
    }
    crate::apple::audio::sound::start();
    super::control::changed();
}

extern "C" fn event_start_at_time(this: Id, selector: Sel, _when: Id, completion: usize) {
    event_start(this, selector, completion);
}

extern "C" fn event_seek(this: Id, _: Sel, seconds: f64, completion: usize) {
    let found = with_event(this, |event| {
        for layer in &event.layers {
            if let Feed::Sound { samples, rate, looping } = &layer.feed {
                let total = (samples.len() / 2) as f64;
                let target = seconds.max(0.0) * rate;
                let frame = match *looping && total > 0.0 {
                    true => target % total,
                    false => target.min(total),
                };
                layer.voice.seek(frame);
            }
        }
    });
    let reason = found.map_or(SEEK_FAILED, |()| SEEK_SUCCESSFUL);
    done_blocks::tell_words(completion, [reason, 0, 0], Vec::new());
}

extern "C" fn event_seek_resume(this: Id, selector: Sel, seconds: f64, _engine_time: Id, completion: usize) {
    event_seek(this, selector, seconds, completion);
    event_resume(this, selector);
}

fn change_state(event: Id, from: isize, to: isize) {
    let changed = with_event(event, |record| {
        let applies = record.state == from;
        if applies {
            record.state = to;
        }
        applies
    });
    if changed == Some(true) {
        super::control::changed();
    }
}

extern "C" fn event_pause(this: Id, _: Sel) {
    change_state(this, RENDERING_STARTED, RENDERING_PAUSED);
}

extern "C" fn event_resume(this: Id, _: Sel) {
    change_state(this, RENDERING_PAUSED, RENDERING_STARTED);
}

extern "C" fn event_resume_at_time(this: Id, selector: Sel, _time: Id) {
    event_resume(this, selector);
}

extern "C" fn event_stop_invalidate(this: Id, _: Sel) {
    end_event(this, FINISHED_PLAYING);
}

extern "C" fn event_rendering_state(this: Id, _: Sel) -> isize {
    with_event(this, |event| event.state).unwrap_or(RENDERING_STOPPED)
}

extern "C" fn event_prepare_state(this: Id, _: Sel) -> isize {
    property_get(this, "prepareState").unwrap_or(PREPARE_NOT_STARTED as u64) as isize
}

fn named(event: Id, property: &'static str) -> Id {
    let stored = property_get(event, property).unwrap_or(0) as Id;
    match stored {
        0 => collections::dictionary_from(&[]),
        stored => stored,
    }
}

extern "C" fn event_mixers(this: Id, _: Sel) -> Id {
    named(this, "mixers")
}

extern "C" fn event_meta_parameters(this: Id, _: Sel) -> Id {
    named(this, "metaParameters")
}

extern "C" fn event_push_stream_nodes(this: Id, _: Sel) -> Id {
    named(this, "pushStreamNodes")
}

extern "C" fn event_pull_stream_nodes(this: Id, _: Sel) -> Id {
    named(this, "pullStreamNodes")
}

extern "C" fn event_is_indefinite(this: Id, _: Sel) -> bool {
    with_event(this, |event| event.indefinite) == Some(true)
}
