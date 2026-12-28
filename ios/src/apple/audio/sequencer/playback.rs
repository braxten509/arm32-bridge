//! Plays `AVAudioSequencer`s: a thread reads tracks ahead and gives each note its frame.
//!
//! The sound thread only renders and counts frames; app callbacks and virtual MIDI destinations
//! are served from the sequencer thread when their frame comes. Used by `super` (transport calls
//! and `advance_and_mix`). Uses `super::{music_events, music_track, sampler, synth}`,
//! `crate::apple::audio::{core_midi, engine}`, and `crate::apple::shared`.
//!
//! Main parts, in order: the sound thread's turn, position and flushing, the sequencer thread,
//! scheduling one sequencer's window, loops, and delivering what is due.

use std::sync::OnceLock;
use std::thread::Thread;

use super::music_events::EventPayload;
use super::music_track::{beats_for_seconds, seconds_for_beats, tempo_points, tracks_lock};
use super::synth::{self, Action};
use super::{midi_player, sampler, sequencers, SequencerState};
use crate::apple::audio::core_midi;
use crate::apple::audio::engine::graph::{with_graph, Kind};
use crate::apple::core_data::data;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::{counted, handler_blocks};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{now_nanos, BlockHeader};

/// The frames read ahead of the sound, and the lead given to a start.
const AHEAD: u64 = 2048;
const LEAD: u64 = 1024;

static THREAD: OnceLock<Thread> = OnceLock::new();

/// Something for the sequencer thread to do when its frame comes.
pub(in crate::apple::audio) enum Due {
    User { track: Id, bytes: Vec<u8>, beat: f64 },
    Midi { endpoint: u32, bytes: Vec<u8> },
}

/// Renders the samplers no engine renders and moves the clock, once a turn of the sound thread.
pub fn advance_and_mix(output: &mut [f32], frames: usize, rate: f64) {
    if rate <= 0.0 || frames == 0 {
        return;
    }
    sampler::mix_free_units(output, rate);
    midi_player::mix(output, frames, rate);
    synth::advance_clock(frames, rate);
    if let Some(thread) = THREAD.get() {
        thread.unpark();
    }
}

/// Where a sequencer is now, in beats.
pub(super) fn position(state: &SequencerState) -> f64 {
    if !state.playing {
        return state.position_beats;
    }
    let points = tempo_points(state.tempo_track);
    let played = synth::clock().saturating_sub(state.anchor_frame) as f64 / synth::output_rate();
    let seconds = state.anchor_seconds + played * f64::from(state.rate.max(0.0));
    beats_for_seconds(&points, seconds)
}

/// Makes playing go on from `beats`, as at a start, a jump or a new rate.
pub(super) fn anchor(state: &mut SequencerState, beats: f64) {
    let points = tempo_points(state.tempo_track);
    state.position_beats = beats;
    state.anchor_frame = synth::clock() + LEAD;
    state.anchor_seconds = seconds_for_beats(&points, beats);
    state.anchor_host_ns = now_nanos();
    state.scheduled_beats = beats;
}

/// Takes back what was scheduled ahead. Returns what still has to be sent: the note ends that
/// virtual destinations are owed. Send it with `deliver` once no lock is held.
pub(super) fn flush(sequencer: Id, state: &mut SequencerState) -> Vec<Due> {
    for unit in state.sounded.drain(..) {
        sampler::unit_for_scheduled(unit).send(sequencer, 0, Action::Cancel);
    }
    std::mem::take(&mut state.due)
        .into_iter()
        .filter(|(_, due)| matches!(due, Due::Midi { bytes, .. } if bytes.first().is_some_and(|&status| status & 0xF0 == 0x80)))
        .map(|(_, due)| due)
        .collect()
}

pub(super) fn wake() {
    THREAD
        .get_or_init(|| {
            std::thread::Builder::new()
                .name("ios-sequencer".into())
                .spawn(run)
                .expect("sequencer thread")
                .thread()
                .clone()
        })
        .unpark();
}

fn run() {
    loop {
        let mark = counted::pool_mark();
        turn();
        counted::pool_drain(mark);
        std::thread::park();
    }
}

fn turn() {
    let mut due = Vec::new();
    if let Some(table) = sequencers().as_mut() {
        for (&sequencer, state) in table.iter_mut() {
            if !state.playing {
                continue;
            }
            schedule(sequencer, state);
            let now = synth::clock();
            let (ready, later): (Vec<_>, Vec<_>) = std::mem::take(&mut state.due)
                .into_iter()
                .partition(|&(frame, _)| frame <= now);
            state.due = later;
            due.extend(ready.into_iter().map(|(_, item)| (sequencer, item)));
        }
    }
    // App code runs here, outside every lock.
    for (sequencer, item) in due {
        deliver(sequencer, item);
    }
    midi_player::deliver();
}

/// Where a track's events go.
#[derive(Clone, Copy)]
enum Destination {
    Unit(Id),
    Endpoint(u32),
    /// An engine that is not running hears nothing.
    Nowhere,
}

/// The first instrument of an engine, which plays the tracks that name no destination.
fn engine_instrument(engine: Id) -> Id {
    with_graph(|graph| {
        let nodes = &graph.engines.get(&engine)?.nodes;
        nodes.iter().copied().find(|node| {
            graph
                .nodes
                .get(node)
                .is_some_and(|node| matches!(node.kind, Kind::Instrument(_)))
        })
    })
    .unwrap_or(0)
}

fn destination_of(track: Id, endpoint: u32, engine: Id, running: bool) -> Destination {
    if endpoint != 0 {
        return Destination::Endpoint(endpoint);
    }
    let unit = property_get(track, "destinationAudioUnit").unwrap_or(0) as Id;
    if !running {
        Destination::Nowhere
    } else if unit != 0 {
        Destination::Unit(unit)
    } else {
        Destination::Unit(engine_instrument(engine))
    }
}

/// One event at its place on the unrolled timeline.
struct Placed {
    beat: f64,
    payload: EventPayload,
}

/// How a track repeats a part of itself.
struct Loop {
    start: f64,
    length: f64,
    /// `None` repeats for ever.
    times: Option<u64>,
}

/// The events of a track that fall in the window from `from` to `to`, loops unrolled.
fn events_between(events: &[(f64, EventPayload)], repeat: Option<Loop>, from: f64, to: f64) -> Vec<Placed> {
    let mut found = Vec::new();
    let mut add = |beat: f64, payload: &EventPayload| {
        if beat >= from && beat < to {
            found.push(Placed {
                beat,
                payload: payload.clone(),
            });
        }
    };
    let Some(repeat) = repeat else {
        events.iter().for_each(|(beat, payload)| add(*beat, payload));
        return found;
    };
    let end = repeat.start + repeat.length;
    for (beat, payload) in events {
        if *beat < repeat.start {
            add(*beat, payload);
        } else if *beat < end {
            let mut round = ((from - beat) / repeat.length).floor().max(0.0) as u64;
            loop {
                let placed = beat + round as f64 * repeat.length;
                if placed >= to || repeat.times.is_some_and(|times| round >= times) {
                    break;
                }
                add(placed, payload);
                round += 1;
            }
        } else if let Some(times) = repeat.times {
            add(beat + (times - 1) as f64 * repeat.length, payload);
        }
    }
    found
}

/// Reads every track of a sequencer up to a little past the sound.
fn schedule(sequencer: Id, state: &mut SequencerState) {
    let out_rate = synth::output_rate();
    let speed = f64::from(state.rate.max(0.0));
    let points = tempo_points(state.tempo_track);
    let ahead = (synth::clock() + AHEAD).saturating_sub(state.anchor_frame) as f64 / out_rate;
    let from = state.scheduled_beats;
    let to = beats_for_seconds(&points, state.anchor_seconds + ahead * speed);
    if speed <= 0.0 || to <= from {
        return;
    }
    state.scheduled_beats = to;
    state.position_beats = position(state);
    let (anchor_frame, anchor_seconds) = (state.anchor_frame, state.anchor_seconds);
    let frame_of = |beat: f64| {
        let seconds = (seconds_for_beats(&points, beat) - anchor_seconds) / speed;
        anchor_frame + (seconds.max(0.0) * out_rate) as u64
    };
    let running = state.engine == 0 || with_graph(|graph| graph.is_making(state.engine, false));

    let any_solo = {
        let guard = tracks_lock();
        let table = guard.as_ref();
        state.tracks.iter().any(|track| {
            table
                .and_then(|table| table.get(track))
                .is_some_and(|track| track.soloed)
        })
    };
    for &track_id in &state.tracks {
        let (placed, offset, endpoint) = {
            let guard = tracks_lock();
            let Some(track) = guard.as_ref().and_then(|table| table.get(&track_id)) else {
                continue;
            };
            if track.muted || (any_solo && !track.soloed) {
                continue;
            }
            let events: Vec<(f64, EventPayload)> = track
                .events
                .iter()
                .map(|entry| (entry.beat, entry.payload.clone()))
                .collect();
            let range = track.loop_range;
            let repeat = (track.looping_enabled && range.length > 0.0 && range.length.is_finite()).then(|| Loop {
                start: range.start,
                length: range.length,
                times: u64::try_from(track.number_of_loops).ok().filter(|&times| times > 0),
            });
            let offset = track.offset_time;
            let placed = events_between(&events, repeat, from - offset, to - offset);
            (placed, offset, track.destination_midi_endpoint)
        };
        let destination = destination_of(track_id, endpoint, state.engine, running);
        for event in placed {
            let beat = event.beat + offset;
            let frame = frame_of(beat);
            if let EventPayload::User { bytes } = &event.payload {
                let due = Due::User {
                    track: track_id,
                    bytes: bytes.clone(),
                    beat,
                };
                state.due.push((frame, due));
                continue;
            }
            for (message, lasting) in messages_of(&event.payload) {
                let at = match lasting {
                    Some(beats) => frame_of(beat + beats).max(frame + 1),
                    None => frame,
                };
                match destination {
                    Destination::Unit(unit) => {
                        if !state.sounded.contains(&unit) {
                            state.sounded.push(unit);
                        }
                        if let [status, rest @ ..] = message.as_slice() {
                            let data_one = rest.first().copied().unwrap_or(0);
                            let data_two = rest.get(1).copied().unwrap_or(0);
                            let target = sampler::unit_for_scheduled(unit);
                            sampler::send_midi(&target, sequencer, at, *status, data_one, data_two);
                        }
                    }
                    Destination::Endpoint(endpoint) => {
                        state.due.push((
                            at,
                            Due::Midi {
                                endpoint,
                                bytes: message,
                            },
                        ));
                    }
                    Destination::Nowhere => {}
                }
            }
        }
    }
}

/// The MIDI messages of an event, each at once or some beats later.
fn messages_of(payload: &EventPayload) -> Vec<(Vec<u8>, Option<f64>)> {
    let byte = |value: u32| (value & 0x7F) as u8;
    let status = |kind: u8, channel: u32| kind | (channel & 0x0F) as u8;
    let note = |channel: u32, key: u8, velocity: u8, duration: f64| {
        vec![
            (vec![status(0x90, channel), key, velocity], None),
            (vec![status(0x80, channel), key, 0], Some(duration.max(0.0))),
        ]
    };
    match payload {
        EventPayload::MidiNote {
            channel,
            key,
            velocity,
            duration,
        } => note(*channel, byte(*key), byte(*velocity), *duration),
        EventPayload::ExtendedNote {
            midi_note,
            velocity,
            group_id,
            duration,
            ..
        } => {
            let key = midi_note.round().clamp(0.0, 127.0) as u8;
            let velocity = velocity.round().clamp(0.0, 127.0) as u8;
            note(u32::from(*group_id as u8), key, velocity, *duration)
        }
        EventPayload::ControlChange {
            channel,
            message_type,
            value,
        } => {
            let message = vec![status(0xB0, *channel), byte(*message_type as u32), byte(*value)];
            vec![(message, None)]
        }
        EventPayload::PolyPressure { channel, key, pressure } => {
            vec![(vec![status(0xA0, *channel), byte(*key), byte(*pressure)], None)]
        }
        EventPayload::ProgramChange {
            channel,
            program_number,
        } => vec![(vec![status(0xC0, *channel), byte(*program_number)], None)],
        EventPayload::ChannelPressure { channel, pressure } => {
            vec![(vec![status(0xD0, *channel), byte(*pressure)], None)]
        }
        EventPayload::PitchBend { channel, value } => {
            let value = *value;
            vec![(vec![status(0xE0, *channel), byte(value), byte(value >> 7)], None)]
        }
        EventPayload::Sysex { bytes } => {
            let mut message = vec![0xF0];
            message.extend_from_slice(bytes);
            vec![(message, None)]
        }
        _ => Vec::new(),
    }
}

/// Sends a due message, or calls the sequencer's user callback.
pub(super) fn deliver(sequencer: Id, due: Due) {
    match due {
        Due::Midi { endpoint, bytes } => core_midi::send_to_destination(endpoint, bytes),
        Due::User { track, bytes, beat } => {
            let block = handler_blocks::copy_for_call(sequencer, "userCallback");
            if block == 0 {
                return;
            }
            let payload = data::make(&bytes);
            // SAFETY: the stored block has `AVAudioSequencerUserCallback`'s signature.
            unsafe {
                let invoke = (*(block as *const BlockHeader)).invoke;
                let call: extern "C" fn(usize, Id, Id, f64) = std::mem::transmute(invoke);
                call(block, track, payload, beat);
            }
            counted::release(payload);
            handler_blocks::release(block);
        }
    }
}
