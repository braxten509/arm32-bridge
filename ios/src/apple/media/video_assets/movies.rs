//! `AVMediaDataStorage` and `AVMovie` loading, inspection, copying, and header writing.
//!
//! Used by `super::{fragmented, mod, movie_tracks, mutable_movies}` to inspect and serialize
//! QuickTime and ISO MP4 movie headers while delegating mutable editing to `super::mutable_movies`.
//!
//! Uses `super::{movie_header, movie_header_write, movie_tracks, mutable_movies, segments, writer}`,
//! `crate::apple::core_data`, `crate::apple::graphics::geometry`, and `crate::apple::shared`.
//!
//! Main parts, in order: constants and `MovieState`, `register`, module-internal helpers,
//! `AVMediaDataStorage` handlers, and `AVMovie` Objective-C handlers.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

use super::movie_header::{
    parse_moov_details, read_moov_from_bytes, read_moov_from_path, scan_fragments_bytes, scan_fragments_path,
    segments_from_detail,
};
use super::movie_header_write::serialize_movie_header;
use super::segments::TrackSegmentRecord;
use super::{movie_tracks, mutable_movies};
use super::{ERROR_DOMAIN, ERROR_UNKNOWN};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::{self, Transform};
use crate::apple::media::core_video::{time_from_seconds, CmTime};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_held;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const DEFAULT_MOVIE_TIMESCALE: i32 = 600;
const OBJECT_SIZE_WITH_VALUE: usize = 16;
const WRITING_TRUNCATE_TO_HEADER_ONLY: usize = 1 << 0;
const SUPPORTED_MOVIE_TYPES: [&str; 4] = [
    "com.apple.quicktime-movie",
    "public.mpeg-4",
    "com.apple.m4v-video",
    "com.apple.m4a-audio",
];

struct StorageState {
    url: Id,
    options: Id,
}

impl Drop for StorageState {
    fn drop(&mut self) {
        counted::release(self.url);
        counted::release(self.options);
    }
}

pub(super) struct MovieState {
    pub(super) url: Id,
    pub(super) raw_data: Id,
    pub(super) default_storage: Id,
    pub(super) tracks: Vec<Id>,
    pub(super) timescale: i32,
    pub(super) preferred_rate: f32,
    pub(super) preferred_volume: f32,
    pub(super) preferred_transform: Transform,
    pub(super) interleaving_period: CmTime,
    pub(super) modified: bool,
    pub(super) metadata: Id,
    pub(super) next_track_id: i32,
    pub(super) can_contain_fragments: bool,
    pub(super) contains_fragments: bool,
}

impl Drop for MovieState {
    fn drop(&mut self) {
        counted::release(self.url);
        counted::release(self.raw_data);
        counted::release(self.default_storage);
        counted::release(self.metadata);
        for track in self.tracks.drain(..) {
            counted::release(track);
        }
    }
}

static STORAGES: Kind<StorageState> = Kind::new("AVMediaDataStorage");
pub(super) static MOVIES: Kind<Mutex<MovieState>> = Kind::new("AVMovie");

/// Registers `AVMediaDataStorage`, `AVMovie`, and `AVMutableMovie`.
pub(super) fn register() {
    STORAGES.define();
    methods(
        STORAGES.class(),
        &[
            ("initWithURL:options:", storage_init as usize),
            ("URL", storage_url as usize),
            ("isEqual:", storage_is_equal as usize),
            ("hash", storage_hash as usize),
        ],
    );

    let movie = define_class("AVMovie", "AVAsset", OBJECT_SIZE_WITH_VALUE);
    class_methods(
        movie,
        &[
            ("movieTypes", movie_types as usize),
            ("movieWithURL:options:", movie_with_url as usize),
            ("movieWithData:options:", movie_with_data as usize),
        ],
    );
    methods(
        movie,
        &[
            ("init", movie_init_empty as usize),
            ("initWithURL:options:", movie_init_url as usize),
            ("initWithData:options:", movie_init_data as usize),
            ("URL", movie_url as usize),
            ("data", movie_data as usize),
            ("defaultMediaDataStorage", movie_default_storage as usize),
            ("tracks", movie_tracks_list as usize),
            ("trackWithTrackID:", movie_track_with_id as usize),
            ("tracksWithMediaType:", movie_tracks_with_type as usize),
            ("duration", movie_duration as usize),
            ("canContainMovieFragments", movie_can_contain_fragments as usize),
            ("containsMovieFragments", movie_contains_fragments as usize),
            ("canContainFragments", movie_can_contain_fragments as usize),
            ("containsFragments", movie_contains_fragments as usize),
            ("isCompatibleWithFileType:", movie_compatible_with_type as usize),
            ("movieHeaderWithFileType:error:", movie_header_data as usize),
            (
                "writeMovieHeaderToURL:fileType:options:error:",
                movie_write_header as usize,
            ),
            ("copyWithZone:", movie_copy as usize),
            ("mutableCopyWithZone:", movie_mutable_copy as usize),
        ],
    );

    mutable_movies::register();
}

/// Initializes `movie` with parsed tracks from `url` or `raw_data`, creating tracks of `track_class_name`.
pub(super) fn adopt_movie_state(movie: Id, url: Id, raw_data: Id, track_class_name: &str) -> Result<Id, &'static str> {
    let moov = if url != 0 {
        url_file_path(url).as_deref().and_then(read_moov_from_path)
    } else if raw_data != 0 && data::is_data(raw_data) {
        read_moov_from_bytes(&data::bytes(raw_data))
    } else {
        None
    };
    let scan = if url != 0 {
        url_file_path(url)
            .as_deref()
            .and_then(scan_fragments_path)
            .unwrap_or_default()
    } else if raw_data != 0 && data::is_data(raw_data) {
        scan_fragments_bytes(&data::bytes(raw_data))
    } else {
        Default::default()
    };
    if url != 0 {
        property_set_held(movie, "url", url);
    }
    let (movie_scale, track_details) = moov
        .as_deref()
        .map(parse_moov_details)
        .unwrap_or((DEFAULT_MOVIE_TIMESCALE as u32, Vec::new()));
    let mut track_objects = Vec::with_capacity(track_details.len());
    let mut max_id = 0i32;
    for detail in track_details {
        max_id = max_id.max(detail.track_id);
        let mappings = segments_from_detail(&detail, movie_scale);
        let records = mappings
            .into_iter()
            .map(|mapping| TrackSegmentRecord::with_source(url, detail.track_id, mapping))
            .collect();
        track_objects.push(movie_tracks::make_from_detail(
            movie,
            &detail,
            records,
            track_class_name,
        ));
    }
    MOVIES.adopt(
        movie,
        Mutex::new(MovieState {
            url: counted::retain(url),
            raw_data: counted::retain(raw_data),
            default_storage: 0,
            tracks: track_objects,
            timescale: movie_scale as i32,
            preferred_rate: 1.0,
            preferred_volume: 1.0,
            preferred_transform: geometry::IDENTITY,
            interleaving_period: CmTime::new(1, 2),
            modified: false,
            metadata: 0,
            next_track_id: max_id + 1,
            can_contain_fragments: scan.can_contain_fragments,
            contains_fragments: scan.fragment_count > 0,
        }),
    );
    Ok(movie)
}

/// Returns the backing `NSURL` of an `AVMediaDataStorage`, or 0.
pub(super) fn storage_url_of(storage: Id) -> Id {
    STORAGES.value(storage).map_or(0, |state| state.url)
}

/// Returns the default `AVMediaDataStorage` assigned to `movie`, or 0.
pub(super) fn movie_default_storage_id(movie: Id) -> Id {
    MOVIES.value(movie).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .default_storage
    })
}

/// Marks `movie` as modified after a track or movie-level edit.
pub(super) fn mark_movie_modified(movie: Id) {
    if let Some(lock) = MOVIES.value(movie) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).modified = true;
    }
}

/// Extracts the filesystem path from an `NSURL`, if present.
pub(super) fn url_file_path(url: Id) -> Option<String> {
    if url == 0 || !runtime::responds(url, "path") {
        return None;
    }
    let text = string::get(runtime::send(url, "path", &[]));
    (!text.is_empty()).then_some(text)
}

/// Ensures `movie` has an initialized `MovieState` and returns its lock.
pub(super) fn ensure_movie(movie: Id) -> &'static Mutex<MovieState> {
    if let Some(lock) = MOVIES.value(movie) {
        return lock;
    }
    let _ = adopt_movie_state(movie, 0, 0, "AVMovieTrack");
    MOVIES.value(movie).expect("movie state just adopted")
}

/// Writes an autoreleased `AVFoundationErrorDomain` error into `error` when non-null.
pub(super) fn set_error(error: *mut Id, code: isize, message: &str) {
    if !error.is_null() {
        let created = extras::error(ERROR_DOMAIN, code, message);
        unsafe { *error = counted::autorelease(created) };
    }
}

fn build_header_bytes(movie: Id, file_type_text: &str) -> Result<Vec<u8>, &'static str> {
    if !SUPPORTED_MOVIE_TYPES.contains(&file_type_text) {
        return Err("Unsupported movie file type");
    }
    let (scale, tracks, metadata_array, default_storage) = {
        let state = ensure_movie(movie)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            state.timescale.max(1) as u32,
            state.tracks.iter().copied().map(counted::retain).collect::<Vec<_>>(),
            counted::retain(state.metadata),
            counted::retain(state.default_storage),
        )
    };
    let default_url = (default_storage != 0)
        .then(|| storage_url_of(default_storage))
        .and_then(|url| (url != 0).then(|| string::get(runtime::send(url, "absoluteString", &[]))));
    let header_tracks: Vec<_> = tracks
        .iter()
        .copied()
        .filter_map(|track| movie_tracks::header_descriptor(track, default_url.as_deref()))
        .collect();
    let metadata_pairs = if metadata_array != 0 {
        super::writer::extract_metadata_pairs(metadata_array)
    } else {
        Vec::new()
    };
    for track in tracks {
        counted::release(track);
    }
    counted::release(metadata_array);
    counted::release(default_storage);
    let quicktime = file_type_text == "com.apple.quicktime-movie";
    Ok(serialize_movie_header(
        scale,
        &header_tracks,
        &metadata_pairs,
        quicktime,
    ))
}

fn clone_movie(source: Id, mutable: bool) -> Id {
    let class_name = if mutable { "AVMutableMovie" } else { "AVMovie" };
    let track_class = if mutable { "AVMutableMovieTrack" } else { "AVMovieTrack" };
    let target = runtime::alloc_instance(runtime::class_named(class_name));
    let source_tracks = {
        let state = ensure_movie(source)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        MOVIES.adopt(
            target,
            Mutex::new(MovieState {
                url: counted::retain(state.url),
                raw_data: counted::retain(state.raw_data),
                default_storage: counted::retain(state.default_storage),
                tracks: Vec::new(),
                timescale: state.timescale,
                preferred_rate: state.preferred_rate,
                preferred_volume: state.preferred_volume,
                preferred_transform: state.preferred_transform,
                interleaving_period: state.interleaving_period,
                modified: state.modified,
                metadata: counted::retain(state.metadata),
                next_track_id: state.next_track_id,
                can_contain_fragments: state.can_contain_fragments,
                contains_fragments: state.contains_fragments,
            }),
        );
        if state.url != 0 {
            property_set_held(target, "url", state.url);
        }
        state.tracks.clone()
    };
    let new_tracks: Vec<Id> = source_tracks
        .into_iter()
        .filter_map(|track| movie_tracks::clone_track(track, target, track_class))
        .collect();
    ensure_movie(target)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks = new_tracks;
    target
}

extern "C" fn storage_init(this: Id, _: Sel, url: Id, options: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let copied = if options != 0 {
        runtime::send(options, "copy", &[])
    } else {
        0
    };
    STORAGES.adopt(
        this,
        StorageState {
            url: counted::retain(url),
            options: copied,
        },
    )
}

extern "C" fn storage_url(this: Id, _: Sel) -> Id {
    storage_url_of(this)
}

extern "C" fn storage_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let (Some(first), Some(second)) = (STORAGES.value(this), STORAGES.value(other)) else {
        return false;
    };
    first.url == second.url || runtime::send(first.url, "isEqual:", &[second.url]) & 0xFF != 0
}

extern "C" fn storage_hash(this: Id, _: Sel) -> usize {
    STORAGES
        .value(this)
        .map_or(0, |state| runtime::send(state.url, "hash", &[]))
}

extern "C" fn movie_types(_: Class, _: Sel) -> Id {
    let items: Vec<Id> = SUPPORTED_MOVIE_TYPES.iter().map(|kind| string::make(kind)).collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn movie_with_url(class: Class, _: Sel, url: Id, options: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(movie_init_url(instance, 0, url, options))
}

extern "C" fn movie_with_data(class: Class, _: Sel, raw_data: Id, options: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(movie_init_data(instance, 0, raw_data, options))
}

extern "C" fn movie_init_empty(this: Id, _: Sel) -> Id {
    let track_class = if runtime::is_kind_of(this, runtime::class_named("AVMutableMovie")) {
        "AVMutableMovieTrack"
    } else {
        "AVMovieTrack"
    };
    let _ = adopt_movie_state(this, 0, 0, track_class);
    this
}

extern "C" fn movie_init_url(this: Id, _: Sel, url: Id, _options: Id) -> Id {
    let track_class = if runtime::is_kind_of(this, runtime::class_named("AVMutableMovie")) {
        "AVMutableMovieTrack"
    } else {
        "AVMovieTrack"
    };
    let _ = adopt_movie_state(this, url, 0, track_class);
    this
}

extern "C" fn movie_init_data(this: Id, _: Sel, raw_data: Id, _options: Id) -> Id {
    let track_class = if runtime::is_kind_of(this, runtime::class_named("AVMutableMovie")) {
        "AVMutableMovieTrack"
    } else {
        "AVMovieTrack"
    };
    let _ = adopt_movie_state(this, 0, raw_data, track_class);
    this
}

extern "C" fn movie_url(this: Id, _: Sel) -> Id {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .url
}

extern "C" fn movie_data(this: Id, _: Sel) -> Id {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .raw_data
}

extern "C" fn movie_default_storage(this: Id, _: Sel) -> Id {
    movie_default_storage_id(this)
}

extern "C" fn movie_tracks_list(this: Id, _: Sel) -> Id {
    let list = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    collections::array_autoreleased(&list)
}

extern "C" fn movie_track_with_id(this: Id, _: Sel, wanted_id: i32) -> Id {
    let list = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    list.into_iter()
        .find(|&track| movie_tracks::track_id_of(track) == Some(wanted_id))
        .unwrap_or(0)
}

extern "C" fn movie_tracks_with_type(this: Id, _: Sel, media: Id) -> Id {
    let wanted = string::get(media);
    let list: Vec<Id> = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .iter()
        .copied()
        .filter(|&track| movie_tracks::track_media_of(track).as_deref() == Some(wanted.as_str()))
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn movie_duration(this: Id, _: Sel) -> CmTime {
    let (scale, tracks) = {
        let state = ensure_movie(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.timescale.max(1), state.tracks.clone())
    };
    let longest = tracks
        .into_iter()
        .map(movie_tracks::track_duration_seconds)
        .fold(0.0, f64::max);
    time_from_seconds(longest, scale)
}

extern "C" fn movie_can_contain_fragments(this: Id, _: Sel) -> bool {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .can_contain_fragments
}

extern "C" fn movie_contains_fragments(this: Id, _: Sel) -> bool {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_fragments
}

extern "C" fn movie_compatible_with_type(this: Id, _: Sel, file_type: Id) -> bool {
    if file_type == 0 {
        return false;
    }
    let tracks = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    if !tracks.iter().copied().any(movie_tracks::track_has_media) {
        return true;
    }
    SUPPORTED_MOVIE_TYPES.contains(&string::get(file_type).as_str())
}

extern "C" fn movie_header_data(this: Id, _: Sel, file_type: Id, error: *mut Id) -> Id {
    let kind_text = string::get(file_type);
    match build_header_bytes(this, &kind_text) {
        Ok(bytes) => counted::autorelease(data::make(&bytes)),
        Err(reason) => {
            set_error(error, ERROR_UNKNOWN, reason);
            0
        }
    }
}

extern "C" fn movie_write_header(this: Id, _: Sel, url: Id, file_type: Id, options: usize, error: *mut Id) -> bool {
    let Some(path) = url_file_path(url) else {
        set_error(error, ERROR_UNKNOWN, "Destination URL is not a file path");
        return false;
    };
    let kind_text = string::get(file_type);
    let bytes = match build_header_bytes(this, &kind_text) {
        Ok(bytes) => bytes,
        Err(reason) => {
            set_error(error, ERROR_UNKNOWN, reason);
            return false;
        }
    };
    let truncate_only = options & WRITING_TRUNCATE_TO_HEADER_ONLY != 0;
    let write_result = if truncate_only || !std::path::Path::new(&path).exists() {
        File::create(&path).and_then(|mut file| file.write_all(&bytes))
    } else {
        let moov_offset = bytes
            .windows(4)
            .position(|window| window == b"moov")
            .and_then(|position| position.checked_sub(4))
            .unwrap_or(0);
        replace_moov_in_place(&path, &bytes[moov_offset..])
    };
    if let Err(io_error) = write_result {
        set_error(error, ERROR_UNKNOWN, &format!("Cannot write movie header: {io_error}"));
        return false;
    }
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .modified = false;
    true
}

/// Marks any existing top-level `moov` box in `path` as `free` and appends `new_moov` at EOF
/// without shifting media data, preserving all existing sample offsets (`stco`/`co64`).
fn replace_moov_in_place(path: &str, new_moov: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let length = file.metadata()?.len();
    let mut offset = 0u64;
    while offset + 8 <= length {
        let mut header = [0u8; 16];
        file.seek(SeekFrom::Start(offset))?;
        let read_bytes = file.read(&mut header)?;
        if read_bytes < 8 {
            break;
        }
        let mut size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as u64;
        let mut skip = 8u64;
        if size == 1 && read_bytes >= 16 {
            size = u64::from_be_bytes([
                header[8], header[9], header[10], header[11], header[12], header[13], header[14], header[15],
            ]);
            skip = 16;
        } else if size == 0 {
            size = length - offset;
        }
        if size < skip || size > length - offset {
            break;
        }
        if &header[4..8] == b"moov" {
            file.seek(SeekFrom::Start(offset + 4))?;
            file.write_all(b"free")?;
        }
        offset += size;
    }
    file.seek(SeekFrom::End(0))?;
    file.write_all(new_moov)
}

extern "C" fn movie_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_movie(this, false)
}

extern "C" fn movie_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_movie(this, true)
}
