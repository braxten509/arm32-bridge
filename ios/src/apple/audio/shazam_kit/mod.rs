//! Apple ShazamKit framework: audio signatures, custom catalogs, and local matching.
//!
//! Used by `crate::apple::register`. Uses `audio::engine::samples_of`, `core_data::{collections,
//! data, plist, string}`, `services::extras`, `shared::{counted, described, object, properties}`,
//! `apple_objects::runtime`, and `loader::symbols`.
//!
//! Computes compact spectral-energy audio fingerprints from `AVAudioPCMBuffer` inputs, supports
//! `SHCustomCatalog` serialization and local signature matching, and reports the documented
//! ShazamKit unavailable error when matching against Apple's online Shazam catalog.
//!
//! Main parts, in order: `matching` submodule, symbols, `CLASSES` table, `register`,
//! `SHSignature`/`SHSignatureGenerator`, and `SHMediaItem`.

mod fingerprint;
mod matching;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::audio::engine::samples_of;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::described::{describe, Answer, Described, Kind, Told, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};
use fingerprint::{
    decode_signature, encode_signature, extract_peaks, frame_duration_for_rate, slice_signature, SpectralPeak,
};

pub(super) const SHAZAM_ERROR_DOMAIN: &str = "com.apple.ShazamKit";
/// `SHErrorCodeMatchAttemptFailed` (202).
pub(super) const ERROR_MATCH_FAILED: isize = 202;
/// `SHErrorCodeInvalidAudioFormat` (100).
const ERROR_INVALID_AUDIO: isize = 100;
/// `SHErrorCodeSignatureInvalid` (200).
pub(super) const ERROR_SIGNATURE_INVALID: isize = 200;
/// `SHErrorCodeCustomCatalogInvalid` (300).
pub(super) const ERROR_CATALOG_INVALID: isize = 300;
/// `SHErrorCodeMediaLibrarySyncFailed` (400).
const ERROR_LIBRARY_SYNC: isize = 400;
const MAX_GENERATOR_SAMPLES: usize = 48_000 * 60;
const MAX_STREAMING_SECONDS: f64 = 12.0;

const MEDIA_ITEM_SYMBOLS: &[(&str, &str)] = &[
    ("SHErrorDomain", SHAZAM_ERROR_DOMAIN),
    ("SHMediaItemShazamID", "sh_shazamID"),
    ("SHMediaItemTitle", "sh_title"),
    ("SHMediaItemSubtitle", "sh_subtitle"),
    ("SHMediaItemArtist", "sh_artist"),
    ("SHMediaItemWebURL", "sh_webURL"),
    ("SHMediaItemAppleMusicID", "sh_appleMusicID"),
    ("SHMediaItemAppleMusicURL", "sh_appleMusicURL"),
    ("SHMediaItemArtworkURL", "sh_artworkURL"),
    ("SHMediaItemVideoURL", "sh_videoURL"),
    ("SHMediaItemExplicitContent", "sh_explicitContent"),
    ("SHMediaItemGenres", "sh_genres"),
    ("SHMediaItemISRC", "sh_isrc"),
    ("SHMediaItemMatchOffset", "sh_matchOffset"),
    ("SHMediaItemFrequencySkew", "sh_frequencySkew"),
    ("SHMediaItemTimeRanges", "sh_timeRanges"),
    ("SHMediaItemFrequencySkewRanges", "sh_frequencySkewRanges"),
    ("SHMediaItemCreationDate", "sh_creationDate"),
    ("SHMediaItemConfidence", "sh_confidence"),
];

#[derive(Clone)]
struct GeneratorState {
    peaks: Vec<SpectralPeak>,
    total_frames: usize,
    duration: f64,
    frame_duration: f32,
}

impl Default for GeneratorState {
    fn default() -> Self {
        Self {
            peaks: Vec::new(),
            total_frames: 0,
            duration: 0.0,
            frame_duration: frame_duration_for_rate(44_100.0),
        }
    }
}

fn generator_store() -> &'static Mutex<HashMap<Id, GeneratorState>> {
    static STORE: OnceLock<Mutex<HashMap<Id, GeneratorState>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn call_nsobject_dealloc(this: Id) {
    let selector = runtime::sel("dealloc");
    let base_class = runtime::class_named("NSObject");
    let implementation = {
        let mut state = runtime::lock();
        state.lookup(base_class, selector)
    };
    if let Some(function) = implementation {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(function) };
        dealloc(this, selector);
    }
}

const CLASSES: &[Described] = &[
    Described {
        name: "SHRange",
        properties: &[("lowerBound", Kind::Real(0.0)), ("upperBound", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "SHSignature",
        properties: &[("dataRepresentation", Kind::Strong), ("duration", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "SHSignatureGenerator",
        ..BARE
    },
    Described {
        name: "SHMediaItem",
        properties: &[("properties", Kind::Strong)],
        of_class: &[(
            "fetchMediaItemWithShazamID:completionHandler:",
            Answer::Tell(
                1,
                &[
                    Told::Whole(0),
                    Told::Failure(
                        SHAZAM_ERROR_DOMAIN,
                        ERROR_MATCH_FAILED,
                        "Shazam online lookup is unavailable",
                    ),
                ],
            ),
        )],
        ..BARE
    },
    Described {
        name: "SHMatchedMediaItem",
        parent: "SHMediaItem",
        properties: &[
            ("matchOffset", Kind::Real(0.0)),
            ("frequencySkew", Kind::Real(0.0)),
            ("confidence", Kind::Real(1.0)),
        ],
        of_object: &[("predictedCurrentMatchOffset", Answer::Same("matchOffset"))],
        ..BARE
    },
    Described {
        name: "SHMatch",
        properties: &[("mediaItems", Kind::Strong), ("querySignature", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "SHCatalog",
        properties: &[
            ("minimumQuerySignatureDuration", Kind::Real(1.0)),
            ("maximumQuerySignatureDuration", Kind::Real(12.0)),
        ],
        ..BARE
    },
    Described {
        name: "SHCustomCatalog",
        parent: "SHCatalog",
        ..BARE
    },
    Described {
        name: "SHSession",
        properties: &[("delegate", Kind::Weak), ("catalog", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "SHMediaLibrary",
        of_class: &[("defaultLibrary", Answer::Shared)],
        of_object: &[(
            "addMediaItems:completionHandler:",
            Answer::Tell(
                1,
                &[Told::Failure(
                    SHAZAM_ERROR_DOMAIN,
                    ERROR_LIBRARY_SYNC,
                    "Shazam media library sync is unavailable",
                )],
            ),
        )],
        ..BARE
    },
];

/// Registers all ShazamKit classes, symbols, and `UTType` content type extensions.
pub fn register(registry: &mut Registry) {
    for &(symbol, value) in MEDIA_ITEM_SYMBOLS {
        registry.data(symbol, leak(string::make(value)));
    }
    describe(CLASSES);
    wire_range_and_signature();
    wire_media_item();
    matching::wire_custom_catalog();
    matching::wire_session_and_uttype();
}

fn wire_range_and_signature() {
    let range = runtime::class_named("SHRange");
    class_methods(range, &[("rangeWithLowerBound:upperBound:", range_make as usize)]);
    methods(range, &[("initWithLowerBound:upperBound:", range_init as usize)]);

    let signature = runtime::class_named("SHSignature");
    class_methods(
        signature,
        &[("signatureWithDataRepresentation:error:", signature_with_data as usize)],
    );
    methods(
        signature,
        &[
            ("initWithDataRepresentation:error:", signature_init_data as usize),
            // For the Swift layer's `slices(from:duration:stride:)`.
            ("gamebridgeSliceFrom:duration:", signature_slice as usize),
        ],
    );

    let generator = runtime::class_named("SHSignatureGenerator");
    class_methods(
        generator,
        &[(
            "generateSignatureFromAsset:completionHandler:",
            generator_from_asset as usize,
        )],
    );
    methods(
        generator,
        &[
            ("appendBuffer:atTime:error:", generator_append as usize),
            ("signature", generator_signature as usize),
            ("dealloc", generator_dealloc as usize),
        ],
    );
}

fn wire_media_item() {
    let item = runtime::class_named("SHMediaItem");
    class_methods(item, &[("mediaItemWithProperties:", media_item_with_props as usize)]);
    methods(
        item,
        &[
            ("valueForProperty:", media_item_value as usize),
            ("objectForKeyedSubscript:", media_item_value as usize),
            // For the Swift layer's `properties`, which reads every value at once.
            ("gamebridgeProperties", media_item_properties as usize),
            ("shazamID", media_item_shazam_id as usize),
            ("title", media_item_title as usize),
            ("subtitle", media_item_subtitle as usize),
            ("artist", media_item_artist as usize),
            ("genres", media_item_genres as usize),
            ("appleMusicID", media_item_apple_music_id as usize),
            ("appleMusicURL", media_item_apple_music_url as usize),
            ("webURL", media_item_web_url as usize),
            ("artworkURL", media_item_artwork_url as usize),
            ("videoURL", media_item_video_url as usize),
            ("explicitContent", media_item_explicit as usize),
            ("isrc", media_item_isrc as usize),
            ("timeRanges", media_item_time_ranges as usize),
            ("frequencySkewRanges", media_item_skew_ranges as usize),
            ("creationDate", media_item_creation_date as usize),
        ],
    );
}

pub(super) fn write_shazam_error(error_out: *mut Id, code: isize, message: &str) {
    if !error_out.is_null() {
        let error = counted::autorelease(extras::error(SHAZAM_ERROR_DOMAIN, code, message));
        unsafe { *error_out = error };
    }
}

extern "C" fn range_make(class: Class, _: Sel, lower: f64, upper: f64) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(range_init(instance, 0, lower, upper))
}

extern "C" fn range_init(this: Id, _: Sel, lower: f64, upper: f64) -> Id {
    property_set(this, "lowerBound", lower.to_bits());
    property_set(this, "upperBound", upper.to_bits());
    this
}

// ----- Audio signature encoding and matching -----

pub(super) fn signature_match(first: &[u8], second: &[u8]) -> Option<(f64, f64)> {
    fingerprint::match_signatures(first, second)
}

pub(super) fn is_valid_signature(bytes: &[u8]) -> bool {
    decode_signature(bytes).is_some()
}

extern "C" fn signature_with_data(class: Class, _: Sel, raw: Id, error_out: *mut Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let result = signature_init_data(instance, 0, raw, error_out);
    if result == 0 {
        0
    } else {
        counted::autorelease(result)
    }
}

extern "C" fn signature_init_data(this: Id, _: Sel, raw: Id, error_out: *mut Id) -> Id {
    let bytes = data::bytes(raw);
    let Some(decoded) = decode_signature(&bytes) else {
        write_shazam_error(
            error_out,
            ERROR_SIGNATURE_INVALID,
            "Signature data is empty, corrupt, or unsupported",
        );
        counted::release(this);
        return 0;
    };
    property_set_object(this, "dataRepresentation", raw);
    property_set(this, "duration", decoded.duration.to_bits());
    this
}

/// A new signature of one part of this one, or nil where there is no such part.
extern "C" fn signature_slice(this: Id, _: Sel, start: f64, duration: f64) -> Id {
    let raw = property_get(this, "dataRepresentation").unwrap_or(0) as Id;
    let Some((encoded, length)) = slice_signature(&data::bytes(raw), start, duration) else {
        return 0;
    };
    make_signature(&encoded, length)
}

fn make_signature(encoded: &[u8], duration: f64) -> Id {
    let raw = counted::autorelease(data::make(encoded));
    let signature = counted::autorelease(runtime::alloc_instance(runtime::class_named("SHSignature")));
    property_set_object(signature, "dataRepresentation", raw);
    property_set(signature, "duration", duration.to_bits());
    signature
}

pub(super) fn read_pcm_mono(buffer: Id) -> Option<(Vec<f32>, f64)> {
    let samples = samples_of(buffer)?;
    let frame_count = samples.length();
    if frame_count > MAX_GENERATOR_SAMPLES {
        return None;
    }
    let sample_rate = samples.format.rate.max(8000.0);
    let mut mono = vec![0.0f32; frame_count];
    if frame_count > 0 {
        samples.read(0, 1, &mut mono);
    }
    Some((mono, sample_rate))
}

pub(super) fn append_mono_samples(generator: Id, mono: &[f32], sample_rate: f64, rolling_window: bool) {
    let frame_dur = frame_duration_for_rate(sample_rate);
    let mut store = generator_store().lock().unwrap();
    let state = store.entry(generator).or_default();
    if state.total_frames == 0 {
        state.frame_duration = frame_dur;
    }
    let (new_peaks, frames_added) = extract_peaks(mono, state.total_frames);
    state.peaks.extend(new_peaks);
    state.total_frames = state.total_frames.saturating_add(frames_added);
    state.duration += mono.len() as f64 / sample_rate;
    if rolling_window && state.duration > MAX_STREAMING_SECONDS {
        let max_frames = (MAX_STREAMING_SECONDS / state.frame_duration as f64).ceil() as usize;
        if state.total_frames > max_frames {
            let cutoff = (state.total_frames - max_frames) as u16;
            state.peaks.retain(|peak| peak.frame >= cutoff);
            for peak in &mut state.peaks {
                peak.frame = peak.frame.saturating_sub(cutoff);
            }
            state.total_frames -= cutoff as usize;
            state.duration = MAX_STREAMING_SECONDS;
        }
    }
}

pub(super) extern "C" fn generator_append(this: Id, _: Sel, buffer: Id, _time: Id, error_out: *mut Id) -> bool {
    let Some((mono, sample_rate)) = read_pcm_mono(buffer) else {
        write_shazam_error(error_out, ERROR_INVALID_AUDIO, "Buffer has no readable PCM samples");
        return false;
    };
    if mono.is_empty() {
        return true;
    }
    append_mono_samples(this, &mono, sample_rate, false);
    true
}

extern "C" fn generator_dealloc(this: Id, _: Sel) {
    generator_store().lock().unwrap().remove(&this);
    call_nsobject_dealloc(this);
}

pub(super) extern "C" fn generator_signature(this: Id, _: Sel) -> Id {
    let (peaks, duration, frame_duration) = generator_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| (state.peaks.clone(), state.duration, state.frame_duration))
        .unwrap_or_else(|| (Vec::new(), 0.0, frame_duration_for_rate(44_100.0)));
    make_signature(&encode_signature(&peaks, duration, frame_duration), duration)
}

extern "C" fn generator_from_asset(_: Class, _: Sel, _asset: Id, completion: usize) {
    if completion != 0 {
        let error = extras::error(
            SHAZAM_ERROR_DOMAIN,
            ERROR_INVALID_AUDIO,
            "Asset decoding for Shazam signature generation is unavailable",
        );
        done_blocks::tell_words(completion, [0, error, 0], vec![error]);
    }
}

// ----- SHMediaItem -----

extern "C" fn media_item_with_props(class: Class, _: Sel, properties: Id) -> Id {
    let item = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(item, "properties", properties);
    item
}

pub(super) fn item_lookup(this: Id, key: &str) -> Id {
    let dict = property_get(this, "properties").unwrap_or(0) as Id;
    if dict == 0 {
        return 0;
    }
    let key_object = counted::autorelease(string::make(key));
    runtime::send(dict, "objectForKey:", &[key_object])
}

extern "C" fn media_item_value(this: Id, _: Sel, key: Id) -> Id {
    let dict = property_get(this, "properties").unwrap_or(0) as Id;
    if dict == 0 || key == 0 {
        return 0;
    }
    runtime::send(dict, "objectForKey:", &[key])
}

extern "C" fn media_item_properties(this: Id, _: Sel) -> Id {
    property_get(this, "properties").unwrap_or(0) as Id
}

extern "C" fn media_item_shazam_id(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_shazamID")
}
extern "C" fn media_item_title(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_title")
}
extern "C" fn media_item_subtitle(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_subtitle")
}
extern "C" fn media_item_artist(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_artist")
}
extern "C" fn media_item_apple_music_id(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_appleMusicID")
}
extern "C" fn media_item_apple_music_url(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_appleMusicURL")
}
extern "C" fn media_item_web_url(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_webURL")
}
extern "C" fn media_item_artwork_url(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_artworkURL")
}
extern "C" fn media_item_video_url(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_videoURL")
}
extern "C" fn media_item_isrc(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_isrc")
}
extern "C" fn media_item_creation_date(this: Id, _: Sel) -> Id {
    item_lookup(this, "sh_creationDate")
}
extern "C" fn media_item_genres(this: Id, _: Sel) -> Id {
    let found = item_lookup(this, "sh_genres");
    if found != 0 {
        found
    } else {
        counted::autorelease(collections::array_from(&[]))
    }
}
extern "C" fn media_item_time_ranges(this: Id, _: Sel) -> Id {
    let found = item_lookup(this, "sh_timeRanges");
    if found != 0 {
        found
    } else {
        counted::autorelease(collections::array_from(&[]))
    }
}
extern "C" fn media_item_skew_ranges(this: Id, _: Sel) -> Id {
    let found = item_lookup(this, "sh_frequencySkewRanges");
    if found != 0 {
        found
    } else {
        counted::autorelease(collections::array_from(&[]))
    }
}
extern "C" fn media_item_explicit(this: Id, _: Sel) -> bool {
    let value = item_lookup(this, "sh_explicitContent");
    value != 0 && runtime::send(value, "boolValue", &[]) != 0
}
