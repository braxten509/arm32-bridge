//! Showing a remote video: the item's clock, stalls, and unpacking pictures and sound as needed.
//!
//! Used by `super` (which asks for a turn) on the main thread only. Uses `super::{session,
//! stream_audio, transfer, access_logs}`, `super::super::{composition_layer, video_player}`,
//! `video_toolbox` and `audio_queue::Decoder`.
//!
//! Only a few pictures are ever unpacked ahead of the one shown.
//!
//! Main parts, in order: `Screen`, `kick` and one turn, the clock and stalls, pictures, sound,
//! layers, and the picture for video outputs.

use std::collections::VecDeque;
use std::sync::{Arc, MutexGuard};

use super::session::Session;
use super::{access_logs, stream_audio, transfer};
use crate::apple::audio::audio_file::Asbd;
use crate::apple::audio::audio_queue::Decoder;
use crate::apple::core_data::run_loop;
use crate::apple::media::media::{composition_layer, video_player};
use crate::apple::media::video_toolbox::decoder::{CodecConfig, VideoDecoder};
use crate::apple::media::video_toolbox::yuv::{pixel_buffer_from_frame, DecodedFrame};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach;

/// Seconds between two turns while playing.
const TURN_SECONDS: f64 = 1.0 / 60.0;
/// Unpacked pictures kept ahead of the one shown.
const PICTURES_AHEAD: usize = 3;
/// The most packed pictures unpacked in one turn, when catching up after a jump.
const PICTURES_PER_TURN: usize = 60;
/// Sound is unpacked until this many seconds wait in the ring.
const SOUND_AHEAD: f64 = 1.0;
/// Playing stalls when less than this is left.
const STALL_SECONDS: f64 = 0.05;
/// The clock follows the sound once they are this far apart.
const DRIFT_SECONDS: f64 = 0.2;

/// What has been unpacked and what was last shown.
#[derive(Default)]
pub(super) struct Screen {
    /// A turn is already on its way.
    scheduled: bool,
    /// The jump the unpacked data belongs to.
    serial: u64,
    /// Waiting for data; the clock stands.
    pub(super) waiting: bool,
    /// Some picture or sound has played since the last jump.
    started: bool,
    decoder: Option<(Arc<CodecConfig>, VideoDecoder)>,
    /// Unpacked pictures not yet due, earliest first.
    ahead: VecDeque<(f64, DecodedFrame)>,
    current: Option<(f64, Arc<DecodedFrame>)>,
    sound: Option<(Arc<(Asbd, Vec<u8>)>, Decoder)>,
    /// Where the sound head was last turn, to see whether the mixer is taking any.
    heard: f64,
    /// The `CGImage` on the layers (0: none yet) and the time of its picture.
    image: Id,
    image_time: f64,
    layers: Vec<Id>,
}

impl Drop for Screen {
    fn drop(&mut self) {
        counted::release(self.image);
    }
}

/// What a turn needs to know about the item and player.
struct Turn {
    item: Id,
    player: Id,
    /// The player's rate; 0 when paused or with no player.
    rate: f32,
    now: f64,
}

/// Asks for a turn soon, unless one is already coming.
pub(super) fn kick(session: &Arc<Session>) {
    schedule(session, &mut lock(session), 0.0);
}

/// Holds the clock until enough is buffered, as when playing begins.
pub(super) fn hold(session: &Session) {
    lock(session).waiting = true;
}

/// Whether the clock stands for lack of data.
pub(super) fn is_waiting(session: &Session) -> bool {
    lock(session).waiting
}

/// The time of the newest picture that is due.
pub(super) fn current_time(session: &Session) -> Option<f64> {
    lock(session).current.as_ref().map(|(time, _)| *time)
}

/// The picture to show now as a new pixel buffer in `format`, with its time.
pub(super) fn copy_current(session: &Session, format: u32) -> Option<(Id, f64)> {
    let (time, frame) = lock(session)
        .current
        .as_ref()
        .map(|(time, frame)| (*time, Arc::clone(frame)))?;
    Some((pixel_buffer_from_frame(&frame, format)?, time))
}

/// Stops handing out the picture shown, as at a jump.
pub(super) fn drop_picture(session: &Session) {
    lock(session).current = None;
}

/// The layers no longer show this video; a later turn gives them the picture again.
pub(super) fn forget_layers(session: &Session) {
    lock(session).layers.clear();
}

fn lock(session: &Session) -> MutexGuard<'_, Screen> {
    session.screen.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn schedule(session: &Arc<Session>, screen: &mut Screen, delay: f64) {
    if screen.scheduled || session.stopped() {
        return;
    }
    screen.scheduled = true;
    let session = Arc::clone(session);
    let work = Box::new(move || turn(&session));
    if delay > 0.0 {
        run_loop::post_after(delay, work);
    } else {
        run_loop::post(run_loop::Work::Native(work));
    }
}

fn turn(session: &Arc<Session>) {
    lock(session).scheduled = false;
    if session.stopped() {
        return;
    }
    let (item, player, failed, ready) = {
        let shared = session.lock();
        (
            shared.item.load_retained(),
            shared.player.load_retained(),
            shared.failed,
            shared.ready,
        )
    };
    let again = if item != 0 && ready && !failed {
        step(session, item, player)
    } else {
        // Without a living item there is nothing to show; a later kick starts again.
        stream_audio::control(session.number, false, 0.0, 0.0);
        false
    };
    counted::release(item);
    counted::release(player);
    if again {
        schedule(session, &mut lock(session), TURN_SECONDS);
    }
}

/// One turn; `true` when another should follow by itself.
fn step(session: &Arc<Session>, item: Id, player: Id) -> bool {
    let preferences = access_logs::preferences_of(item);
    let rate = if player == 0 {
        0.0
    } else {
        video_player::rate_of(player).max(0.0)
    };
    let (serial, target) = {
        let mut shared = session.lock();
        shared.preferences = preferences;
        shared.playing = rate > 0.0;
        (shared.seek_serial, shared.seek_target)
    };
    let mut screen = lock(session);
    if screen.serial != serial {
        forget_unpacked(session, &mut screen, serial);
        video_player::set_clock(item, target, f64::from(rate));
    }
    let mut now = video_player::item_time_at_host(item, mach::now_nanos())
        .seconds()
        .max(0.0);
    let (buffered_start, buffered_end, complete, duration) = {
        let shared = session.lock();
        (
            shared.buffered_start,
            shared.buffered_end,
            shared.complete,
            shared.duration,
        )
    };
    // A live window moved past the picture: go on where the data is.
    if duration.is_none() && buffered_end > buffered_start && now < buffered_start - 0.5 {
        now = buffered_start;
        video_player::set_clock(item, now, f64::from(rate));
    }
    let mut turn = Turn {
        item,
        player,
        rate,
        now,
    };
    let changed = judge_stall(session, &mut screen, &mut turn, buffered_end, complete);
    unpack_pictures(session, &mut screen, turn.now);
    unpack_sound(session, &mut screen, turn.now);
    let playing = turn.rate > 0.0 && !screen.waiting;
    follow_sound(session, &mut screen, &turn, playing);
    let gain = gain_of(session, turn.player);
    stream_audio::control(session.number, playing, turn.rate, gain);
    session.lock().position = turn.now;
    session.wake();
    let finished = turn.rate > 0.0 && complete && duration.is_some_and(|duration| turn.now >= duration - 0.01);
    let waiting = screen.waiting;
    let shown = screen.current.is_some();
    let exhausted = screen.ahead.is_empty() && session.lock().video.is_empty();
    // The place jumped to is reached with its picture, or with data when there are none.
    let reached = {
        let shared = session.lock();
        let past = shared.complete || shared.buffered_end > shared.seek_target + STALL_SECONDS;
        (screen.serial == shared.seek_serial && (shown || exhausted && past)).then_some(screen.serial)
    };
    drop(screen);
    show_on_layers(session, player, item);
    if let Some(done) = reached.and_then(|serial| session.reached(serial)) {
        done(true);
    }
    if changed {
        video_player::watching::buffering_changed(item, player);
    }
    if let (true, Some(duration)) = (finished, duration) {
        video_player::finish_composition_playback(player, item, duration);
        return false;
    }
    // Paused: go on only until the picture at this place is there.
    turn.rate > 0.0 && !(waiting && buffered_end <= turn.now) || !shown && !exhausted
}

/// Stops the clock when data runs out and starts it when enough is there; `true` on a change.
fn judge_stall(session: &Arc<Session>, screen: &mut Screen, turn: &mut Turn, end: f64, complete: bool) -> bool {
    let enough = session.lock().enough_at(turn.now);
    if screen.waiting {
        if !enough {
            video_player::set_clock(turn.item, turn.now, 0.0);
            return false;
        }
        screen.waiting = false;
        video_player::set_clock(turn.item, turn.now, f64::from(turn.rate));
        return true;
    }
    if turn.rate <= 0.0 {
        return false;
    }
    if complete || end - turn.now > STALL_SECONDS {
        screen.started = true;
        return false;
    }
    screen.waiting = true;
    turn.now = turn.now.min(end);
    video_player::set_clock(turn.item, turn.now, 0.0);
    if screen.started {
        screen.started = false;
        session.lock().metrics.stalls += 1;
        access_logs::post_stalled(turn.item);
        transfer::log_access(session);
    }
    true
}

fn forget_unpacked(session: &Arc<Session>, screen: &mut Screen, serial: u64) {
    screen.serial = serial;
    screen.waiting = true;
    screen.started = false;
    screen.ahead.clear();
    screen.current = None;
    screen.sound = None;
    screen.heard = 0.0;
    screen.image_time = f64::NEG_INFINITY;
    if let Some((_, decoder)) = &mut screen.decoder {
        if decoder.reset().is_err() {
            screen.decoder = None;
        }
    }
    stream_audio::flush(session.number);
}

/// Unpacks just enough pictures for `now`, keeping the newest due one.
fn unpack_pictures(session: &Arc<Session>, screen: &mut Screen, now: f64) {
    let floor = session.lock().seek_target;
    let mut budget = PICTURES_PER_TURN;
    loop {
        while screen.ahead.front().is_some_and(|(time, _)| *time <= now + 0.005) {
            if let Some((time, frame)) = screen.ahead.pop_front() {
                // Pictures before the place jumped to are unpacked only to reach it.
                if time >= floor - 0.1 {
                    screen.current = Some((time, Arc::new(frame)));
                }
            }
        }
        if screen.ahead.len() >= PICTURES_AHEAD || budget == 0 {
            break;
        }
        let Some(unit) = session.lock().pop_video() else {
            break;
        };
        budget -= 1;
        let fits = screen
            .decoder
            .as_ref()
            .is_some_and(|(config, _)| same_codec(config, &unit.config));
        if !fits {
            screen.decoder = VideoDecoder::new((*unit.config).clone())
                .map_err(|error| crate::log!("remote video: no picture decoder: {error}"))
                .ok()
                .map(|decoder| (Arc::clone(&unit.config), decoder));
        }
        let Some((_, decoder)) = &mut screen.decoder else {
            continue;
        };
        let frames = decoder
            .decode_packet(&unit.data, (unit.time * 1e6).round() as i64)
            .unwrap_or_default();
        for frame in frames {
            let time = frame.presentation_time_us as f64 * 1e-6;
            let place = screen.ahead.partition_point(|(other, _)| *other <= time);
            screen.ahead.insert(place, (time, frame));
        }
    }
    // With nothing to show yet, the first picture at this place stands in until it is due.
    if screen.current.is_none() {
        if let Some(place) = screen.ahead.iter().position(|(time, _)| *time >= floor - 0.1) {
            screen.current = screen.ahead.remove(place).map(|(time, frame)| (time, Arc::new(frame)));
        }
    }
}

fn same_codec(first: &Arc<CodecConfig>, second: &Arc<CodecConfig>) -> bool {
    Arc::ptr_eq(first, second)
        || first.codec == second.codec
            && first.width == second.width
            && first.height == second.height
            && first.nal_length_size == second.nal_length_size
            && first.parameter_sets == second.parameter_sets
}

/// Unpacks sound until about a second waits for the mixer.
fn unpack_sound(session: &Arc<Session>, screen: &mut Screen, now: f64) {
    let mut unpacked = Vec::new();
    while stream_audio::waiting_seconds(session.number) < SOUND_AHEAD {
        let Some(unit) = session.lock().pop_audio() else {
            return;
        };
        // Sound that is already past is not worth unpacking.
        if unit.time + STALL_SECONDS < now {
            continue;
        }
        let fits = screen
            .sound
            .as_ref()
            .is_some_and(|(format, _)| Arc::ptr_eq(format, &unit.format) || **format == *unit.format);
        if !fits {
            screen.sound = Decoder::new(&unit.format.0, &unit.format.1)
                .map_err(|error| crate::log!("remote video: no sound decoder: {error}"))
                .ok()
                .map(|decoder| (Arc::clone(&unit.format), decoder));
        }
        let Some((format, decoder)) = &mut screen.sound else {
            continue;
        };
        let format = format.0;
        let channels = format.channels.max(1) as usize;
        unpacked.clear();
        decoder.decode(&unit.data, format.frames_per_packet.max(1), &mut unpacked);
        let stereo: Vec<f32> = unpacked
            .chunks_exact(channels)
            .flat_map(|frame| [frame[0], frame[1.min(channels - 1)]])
            .collect();
        stream_audio::push(session.number, format.rate, unit.time, &stereo);
    }
}

/// The sound is the clock: the picture time is moved when the two drift apart.
fn follow_sound(session: &Arc<Session>, screen: &mut Screen, turn: &Turn, playing: bool) {
    let Some(head) = stream_audio::head_seconds(session.number).filter(|_| playing) else {
        return;
    };
    // With no device taking sound the head stands still and must not hold the clock.
    if head > screen.heard && (head - turn.now).abs() > DRIFT_SECONDS {
        video_player::set_clock(turn.item, head, f64::from(turn.rate));
    }
    screen.heard = head;
}

/// The loudness the player and the item's sound selection ask for.
fn gain_of(session: &Arc<Session>, player: Id) -> f32 {
    let off = session.lock().audio_choice.as_ref().is_some_and(|choice| choice.off);
    if player == 0 || off || property_get(player, "muted").unwrap_or(0) != 0 {
        return 0.0;
    }
    property_get(player, "volume").map_or(1.0, |bits| f32::from_bits(bits as u32))
}

/// Puts the current picture on the player's layers when it or the layers changed.
fn show_on_layers(session: &Arc<Session>, player: Id, item: Id) {
    // A player that was given something else keeps that one's picture.
    if player == 0 || property_get(player, "item") != Some(item as u64) {
        return;
    }
    if composition_layer::item_suppresses_rendering(item) {
        return;
    }
    let layers = composition_layer::retained_layers_of(player);
    let (fresh, moved) = {
        let mut screen = lock(session);
        let fresh = match &screen.current {
            Some((time, frame)) if !layers.is_empty() && *time != screen.image_time => Some((*time, Arc::clone(frame))),
            _ => None,
        };
        let moved = screen.layers != layers;
        screen.layers.clone_from(&layers);
        (fresh, moved)
    };
    let drawn = fresh.map(|(time, frame)| (time, composition_layer::image_from_decoded_frame(&frame)));
    // Messages are sent with the lock let go.
    let image = {
        let mut screen = lock(session);
        match drawn {
            Some((time, image)) if image != 0 => {
                counted::release(screen.image);
                screen.image = image;
                screen.image_time = time;
                Some(counted::retain(image))
            }
            _ => (moved && screen.image != 0).then(|| counted::retain(screen.image)),
        }
    };
    if let Some(image) = image {
        composition_layer::apply_image_to_layers(&layers, image);
        counted::release(image);
    }
    for layer in layers {
        counted::release(layer);
    }
}
