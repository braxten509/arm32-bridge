//! `AVAudioFile`: a sound file read or written one buffer at a time.
//!
//! Used by `super::player_objects` (files that play). Uses `super::{buffers, feed, formats, trouble}`
//! and `crate::apple::audio::audio_file` for the length of a file and for writing one.
//!
//! Main parts, in order: `SoundFile` and its table, registration, opening, reading, and writing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::buffers::samples_of;
use super::feed::Feed;
use super::formats::{common, from_settings, is_sound, is_usable_rate, make_format};
use super::trouble::{refuse, report};
use crate::apple::audio::audio_file::{self, four, pcm, Asbd, Parsed, FLAG_NON_INTERLEAVED, LPCM};
use crate::apple::audio::audio_queue::write_pcm;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Errors of Apple's file reader: no such file, and a file of an unknown kind.
const ERROR_NOT_FOUND: i32 = 2_003_334_207;
const ERROR_UNKNOWN_KIND: i32 = 1_954_115_647;
const ERROR_NO_PERMISSION: i32 = 1_886_547_263;
/// 32-bit floats, `AVAudioPCMFormatFloat32`.
const COMMON_FLOAT: usize = 1;

pub struct SoundFile {
    path: String,
    kind: Asbd,
    /// The format buffers are read and written in.
    pub processing: Asbd,
    pub length: u64,
    pub place: u64,
    feed: Option<Arc<Mutex<Feed>>>,
    /// Samples in the file's own format, for a file being written.
    written: Option<Vec<u8>>,
}

static FILES: Mutex<Option<HashMap<Id, SoundFile>>> = Mutex::new(None);

fn files() -> MutexGuard<'static, Option<HashMap<Id, SoundFile>>> {
    FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<T>(file: Id, work: impl FnOnce(&mut SoundFile) -> T) -> Option<T> {
    files().as_mut()?.get_mut(&file).map(work)
}

/// A second reader of a file, for a player: the game may read on by itself meanwhile.
pub fn feed_of(file: Id) -> Option<(Arc<Mutex<Feed>>, u64)> {
    let (path, length) = with(file, |file| (file.path.clone(), file.length))?;
    let feed = Feed::open(&path).ok()?;
    Some((Arc::new(Mutex::new(feed)), length))
}

pub fn channels_of(file: Id) -> Option<u32> {
    with(file, |file| file.processing.channels)
}

pub(super) fn register() {
    let class = define_class("AVAudioFile", "NSObject", 8);
    methods(
        class,
        &[
            ("initForReading:error:", init_for_reading as usize),
            (
                "initForReading:commonFormat:interleaved:error:",
                init_for_reading_as as usize,
            ),
            ("initForWriting:settings:error:", init_for_writing as usize),
            (
                "initForWriting:settings:commonFormat:interleaved:error:",
                init_for_writing_as as usize,
            ),
            ("readIntoBuffer:error:", read_into as usize),
            ("readIntoBuffer:frameCount:error:", read_count_into as usize),
            ("writeFromBuffer:error:", write_from as usize),
            ("close", close as usize),
            ("isOpen", is_open as usize),
            ("url", url as usize),
            ("fileFormat", file_format as usize),
            ("processingFormat", processing_format as usize),
            ("length", length as usize),
            ("framePosition", frame_position as usize),
            ("setFramePosition:", set_frame_position as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn add(this: Id, url: Id, file: SoundFile) -> Id {
    files().get_or_insert_with(HashMap::new).insert(this, file);
    property_set_object(this, "url", url);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            save(gone);
            let file = files().as_mut().and_then(|files| files.remove(&gone));
            drop(file);
        });
    }
    this
}

fn path_of(url: Id) -> String {
    match url {
        0 => String::new(),
        _ => string::get(runtime::send(url, "path", &[])),
    }
}

// ----- Reading -----

extern "C" fn init_for_reading(this: Id, selector: Sel, url: Id, error: *mut Id) -> Id {
    init_for_reading_as(this, selector, url, COMMON_FLOAT, 0, error)
}

extern "C" fn init_for_reading_as(this: Id, _: Sel, url: Id, kind: usize, together: u8, error: *mut Id) -> Id {
    let path = path_of(url);
    if !std::path::Path::new(&path).is_file() {
        report(error, ERROR_NOT_FOUND, &format!("{path}: no such sound file"));
        return 0;
    }
    let mut feed = match Feed::open(&path) {
        Ok(feed) => feed,
        Err(message) => {
            report(error, ERROR_UNKNOWN_KIND, &message);
            return 0;
        }
    };
    let (kind_of_file, length) = match audio_file::parse_path(&path) {
        Ok(parsed) => (parsed.format, parsed.valid_frames()),
        // A kind only the decoder knows: its length is found by listening to the end.
        Err(_) => (pcm(feed.rate, 2, 16, false, false), feed.count_frames()),
    };
    let channels = kind_of_file.channels.clamp(1, 2);
    let file = SoundFile {
        processing: common(kind, feed.rate, channels, together != 0),
        path,
        kind: kind_of_file,
        length,
        place: 0,
        feed: Some(Arc::new(Mutex::new(feed))),
        written: None,
    };
    add(this, url, file)
}

extern "C" fn read_into(this: Id, selector: Sel, buffer: Id, error: *mut Id) -> bool {
    let capacity = samples_of(buffer).map_or(0, |samples| samples.capacity);
    read_count_into(this, selector, buffer, capacity as u32, error)
}

extern "C" fn read_count_into(this: Id, _: Sel, buffer: Id, frames: u32, error: *mut Id) -> bool {
    let Some(samples) = samples_of(buffer) else {
        refuse("buffer != nil");
        return false;
    };
    let Some((feed, place, length)) = with(this, |file| (file.feed.clone(), file.place, file.length)) else {
        return false;
    };
    let Some(feed) = feed else {
        return report(error, ERROR_NO_PERMISSION, "this sound file was opened for writing");
    };
    let frames = (frames as usize)
        .min(samples.capacity)
        .min(length.saturating_sub(place) as usize);
    let channels = samples.format.channels.clamp(1, 2) as usize;
    let mut decoded = vec![0.0; frames * channels];
    let done = {
        let mut feed = feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        feed.read_at(place, channels, &mut decoded)
    };
    samples.write(0, channels, &decoded[..done * channels]);
    samples.set_length(done);
    with(this, |file| file.place = place + done as u64);
    done > 0
}

// ----- Writing -----

extern "C" fn init_for_writing(this: Id, selector: Sel, url: Id, settings: Id, error: *mut Id) -> Id {
    init_for_writing_as(this, selector, url, settings, COMMON_FLOAT, 0, error)
}

extern "C" fn init_for_writing_as(
    this: Id,
    _: Sel,
    url: Id,
    settings: Id,
    kind: usize,
    together: u8,
    error: *mut Id,
) -> Id {
    let path = path_of(url);
    let mut kind_of_file = from_settings(settings);
    if kind_of_file.format != LPCM {
        crate::log!("AVAudioFile: {path} is written without packing, as nothing here can pack sound");
        kind_of_file = pcm(kind_of_file.rate, kind_of_file.channels, 16, false, false);
    }
    // A file keeps the channels of a frame together.
    kind_of_file = Asbd {
        flags: kind_of_file.flags & !FLAG_NON_INTERLEAVED,
        frames_per_packet: kind_of_file.frames_per_packet.max(1),
        bytes_per_frame: kind_of_file.bits.div_ceil(8) * kind_of_file.channels,
        bytes_per_packet: kind_of_file.bits.div_ceil(8) * kind_of_file.channels,
        ..kind_of_file
    };
    let writable = is_sound(&kind_of_file) && is_usable_rate(kind_of_file.rate);
    if !writable || std::fs::File::create(&path).is_err() {
        report(
            error,
            ERROR_NO_PERMISSION,
            &format!("{path}: can't write a sound file there"),
        );
        return 0;
    }
    let file = SoundFile {
        processing: common(kind, kind_of_file.rate, kind_of_file.channels, together != 0),
        path,
        kind: kind_of_file,
        length: 0,
        place: 0,
        feed: None,
        written: Some(Vec::new()),
    };
    let object = add(this, url, file);
    flush_written(object, false);
    object
}

extern "C" fn write_from(this: Id, _: Sel, buffer: Id, error: *mut Id) -> bool {
    let Some(samples) = samples_of(buffer) else {
        refuse("buffer != nil");
        return false;
    };
    let frames = samples.length();
    let wrote = with(this, |file| {
        let written = file.written.as_mut()?;
        let channels = file.kind.channels as usize;
        let mut floats = vec![0.0; frames * channels];
        samples.read(0, channels, &mut floats);
        let start = written.len();
        written.resize(start + frames * file.kind.bytes_per_frame as usize, 0);
        write_pcm(&floats, &file.kind, &mut written[start..]);
        file.length += frames as u64;
        file.place = file.length;
        Some(())
    });
    match wrote.flatten() {
        Some(()) => {
            flush_written(this, false);
            true
        }
        None => report(error, ERROR_NO_PERMISSION, "this sound file is not open for writing"),
    }
}

/// Puts what was written on the disk, in the kind of file its name asks for.
fn flush_written(this: Id, finish: bool) {
    let Some(Some((path, parsed))) = with(this, |file| {
        let data = if finish {
            file.written.take()?
        } else {
            file.written.as_ref()?.clone()
        };
        let kind = match file.path.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
            Some("wav" | "wave") => four(b"WAVE"),
            Some("aif" | "aiff") => four(b"AIFF"),
            Some("aifc") => four(b"AIFC"),
            _ => four(b"caff"),
        };
        Some((
            file.path.clone(),
            Parsed {
                file_type: kind,
                format: file.kind,
                data,
                ..Parsed::default()
            },
        ))
    }) else {
        return;
    };
    if let Err(problem) = std::fs::write(&path, audio_file::serialize_container(&parsed)) {
        crate::log!("AVAudioFile: {path} could not be written: {problem}");
    }
}

fn save(this: Id) {
    flush_written(this, true);
}

extern "C" fn close(this: Id, _: Sel) {
    save(this);
    with(this, |file| file.feed = None);
}

extern "C" fn is_open(this: Id, _: Sel) -> bool {
    with(this, |file| file.feed.is_some() || file.written.is_some()).unwrap_or(false)
}

// ----- Facts -----

extern "C" fn url(this: Id, _: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

/// The format object kept under `key`, made on the first ask.
fn kept_format(this: Id, key: &'static str, description: Option<Asbd>) -> Id {
    if let Some(known) = property_get(this, key) {
        return known as Id;
    }
    let Some(description) = description else { return 0 };
    let made = make_format(description);
    property_set_object(this, key, made);
    made
}

extern "C" fn file_format(this: Id, _: Sel) -> Id {
    kept_format(this, "fileFormat", with(this, |file| file.kind))
}

extern "C" fn processing_format(this: Id, _: Sel) -> Id {
    kept_format(this, "processingFormat", with(this, |file| file.processing))
}

extern "C" fn length(this: Id, _: Sel) -> i64 {
    with(this, |file| file.length as i64).unwrap_or(0)
}

extern "C" fn frame_position(this: Id, _: Sel) -> i64 {
    with(this, |file| file.place as i64).unwrap_or(0)
}

extern "C" fn set_frame_position(this: Id, _: Sel, place: i64) {
    with(this, |file| file.place = place.max(0) as u64);
}
