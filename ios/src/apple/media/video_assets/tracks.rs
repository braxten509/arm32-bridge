//! MP4/MOV and audio-file track inspection, `AVAsset`, `AVAssetTrack`, and `AVPlayerItemTrack`.
//!
//! Used by `super::{audio_mix, mod, reader, video_assets_tests}`. Uses `super::{audio_mix, game_fed}`,
//! `super::super::core_video`, `crate::apple::audio::{audio_file, sound}`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::fw::{collections, geometry, string}`.
//!
//! Main parts, in order: parsing constants and global track table, `TrackInfo`, public `mp4_tracks`
//! and `file_tracks`, `register`, module-internal track lookups, and Objective-C handlers.

use super::super::core_video::{self, CmTime, CmTimeRange};
use super::super::video_toolbox::Mp4VideoTrack;
use super::audio_mix::volume_at;
use super::{compositions, game_fed, AUDIO, VIDEO};
use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::audio::sound;
use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{self, Size, Transform};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs::return_true;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;

const BOX_HEADER_SIZE: usize = 8;
const EXTENDED_BOX_HEADER_SIZE: usize = 16;
const FIXED_POINT_SCALE: f64 = 65_536.0;
/// `AVKeyValueStatusLoaded`.
const KEY_VALUE_STATUS_LOADED: isize = 2;
const BOOL_BYTE_MASK: usize = 0xFF;
const STEREO: u32 = 2;
/// Kept on an asset once its duration was asked for, from when on items made from it know it too.
const DURATION_READ: &str = "durationRead";

static TRACKS: Mutex<Option<HashMap<Id, (Id, TrackInfo)>>> = Mutex::new(None);

/// Metadata for one media track extracted from an MP4/MOV container or standalone audio file.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo {
    pub id: i32,
    pub media: &'static str,
    pub codec: u32,
    pub timescale: i32,
    pub duration: i64,
    pub width: f64,
    pub height: f64,
    pub samples: u64,
}

impl TrackInfo {
    pub(super) fn seconds(&self) -> f64 {
        if self.timescale > 0 {
            self.duration as f64 / self.timescale as f64
        } else {
            0.0
        }
    }
}

/// Parses every `trak` box inside an MP4 or QuickTime `moov` payload.
pub fn mp4_tracks(moov: &[u8]) -> Vec<TrackInfo> {
    let mut tracks = Vec::new();
    for (kind, trak) in boxes(moov) {
        if &kind != b"trak" {
            continue;
        }
        let (Some(tkhd), Some(mdia)) = (child_box(trak, b"tkhd"), child_box(trak, b"mdia")) else {
            continue;
        };
        let is_version_one = tkhd.first() == Some(&1);
        let id = big_endian_u32(tkhd, if is_version_one { 20 } else { 12 }).unwrap_or(0) as i32;
        let size_offset = if is_version_one { 88 } else { 76 };
        let width = big_endian_u32(tkhd, size_offset).unwrap_or(0) as f64 / FIXED_POINT_SCALE;
        let height = big_endian_u32(tkhd, size_offset + 4).unwrap_or(0) as f64 / FIXED_POINT_SCALE;
        let handler = child_box(mdia, b"hdlr")
            .and_then(|header| header.get(8..12))
            .unwrap_or(b"????");
        let media = match handler {
            b"vide" => VIDEO,
            b"soun" => AUDIO,
            b"text" | b"sbtl" => "text",
            _ => "meta",
        };
        let (timescale, duration) = child_box(mdia, b"mdhd")
            .map(|header| {
                if header.first() == Some(&1) {
                    (big_endian_u32(header, 20), big_endian_u64(header, 24))
                } else {
                    (
                        big_endian_u32(header, 12),
                        big_endian_u32(header, 16).map(|raw| raw as u64),
                    )
                }
            })
            .map(|(scale, raw_duration)| (scale.unwrap_or(0) as i32, raw_duration.unwrap_or(0) as i64))
            .unwrap_or((0, 0));
        let sample_table = child_box(mdia, b"minf").and_then(|media_info| child_box(media_info, b"stbl"));
        let codec = sample_table
            .and_then(|table| child_box(table, b"stsd"))
            .and_then(|table| big_endian_u32(table, 12))
            .unwrap_or(0);
        let samples = sample_table
            .and_then(|table| child_box(table, b"stts"))
            .map(|stts| {
                // No more entries than the box holds, whatever its count says.
                let count = (big_endian_u32(stts, 4).unwrap_or(0) as usize).min(stts.len().saturating_sub(8) / 8);
                (0..count)
                    .map(|i| big_endian_u32(stts, 8 + i * 8).unwrap_or(0) as u64)
                    .sum()
            })
            .unwrap_or(0);
        tracks.push(TrackInfo {
            id,
            media,
            codec,
            timescale,
            duration,
            width,
            height,
            samples,
        });
    }
    tracks
}

/// Reads the movie header (`mvhd`) duration and timescale from an MP4/MOV `moov` box.
fn mp4_movie_duration(moov: &[u8]) -> Option<(i64, i32)> {
    let mvhd = child_box(moov, b"mvhd")?;
    let (scale, duration) = if mvhd.first() == Some(&1) {
        (big_endian_u32(mvhd, 20)?, big_endian_u64(mvhd, 24)?)
    } else {
        (big_endian_u32(mvhd, 12)?, u64::from(big_endian_u32(mvhd, 16)?))
    };
    (scale > 0 && duration > 0).then_some((duration as i64, scale as i32))
}

fn read_moov_bytes(path: &str) -> Result<Option<Vec<u8>>, String> {
    let mut file = std::fs::File::open(path).map_err(|error| format!("{path}: {error}"))?;
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let mut head = [0u8; 12];
    file.read_exact(&mut head).map_err(|error| format!("{path}: {error}"))?;
    if !matches!(&head[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide") {
        return Ok(None);
    }
    let mut offset = 0u64;
    while offset + BOX_HEADER_SIZE as u64 <= length {
        let mut header = [0u8; EXTENDED_BOX_HEADER_SIZE];
        file.seek(SeekFrom::Start(offset)).map_err(|error| error.to_string())?;
        let read_bytes = file.read(&mut header).map_err(|error| error.to_string())?;
        if read_bytes < BOX_HEADER_SIZE {
            break;
        }
        let mut size = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        let mut skip = BOX_HEADER_SIZE as u64;
        if size == 1 && read_bytes >= EXTENDED_BOX_HEADER_SIZE {
            size = u64::from_be_bytes(header[8..16].try_into().unwrap());
            skip = EXTENDED_BOX_HEADER_SIZE as u64;
        } else if size == 0 {
            size = length - offset;
        }
        if size < skip || size > length - offset {
            break;
        }
        if &header[4..8] == b"moov" {
            let mut moov = vec![0u8; (size - skip) as usize];
            file.seek(SeekFrom::Start(offset + skip))
                .map_err(|error| error.to_string())?;
            file.read_exact(&mut moov).map_err(|error| error.to_string())?;
            return Ok(Some(moov));
        }
        offset += size;
    }
    Err(format!("{path}: no movie header"))
}

/// Reads track metadata from an MP4/MOV movie header or a standalone audio file at `path`.
pub fn file_tracks(path: &str) -> Result<Vec<TrackInfo>, String> {
    if let Some(moov) = read_moov_bytes(path)? {
        return Ok(mp4_tracks(&moov));
    }
    let parsed = audio_file::parse_path(path).map_err(|code| {
        format!(
            "{path}: not a sound file this layer reads ({})",
            sound::four_cc(code as u32)
        )
    })?;
    let rate = parsed.format.rate.round().max(1.0) as i32;
    Ok(vec![TrackInfo {
        id: 1,
        media: AUDIO,
        codec: parsed.format.format,
        timescale: rate,
        duration: parsed.valid_frames() as i64,
        width: 0.0,
        height: 0.0,
        samples: parsed.packet_count(),
    }])
}

/// Registers `AVAsset`, `AVURLAsset`, `AVAssetTrack`, `AVPlayerItem`, and `AVPlayerItemTrack` methods.
pub(super) fn register() {
    // Assets and tracks (`AVAsset`/`AVURLAsset`/`AVPlayerItem` classes come from `media`).
    let asset = runtime::class_named("AVAsset");
    let url_asset = runtime::class_named("AVURLAsset");
    class_methods(asset, &[("assetWithURL:", asset_with_url as usize)]);
    methods(
        url_asset,
        &[
            ("initWithURL:options:", asset_init_with_url as usize),
            ("URL", asset_url as usize),
        ],
    );
    methods(
        asset,
        &[
            ("tracks", asset_tracks_method as usize),
            ("tracksWithMediaType:", asset_tracks_with_type as usize),
            ("trackWithTrackID:", asset_track_with_id as usize),
            ("duration", asset_duration as usize),
            ("isReadable", asset_is_readable as usize),
            ("isPlayable", asset_is_playable as usize),
            ("naturalSize", asset_natural_size as usize),
            (
                "loadValuesAsynchronouslyForKeys:completionHandler:",
                asset_load_values as usize,
            ),
            ("statusOfValueForKey:error:", asset_status_of_value as usize),
        ],
    );
    let track = define_class("AVAssetTrack", "NSObject", 8);
    methods(
        track,
        &[
            ("mediaType", track_media_type as usize),
            ("trackID", track_id as usize),
            ("asset", track_asset as usize),
            ("naturalSize", track_natural_size as usize),
            ("timeRange", track_time_range as usize),
            ("naturalTimeScale", track_time_scale as usize),
            ("nominalFrameRate", track_frame_rate as usize),
            ("estimatedDataRate", track_data_rate as usize),
            ("preferredTransform", track_identity as usize),
            ("isPlayable", return_true as usize),
            ("isEnabled", return_true as usize),
            ("formatDescriptions", track_format_descriptions as usize),
        ],
    );
    let item = runtime::class_named("AVPlayerItem");
    stored_settings(item, &[("audioTimePitchAlgorithm", Setting::Copied)]);
    methods(
        item,
        &[
            ("duration", item_duration as usize),
            ("tracks", item_tracks as usize),
            ("presentationSize", item_presentation_size as usize),
            ("audioMix", item_audio_mix as usize),
            ("setAudioMix:", item_set_audio_mix as usize),
        ],
    );
    let item_track = define_class("AVPlayerItemTrack", "NSObject", 8);
    methods(
        item_track,
        &[
            ("assetTrack", item_track_asset_track as usize),
            ("isEnabled", item_track_enabled as usize),
            ("setEnabled:", item_track_set_enabled as usize),
        ],
    );
}

/// Splits top-level ISO BMFF boxes directly inside `bytes` into `(kind, payload)` slices.
pub(super) fn boxes(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    let mut offset = 0;
    while offset + BOX_HEADER_SIZE <= bytes.len() {
        let mut size = big_endian_u32(bytes, offset).unwrap_or(0) as u64;
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap();
        let mut header = BOX_HEADER_SIZE;
        if size == 1 {
            size = big_endian_u64(bytes, offset + 8).unwrap_or(0);
            header = EXTENDED_BOX_HEADER_SIZE;
        } else if size == 0 {
            size = (bytes.len() - offset) as u64;
        }
        // A size past the end (or absurd) ends the list.
        if size < header as u64 || size > (bytes.len() - offset) as u64 {
            break;
        }
        let size = size as usize;
        found.push((kind, &bytes[offset + header..offset + size]));
        offset += size;
    }
    found
}

pub(super) fn track_of(track: Id) -> Option<(Id, TrackInfo)> {
    TRACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&track)
        .cloned()
}

/// The file an asset plays: its own, or the one with the bytes the game hands over for it.
pub(in crate::apple::media) fn asset_path(asset: Id) -> Option<String> {
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    if url == 0 {
        return None;
    }
    if runtime::send(url, "isFileURL", &[]) & BOOL_BYTE_MASK == 0 {
        return game_fed::film_file(asset);
    }
    Some(string::get(runtime::send(url, "path", &[])))
}

/// Returns the asset's `AVAssetTrack` objects, creating and caching them once.
pub(super) fn asset_tracks(asset: Id) -> Vec<Id> {
    if let Some(list) = property_get(asset, "tracks") {
        return collections::array_items(list as Id);
    }
    // A composition nothing was put in yet: its tracks are asked for again later.
    if property_get(asset, "url").unwrap_or(0) == 0 {
        return Vec::new();
    }
    let infos = match asset_path(asset).map(|path| file_tracks(&path)) {
        Some(Ok(tracks)) => tracks,
        Some(Err(error)) => {
            crate::log!("AVAsset: {error}");
            Vec::new()
        }
        // Asked for again once the game has handed its film over.
        None if !game_fed::is_ready(asset) => return Vec::new(),
        None => Vec::new(),
    };
    let objects: Vec<Id> = infos
        .into_iter()
        .map(|info| {
            let track = runtime::alloc_instance(runtime::class_named("AVAssetTrack"));
            TRACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(track, (asset, info));
            track
        })
        .collect();
    property_set(asset, "tracks", collections::array_from(&objects) as u64);
    objects
}

pub(super) extern "C" fn track_media_type(this: Id, _selector: Sel) -> Id {
    string::make(track_of(this).map(|(_, info)| info.media).unwrap_or(""))
}

fn big_endian_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn big_endian_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(offset..offset + 8)?.try_into().ok()?))
}

fn child_box<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes)
        .into_iter()
        .find(|(box_kind, _)| box_kind == kind)
        .map(|(_, payload)| payload)
}

extern "C" fn asset_with_url(class: Class, _selector: Sel, url: Id) -> Id {
    let object = runtime::alloc_instance(if class == runtime::class_named("AVAsset") {
        runtime::class_named("AVURLAsset")
    } else {
        class
    });
    property_set_held(object, "url", url);
    object
}

extern "C" fn asset_init_with_url(this: Id, _selector: Sel, url: Id, _options: Id) -> Id {
    property_set_held(this, "url", url);
    this
}

extern "C" fn asset_url(this: Id, _selector: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

extern "C" fn asset_tracks_method(this: Id, _selector: Sel) -> Id {
    let tracks = asset_tracks(this);
    match property_get(this, "tracks") {
        Some(list) => list as Id,
        None => counted::autorelease(collections::array_from(&tracks)),
    }
}

extern "C" fn asset_tracks_with_type(this: Id, _selector: Sel, media: Id) -> Id {
    let wanted = string::get(media);
    let list: Vec<Id> = asset_tracks(this)
        .into_iter()
        .filter(|&track| track_of(track).is_some_and(|(_, info)| info.media == wanted))
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn asset_track_with_id(this: Id, _selector: Sel, id: i32) -> Id {
    asset_tracks(this)
        .into_iter()
        .find(|&track| track_of(track).is_some_and(|(_, info)| info.id == id))
        .unwrap_or(0)
}

/// Returns the MP4 movie-header duration when present, otherwise the longest track's duration.
extern "C" fn asset_duration(this: Id, _selector: Sel) -> CmTime {
    property_set(this, DURATION_READ, 1);
    if let Some(path) = asset_path(this) {
        if let Ok(Some(moov)) = read_moov_bytes(&path) {
            if let Some((duration, timescale)) = mp4_movie_duration(&moov) {
                return CmTime::new(duration, timescale);
            }
        }
    }
    let longest = asset_tracks(this)
        .into_iter()
        .filter_map(track_of)
        .map(|(_, info)| info)
        .max_by(|first, second| first.seconds().total_cmp(&second.seconds()));
    match longest {
        Some(info) if info.timescale > 0 => CmTime::new(info.duration, info.timescale),
        _ => CmTime::new(0, 1),
    }
}

extern "C" fn asset_is_readable(this: Id, _selector: Sel) -> bool {
    !asset_tracks(this).is_empty()
}

/// Reports whether the asset has tracks and can therefore be played.
extern "C" fn asset_is_playable(this: Id, _selector: Sel) -> bool {
    !asset_tracks(this).is_empty()
}

extern "C" fn asset_natural_size(this: Id, _selector: Sel) -> Size {
    asset_tracks(this)
        .into_iter()
        .filter_map(track_of)
        .find(|(_, info)| info.media == VIDEO)
        .map(|(_, info)| Size {
            width: info.width,
            height: info.height,
        })
        .unwrap_or(Size {
            width: 0.0,
            height: 0.0,
        })
}

/// Loads asset tracks and invokes `handler` later on the main thread.
extern "C" fn asset_load_values(this: Id, _selector: Sel, keys: Id, handler: usize) {
    if collections::array_items(keys)
        .into_iter()
        .any(|key| string::get(key) == "duration")
    {
        property_set(this, DURATION_READ, 1);
    }
    if !game_fed::is_game_fed(this) {
        asset_tracks(this);
        return done_blocks::tell(handler, &[]);
    }
    // The game may take a while to hand over its film, and may need this thread for it.
    let handler = block_copy(handler as *mut BlockHeader) as usize;
    game_fed::gather_then(this, move || {
        asset_tracks(this);
        done_blocks::tell(handler, &[]);
        block_release(handler as *mut BlockHeader);
    });
}

/// Returns `AVKeyValueStatusLoaded` (`2`).
extern "C" fn asset_status_of_value(_this: Id, _selector: Sel, _key: Id, _error: *mut Id) -> isize {
    KEY_VALUE_STATUS_LOADED
}

extern "C" fn track_id(this: Id, _selector: Sel) -> i32 {
    track_of(this).map(|(_, info)| info.id).unwrap_or(0)
}

extern "C" fn track_asset(this: Id, _selector: Sel) -> Id {
    track_of(this).map(|(asset, _)| asset).unwrap_or(0)
}

extern "C" fn track_natural_size(this: Id, _selector: Sel) -> Size {
    track_of(this)
        .map(|(_, info)| Size {
            width: info.width,
            height: info.height,
        })
        .unwrap_or(Size {
            width: 0.0,
            height: 0.0,
        })
}

extern "C" fn track_time_range(this: Id, _selector: Sel) -> CmTimeRange {
    let (scale, duration) = track_of(this)
        .map(|(_, info)| (info.timescale.max(1), info.duration))
        .unwrap_or((1, 0));
    CmTimeRange {
        start: CmTime::new(0, scale),
        duration: CmTime::new(duration, scale),
    }
}

extern "C" fn track_time_scale(this: Id, _selector: Sel) -> i32 {
    track_of(this).map(|(_, info)| info.timescale).unwrap_or(0)
}

extern "C" fn track_frame_rate(this: Id, _selector: Sel) -> f32 {
    match track_of(this) {
        Some((_, info)) if info.seconds() > 0.0 => (info.samples as f64 / info.seconds()) as f32,
        _ => 0.0,
    }
}

/// The bits per second of the track's film, all its tracks together: the file's size tells no more.
extern "C" fn track_data_rate(this: Id, _selector: Sel) -> f32 {
    let Some((asset, info)) = track_of(this).filter(|(_, info)| info.seconds() > 0.0) else {
        return 0.0;
    };
    let size = asset_path(asset).and_then(|path| std::fs::metadata(path).ok());
    (size.map_or(0, |file| file.len() * 8) as f64 / info.seconds()) as f32
}

extern "C" fn track_identity(_this: Id, _selector: Sel) -> Transform {
    geometry::IDENTITY
}

extern "C" fn track_format_descriptions(this: Id, _selector: Sel) -> Id {
    if let Some(cached) = property_get(this, "formatDescriptions") {
        return cached as Id;
    }
    let found = track_of(this).and_then(|(asset, info)| format_descriptions(asset_path(asset), &info));
    let list = collections::array_from(found.as_slice());
    property_set(this, "formatDescriptions", list as u64);
    list
}

/// A new description of how this track of the film at `path` is stored, for the caller to release.
pub(super) fn format_descriptions(path: Option<String>, info: &TrackInfo) -> Option<Id> {
    match info.media {
        VIDEO => {
            let film = Mp4VideoTrack::open(&path?, Some(info.id)).ok()?;
            Some(film.make_format_description())
        }
        AUDIO => Some(core_video::make_audio_description_part(sound_format(path, info), 0)),
        _ => None,
    }
}

/// How long one picture of a film stays; none for sound.
pub(super) fn least_frame_duration(info: &TrackInfo) -> CmTime {
    if info.media == VIDEO && info.samples > 0 && info.timescale > 0 {
        CmTime::new((info.duration / info.samples as i64).max(1), info.timescale)
    } else {
        CmTime::INVALID
    }
}

/// How a sound track is stored: as its file says, or as much as the track itself tells.
fn sound_format(path: Option<String>, info: &TrackInfo) -> Asbd {
    let parsed = path.and_then(|path| audio_file::parse_path(&path).ok());
    parsed.map_or_else(
        || Asbd {
            rate: f64::from(info.timescale),
            format: info.codec,
            channels: STEREO,
            ..Asbd::default()
        },
        |parsed| parsed.format,
    )
}

fn item_is_ready(item: Id) -> bool {
    property_get(item, "loadStatus") == Some(1)
}

/// The item's duration, which its asset tells: a composition has its own way.
///
/// Before the item is ready it is known only for a composition, and for a file whose length was asked for already.
extern "C" fn item_duration(this: Id, _selector: Sel) -> CmTime {
    let asset = property_get(this, "asset").unwrap_or(0) as Id;
    let is_known =
        item_is_ready(this) || compositions::is_composition(asset) || property_get(asset, DURATION_READ) == Some(1);
    if asset == 0 || !is_known {
        return CmTime {
            flags: core_video::TIME_VALID | core_video::TIME_INDEFINITE,
            ..CmTime::INVALID
        };
    }
    ask(asset, "duration")
}

/// The item's tracks: a composition's at once, a file's when the item is ready.
extern "C" fn item_tracks(this: Id, _selector: Sel) -> Id {
    let asset = property_get(this, "asset").unwrap_or(0) as Id;
    if !item_is_ready(this) && !compositions::is_composition(asset) {
        return collections::array_autoreleased(&[]);
    }
    if let Some(list) = property_get(this, "itemTracks") {
        return list as Id;
    }
    let list: Vec<Id> = collections::array_items(runtime::send(asset, "tracks", &[]))
        .into_iter()
        .map(|track| {
            let item_track = runtime::alloc_instance(runtime::class_named("AVPlayerItemTrack"));
            property_set(item_track, "assetTrack", track as u64);
            item_track
        })
        .collect();
    let array = collections::array_from(&list);
    property_set(this, "itemTracks", array as u64);
    array
}

extern "C" fn item_presentation_size(this: Id, _selector: Sel) -> Size {
    let asset = property_get(this, "asset").unwrap_or(0) as Id;
    if asset == 0 || !item_is_ready(this) {
        Size {
            width: 0.0,
            height: 0.0,
        }
    } else {
        ask(asset, "naturalSize")
    }
}

extern "C" fn item_set_audio_mix(this: Id, _selector: Sel, mix: Id) {
    property_set_held(this, "audioMix", mix);
    crate::apple::media::media::audio_mix_set(this);
    let volumes: Vec<f32> = collections::array_items(property_get(mix, "inputParameters").unwrap_or(0) as Id)
        .into_iter()
        .map(|parameters| volume_at(parameters, 0.0))
        .collect();
    crate::log!(
        "AVPlayerItem: audio mix set (track volumes at the start: {volumes:?}); the phone's video player plays the movie's own sound level"
    );
}

extern "C" fn item_audio_mix(this: Id, _selector: Sel) -> Id {
    property_get(this, "audioMix").unwrap_or(0) as Id
}

extern "C" fn item_track_asset_track(this: Id, _selector: Sel) -> Id {
    property_get(this, "assetTrack").unwrap_or(0) as Id
}

extern "C" fn item_track_enabled(this: Id, _selector: Sel) -> bool {
    property_get(this, "disabled").unwrap_or(0) == 0
}

extern "C" fn item_track_set_enabled(this: Id, _selector: Sel, enabled: bool) {
    property_set(this, "disabled", (!enabled) as u64);
}
