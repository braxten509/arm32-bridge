//! What a remote `AVURLAsset` tells about itself: length, size, tracks and playlist.
//!
//! Used by `crate::apple::media::video_assets` (asset properties, variants, media selection). Uses
//! `super::{hls_playlist, http_source}` and `video_assets::file_tracks`.
//!
//! As on a phone, asking for a property that is not loaded yet waits for the network; loading the
//! values first does that on another thread.
//!
//! Main parts, in order: `Summary` and the caches, the questions about an asset, then reading a
//! playlist or a file.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::hls_playlist::{parse_playlist, ParsedPlaylist};
use super::http_source::{fetch_get, HttpError, ProgressiveHttpCache, MOST_TEXT_BYTES};
use super::segment_decode::UNREADABLE_ERROR;
use super::transport_security::TransportSecurity;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Size;
use crate::apple::media::video_assets::{file_tracks, TrackInfo};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// A remote asset's properties.
pub(in crate::apple::media) struct Summary {
    /// Seconds; `None` for a live stream or a length that cannot be told in advance.
    pub(in crate::apple::media) duration: Option<f64>,
    pub(in crate::apple::media) size: Size,
    /// Empty for HLS, as on a phone.
    pub(in crate::apple::media) tracks: Vec<TrackInfo>,
    /// Address after redirects and text of an HLS playlist.
    pub(in crate::apple::media) playlist: Option<(String, String)>,
}

/// What loading an address last gave.
type Loaded = Result<Arc<Summary>, (&'static str, isize, String)>;

static SUMMARIES: Mutex<Option<HashMap<String, Loaded>>> = Mutex::new(None);

/// The `http://` or `https://` address of `asset`, if it has one.
pub(in crate::apple::media) fn remote_url_of_asset(asset: Id) -> Option<String> {
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    if url == 0 || !runtime::responds(url, "absoluteString") {
        return None;
    }
    let text = string::get(runtime::send(url, "absoluteString", &[]));
    let scheme = text.split_once("://")?.0;
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")).then_some(text)
}

/// The summary of a remote asset, loading it now if nobody did yet; `None` when that fails.
pub(in crate::apple::media) fn asset_summary(asset: Id) -> Option<Arc<Summary>> {
    let url = remote_url_of_asset(asset)?;
    if let Some(known) = cached(&url) {
        return known.ok();
    }
    load(&url).ok()
}

/// Loads again after a failure, as a fresh request for the asset's values does.
pub(in crate::apple::media) fn reload_summary(asset: Id) {
    if let Some(url) = remote_url_of_asset(asset) {
        if !matches!(cached(&url), Some(Ok(_))) {
            let _ = load(&url);
        }
    }
}

/// Why the last load of a remote asset failed, as `(domain, code, message)`.
pub(in crate::apple::media) fn load_failure(asset: Id) -> Option<(&'static str, isize, String)> {
    cached(&remote_url_of_asset(asset)?)?.err()
}

fn cached(url: &str) -> Option<Loaded> {
    let guard = SUMMARIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = guard.as_ref()?.get(url)?;
    Some(match known {
        Ok(summary) => Ok(Arc::clone(summary)),
        Err(failure) => Err(failure.clone()),
    })
}

fn load(url: &str) -> Loaded {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    let result = if super::is_playlist_address(url, &path) {
        read_playlist(url)
    } else {
        read_file(url, &path)
    };
    let loaded = result
        .map(Arc::new)
        .map_err(|error| (error.domain, error.code, error.message));
    let kept = match &loaded {
        Ok(summary) => Ok(Arc::clone(summary)),
        Err(failure) => Err(failure.clone()),
    };
    SUMMARIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(url.to_string(), kept);
    loaded
}

fn read_playlist(url: &str) -> Result<Summary, HttpError> {
    let security = TransportSecurity::for_film(url);
    let fetched = fetch_get(url, None, MOST_TEXT_BYTES)?;
    security.note(&fetched.url);
    let text = String::from_utf8_lossy(&fetched.body).into_owned();
    let unreadable = |reason: String| HttpError::av_error(UNREADABLE_ERROR, reason, url);
    let mut size = Size::default();
    let media = match parse_playlist(&text, &fetched.url).map_err(unreadable)? {
        ParsedPlaylist::Media(media) => Some(media),
        ParsedPlaylist::Master(master) => {
            let Some(variant) = master.variants.first() else {
                return Err(unreadable("The playlist has no variants".into()));
            };
            size = Size {
                width: variant.width,
                height: variant.height,
            };
            security.check(&variant.uri, false)?;
            let inner = fetch_get(&variant.uri, None, MOST_TEXT_BYTES)?;
            let inner_text = String::from_utf8_lossy(&inner.body);
            match parse_playlist(&inner_text, &inner.url).map_err(unreadable)? {
                ParsedPlaylist::Media(media) => Some(media),
                ParsedPlaylist::Master(_) => None,
            }
        }
    };
    Ok(Summary {
        duration: media.filter(|media| media.ended).map(|media| media.total_duration),
        size,
        tracks: Vec::new(),
        playlist: Some((fetched.url, text)),
    })
}

fn read_file(url: &str, path: &str) -> Result<Summary, HttpError> {
    let extension = path.rsplit('.').next().filter(|end| end.len() <= 4).unwrap_or("mp4");
    let (cache, ..) = ProgressiveHttpCache::open(url, extension)?;
    let tracks = match file_tracks(&cache.local_path()) {
        Ok(tracks) => tracks,
        // An MP3 file has no track table; its length is only known once it plays.
        Err(_) if extension == "mp3" => Vec::new(),
        Err(reason) => return Err(HttpError::av_error(UNREADABLE_ERROR, reason, url)),
    };
    let duration = tracks
        .iter()
        .filter(|track| track.timescale > 0)
        .map(|track| track.duration as f64 / f64::from(track.timescale))
        .reduce(f64::max);
    let size = tracks
        .iter()
        .find(|track| track.media == "vide")
        .map_or_else(Size::default, |track| Size {
            width: track.width,
            height: track.height,
        });
    Ok(Summary {
        duration,
        size,
        tracks,
        playlist: None,
    })
}
