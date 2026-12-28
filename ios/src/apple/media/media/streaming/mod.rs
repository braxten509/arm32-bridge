//! Playing remote `http://` and `https://` videos: HLS playlists and files read in byte ranges.
//!
//! Used by `super::{video_player, video_watching, video_output, legible_output, audio_mix_player}`,
//! `crate::apple::audio::sound::mix` and `crate::apple::media::video_assets`. Everything is loaded
//! through `crate::apple::media::web`, so the offline rule holds here too.
//!
//! Each item has one `session::Session`: a loader thread fills it and `presenter` shows it.
//!
//! Main parts, in order: sessions of items, what players and items ask, then what the loader tells
//! on the main thread.

mod access_logs;
mod file_loader;
mod fmp4;
mod hls_following;
mod hls_player;
mod hls_playlist;
mod hls_subtitles;
mod http_source;
mod mpeg_ts;
mod presenter;
mod segment_decode;
mod session;
pub mod stream_audio;
mod summary;
mod transfer;
mod transport_security;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use http_source::{fetch_head, HttpError};
use session::{Choice, SeekDone, Session};

use crate::apple::core_data::{collections, foundation, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::media::media::legible_parse::SubtitleCue;
use crate::apple::media::media::{composition_layer, legible_output, video_player};
use crate::apple::media::video_toolbox::requested_pixel_format;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Id};

pub(in crate::apple::media) use http_source::resolve_url;
pub use stream_audio::mix_streaming_audio;
pub(in crate::apple::media) use summary::{asset_summary, load_failure, reload_summary, remote_url_of_asset};

/// Less than this buffered ahead counts as an empty buffer.
const EMPTY_SECONDS: f64 = 0.05;
const STATUS_FAILED: u64 = 2;
const STATUS_READY: u64 = 1;

/// The session of each item that has a remote video.
static SESSIONS: Mutex<Option<HashMap<Id, Arc<Session>>>> = Mutex::new(None);

/// Kept by the item, so the session ends when the item does.
struct Holder {
    item: Id,
    session: Arc<Session>,
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.session.stop();
        stream_audio::remove(self.session.number);
        let mut guard = sessions();
        if let Some(table) = guard.as_mut() {
            if table
                .get(&self.item)
                .is_some_and(|kept| Arc::ptr_eq(kept, &self.session))
            {
                table.remove(&self.item);
                drop(guard);
                access_logs::forget(self.item);
            }
        }
    }
}

static HOLDERS: Kind<Holder> = Kind::new("GameBridgeStreamHolder");

/// How full a remote item's buffer is.
#[derive(Clone, Copy)]
pub(super) struct Buffering {
    pub(super) empty: bool,
    pub(super) likely_to_keep_up: bool,
    pub(super) full: bool,
}

/// Registers the access and error logs and the items' network settings.
pub(super) fn register() {
    HOLDERS.define();
    access_logs::register();
}

/// Starts loading a new item's remote video; `false` for any other item.
pub(super) fn probe(item: Id, asset: Id) -> bool {
    match remote_url_of_asset(asset) {
        Some(url) => {
            session_for(item, &url);
            true
        }
        None => false,
    }
}

/// Shows and plays a remote item on `player`; `false` when the item's video is not remote.
pub(super) fn start(player: Id, item: Id) -> bool {
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let Some(url) = remote_url_of_asset(asset) else {
        return false;
    };
    let session = session_for(item, &url);
    let newly = {
        let mut shared = session.lock();
        let newly = shared.player_key != player || !shared.playing;
        shared.player_key = player;
        shared.player.set(player);
        shared.playing = true;
        newly
    };
    if newly {
        presenter::hold(&session);
    }
    crate::apple::audio::sound::start();
    session.wake();
    presenter::kick(&session);
    video_player::watching::settle(player);
    true
}

/// Stops the clock and sound of what `player` streams.
pub(super) fn pause(player: Id) {
    for session in sessions_of(player) {
        session.lock().playing = false;
        stream_audio::control(session.number, false, 0.0, 0.0);
        presenter::kick(&session);
    }
}

/// Takes the video away from `player`, as when it gets another item.
pub(super) fn detach(player: Id) {
    let sessions = sessions_of(player);
    if !sessions.is_empty() {
        // The old picture must not stay when what comes next shows none.
        let layers = composition_layer::retained_layers_of(player);
        composition_layer::apply_image_to_layers(&layers, 0);
        layers.into_iter().for_each(counted::release);
    }
    for session in sessions {
        presenter::forget_layers(&session);
        let mut shared = session.lock();
        shared.playing = false;
        shared.player_key = 0;
        shared.player.set(0);
        drop(shared);
        stream_audio::control(session.number, false, 0.0, 0.0);
    }
}

/// The player's loudness or mute changed.
pub(super) fn volume_changed(player: Id) {
    sessions_of(player).iter().for_each(presenter::kick);
}

/// A layer was given to `player`, which may need the current picture.
pub(super) fn layer_attached(player: Id) {
    sessions_of(player).iter().for_each(presenter::kick);
}

pub(super) fn is_active_for_player(player: Id) -> bool {
    !sessions_of(player).is_empty()
}

pub(super) fn any_active() -> bool {
    sessions()
        .as_ref()
        .is_some_and(|table| table.values().any(|session| session.lock().player_key != 0))
}

pub(super) fn is_streaming(item: Id) -> bool {
    session_of(item).is_some()
}

/// Goes to `seconds`, kept inside the part that can be jumped to.
pub(super) fn seek(item: Id, seconds: f64) {
    if let Some(session) = session_of(item) {
        jump(&session, seconds);
    }
}

/// The same, telling `done` once the picture at the new place is there.
pub(super) fn seek_then(item: Id, seconds: f64, done: SeekDone) {
    if let Some(session) = session_of(item) {
        let serial = jump(&session, seconds);
        session.wait_for_jump(serial, done);
    }
}

/// How a jump in a video that failed is answered: `None` when it has not failed, `Some(true)`
/// when a file says it is done, `Some(false)` when a playlist never answers.
pub(super) fn seek_after_failure(item: Id) -> Option<bool> {
    let session = session_of(item)?;
    let shared = session.lock();
    shared.failed.then_some(!shared.playlist)
}

fn jump(session: &Arc<Session>, seconds: f64) -> u64 {
    let serial = {
        let mut shared = session.lock();
        let (start, length) = shared.seekable;
        let target = if shared.ready {
            seconds.clamp(start, start + length.max(0.0))
        } else {
            seconds.max(0.0)
        };
        shared.jump_to(target);
        shared.seek_serial
    };
    // The picture from the old place is no longer handed out.
    presenter::drop_picture(session);
    stream_audio::flush(session.number);
    session.wake();
    presenter::kick(session);
    serial
}

/// The game picked another sound (`is_audio`) or subtitle track, or turned it off.
pub(super) fn select(item: Id, is_audio: bool, uri: Option<String>, off: bool) {
    let Some(session) = session_of(item) else {
        return;
    };
    {
        let mut shared = session.lock();
        let choice = Some(Choice { off, uri });
        shared.picks = shared.picks.wrapping_add(1);
        if is_audio {
            shared.audio_choice = choice;
            let position = shared.position;
            shared.jump_to(position);
        } else {
            shared.subtitle_choice = choice;
        }
    }
    session.wake();
    presenter::kick(&session);
}

/// `None` when the item is not remote; `Some(None)` while the length is unknown or endless.
pub(in crate::apple::media) fn duration(item: Id) -> Option<Option<f64>> {
    let session = session_of(item)?;
    let shared = session.lock();
    Some(shared.duration.filter(|_| shared.ready))
}

/// The picture size of a remote item.
pub(in crate::apple::media) fn size(item: Id) -> Option<Size> {
    let session = session_of(item)?;
    let size = session.lock().size;
    Some(size)
}

/// `(start, length)` of the loaded or the seekable part, in seconds.
pub(super) fn ranges(item: Id, seekable: bool) -> Option<Vec<(f64, f64)>> {
    let session = session_of(item)?;
    let shared = session.lock();
    let range = if seekable {
        shared.seekable
    } else {
        (shared.buffered_start, shared.buffered_end - shared.buffered_start)
    };
    Some(if shared.ready && range.1 > 0.0 {
        vec![range]
    } else {
        Vec::new()
    })
}

pub(super) fn buffering(item: Id) -> Option<Buffering> {
    let session = session_of(item)?;
    let shared = session.lock();
    if shared.failed {
        return Some(Buffering {
            // Only a refused or unreadable playlist does not count as an empty buffer.
            empty: !(shared.playlist && shared.refused),
            likely_to_keep_up: false,
            full: false,
        });
    }
    let ahead = shared.buffered_end - shared.position;
    Some(Buffering {
        empty: !shared.complete && ahead <= EMPTY_SECONDS,
        likely_to_keep_up: shared.ready && shared.enough_at(shared.position),
        full: shared.ready && !shared.wants_more() && !shared.complete,
    })
}

/// Whether playing waits for data.
pub(super) fn is_waiting(item: Id) -> bool {
    session_of(item).is_some_and(|session| presenter::is_waiting(&session))
}

/// Whether `output` has not been given the picture that is due; `None` when the item is not remote.
pub(super) fn has_new_picture(output: Id, item: Id) -> Option<bool> {
    let session = session_of(item)?;
    let time = presenter::current_time(&session);
    Some(time.is_some_and(|time| property_get(output, "shownPicture") != Some(time.to_bits())))
}

/// The due picture as a new pixel buffer and its time; `None` when the item is not remote.
pub(super) fn copy_picture(output: Id, item: Id) -> Option<Option<(Id, f64)>> {
    let session = session_of(item)?;
    let settings = property_get(output, "outputSettings").unwrap_or(0) as Id;
    let picture = presenter::copy_current(&session, requested_pixel_format(settings));
    if let Some((_, time)) = picture {
        property_set(output, "shownPicture", time.to_bits());
    }
    Some(picture)
}

/// Whether an address names an HLS playlist, asking the server when the name does not tell.
fn is_playlist_address(url: &str, path: &str) -> bool {
    if path.ends_with(".m3u8") || path.ends_with(".m3u") {
        return true;
    }
    let known = [".mp4", ".mov", ".m4v", ".m4a", ".mp3", ".aac", ".3gp"];
    if known.iter().any(|extension| path.ends_with(extension)) {
        return false;
    }
    fetch_head(url).is_ok_and(|answer| {
        answer.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("Content-Type") && value.to_ascii_lowercase().contains("mpegurl")
        })
    })
}

fn sessions() -> MutexGuard<'static, Option<HashMap<Id, Arc<Session>>>> {
    SESSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn session_of(item: Id) -> Option<Arc<Session>> {
    sessions().as_ref()?.get(&item).cloned()
}

fn sessions_of(player: Id) -> Vec<Arc<Session>> {
    if player == 0 {
        return Vec::new();
    }
    sessions().as_ref().map_or_else(Vec::new, |table| {
        table
            .values()
            .filter(|session| session.lock().player_key == player)
            .cloned()
            .collect()
    })
}

/// The item's session, started with its loader thread when there is none yet.
fn session_for(item: Id, url: &str) -> Arc<Session> {
    if let Some(session) = session_of(item).filter(|session| session.url == url) {
        return session;
    }
    let session = Session::new(url, item, access_logs::preferences_of(item));
    sessions()
        .get_or_insert_with(HashMap::new)
        .insert(item, Arc::clone(&session));
    let holder = HOLDERS.make(Holder {
        item,
        session: Arc::clone(&session),
    });
    property_set_held(item, "streamHolder", holder);
    let loading = Arc::clone(&session);
    let spawned = std::thread::Builder::new()
        .name("ios-remote-video".into())
        .spawn(move || {
            let path = loading.url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
            let playlist = is_playlist_address(&loading.url, &path);
            loading.lock().playlist = playlist;
            if playlist {
                hls_player::run(loading);
            } else {
                file_loader::run(loading);
            }
        });
    if let Err(error) = spawned {
        crate::log!("remote video: no loader thread: {error}");
    }
    session
}

// ----- What the loader tells, on the main thread -----

/// The length and size are known: the item is ready to play.
fn item_ready(session: &Arc<Session>, item: Id) {
    video_player::set_status(item, None);
    presenter::kick(session);
}

/// More is buffered, or the seekable part moved.
fn progressed(session: &Arc<Session>, item: Id) {
    let player = session.lock().player.load_retained();
    video_player::watching::buffering_changed(item, player);
    counted::release(player);
    presenter::kick(session);
}

fn cues_changed(session: &Arc<Session>, item: Id) {
    let cues: Vec<SubtitleCue> = {
        let mut shared = session.lock();
        shared.cues_posted = false;
        shared.cues.clone()
    };
    legible_output::set_streaming_cues(item, cues);
}

/// The video cannot go on: the item fails with the network's or AVFoundation's error.
fn item_failed(session: &Arc<Session>, item: Id, error: &HttpError) {
    let old = property_get(item, "loadStatus").unwrap_or(0);
    let created = extras::error(error.domain, error.code, &error.message);
    property_set_held(item, "loadError", created);
    property_set(item, "loadStatus", STATUS_FAILED);
    super::metrics_events::publish_error(item, created);
    if old != STATUS_FAILED {
        video_player::watching::tell_status(item, old as isize);
    }
    let player = session.lock().player.load_retained();
    let was_playing = old == STATUS_READY && player != 0 && video_player::rate_of(player) != 0.0;
    stream_audio::control(session.number, false, 0.0, 0.0);
    if was_playing {
        let key = string::make("AVPlayerItemFailedToPlayToEndTimeErrorKey");
        let info = collections::dictionary_from(&[(key, created)]);
        foundation::post("AVPlayerItemFailedToPlayToEndTimeNotification", item, info);
        counted::release(info);
        counted::release(key);
    }
    let playlist = session.lock().playlist;
    if player != 0 {
        video_player::watching::settle(player);
        // A file that never loaded leaves the player waiting for it, as on an iPhone.
        if playlist || old == STATUS_READY {
            runtime::send(player, "pause", &[]);
        }
        counted::release(player);
    }
    // A jump asked for before the failure: a file says it is done, a playlist stays silent.
    if let Some(done) = session.reached(u64::MAX) {
        if !playlist {
            done(true);
        }
    }
}
