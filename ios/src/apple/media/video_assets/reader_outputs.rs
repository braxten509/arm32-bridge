//! Additional `AVAssetReader` output subclasses and timed metadata reader adaptor.
//!
//! Used by `super::register` to provide `AVAssetReaderAudioMixOutput`,
//! `AVAssetReaderVideoCompositionOutput`, `AVAssetReaderSampleReferenceOutput`, and
//! `AVAssetReaderOutputMetadataAdaptor`. Each output sets the same `track` and `settings` keys
//! read by `super::reader` so `AVAssetReader` decodes them natively.
//!
//! Uses `super::writer`, `crate::apple::media::core_video`, `crate::apple::core_data`, and
//! `crate::apple::shared`.
//!
//! Main parts, in order: `register`, audio-mix output handlers, video-composition output handlers,
//! sample-reference output handlers, and metadata adaptor handlers.

use super::writer;
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// Registers the additional `AVAssetReaderOutput` subclasses and `AVAssetReaderOutputMetadataAdaptor`.
pub(super) fn register() {
    let audio_mix = define_class("AVAssetReaderAudioMixOutput", "AVAssetReaderOutput", INSTANCE_SIZE);
    class_methods(
        audio_mix,
        &[(
            "assetReaderAudioMixOutputWithAudioTracks:audioSettings:",
            audio_mix_make as usize,
        )],
    );
    methods(
        audio_mix,
        &[
            ("initWithAudioTracks:audioSettings:", audio_mix_init as usize),
            ("audioTracks", audio_mix_tracks as usize),
            ("audioSettings", output_settings as usize),
            ("audioMix", audio_mix_get as usize),
            ("setAudioMix:", audio_mix_set as usize),
            ("audioTimePitchAlgorithm", audio_pitch_algorithm as usize),
            ("setAudioTimePitchAlgorithm:", audio_set_pitch_algorithm as usize),
        ],
    );

    let video_comp = define_class(
        "AVAssetReaderVideoCompositionOutput",
        "AVAssetReaderOutput",
        INSTANCE_SIZE,
    );
    class_methods(
        video_comp,
        &[(
            "assetReaderVideoCompositionOutputWithVideoTracks:videoSettings:",
            video_comp_make as usize,
        )],
    );
    methods(
        video_comp,
        &[
            ("initWithVideoTracks:videoSettings:", video_comp_init as usize),
            ("videoTracks", video_comp_tracks as usize),
            ("videoSettings", output_settings as usize),
            ("videoComposition", video_comp_get as usize),
            ("setVideoComposition:", video_comp_set as usize),
            ("customVideoCompositor", video_comp_custom as usize),
        ],
    );

    let sample_ref = define_class(
        "AVAssetReaderSampleReferenceOutput",
        "AVAssetReaderOutput",
        INSTANCE_SIZE,
    );
    class_methods(
        sample_ref,
        &[("assetReaderSampleReferenceOutputWithTrack:", sample_ref_make as usize)],
    );
    methods(
        sample_ref,
        &[
            ("initWithTrack:", sample_ref_init as usize),
            ("track", sample_ref_track as usize),
        ],
    );

    let metadata_adaptor = define_class("AVAssetReaderOutputMetadataAdaptor", "NSObject", INSTANCE_SIZE);
    class_methods(
        metadata_adaptor,
        &[(
            "assetReaderOutputMetadataAdaptorWithAssetReaderTrackOutput:",
            metadata_adaptor_make as usize,
        )],
    );
    methods(
        metadata_adaptor,
        &[
            ("initWithAssetReaderTrackOutput:", metadata_adaptor_init as usize),
            ("assetReaderTrackOutput", metadata_adaptor_output as usize),
            ("nextTimedMetadataGroup", metadata_adaptor_next as usize),
        ],
    );
}

extern "C" fn audio_mix_make(class: Class, _: Sel, tracks: Id, settings: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(audio_mix_init(instance, 0, tracks, settings))
}

extern "C" fn audio_mix_init(this: Id, _: Sel, tracks: Id, settings: Id) -> Id {
    let list = collections::array_items(tracks);
    let array = collections::array_from(&list);
    property_set_object(this, "audioTracks", array);
    counted::release(array);
    if let Some(&first_track) = list.first() {
        property_set(this, "track", first_track as u64);
    }
    property_set_held(this, "settings", settings);
    this
}

extern "C" fn audio_mix_tracks(this: Id, _: Sel) -> Id {
    property_get(this, "audioTracks").unwrap_or(0) as Id
}

extern "C" fn output_settings(this: Id, _: Sel) -> Id {
    property_get(this, "settings").unwrap_or(0) as Id
}

extern "C" fn audio_mix_get(this: Id, _: Sel) -> Id {
    property_get(this, "audioMix").unwrap_or(0) as Id
}

extern "C" fn audio_mix_set(this: Id, _: Sel, mix: Id) {
    let copied = if mix != 0 { runtime::send(mix, "copy", &[]) } else { 0 };
    property_set_object(this, "audioMix", copied);
    counted::release(copied);
}

extern "C" fn audio_pitch_algorithm(this: Id, _: Sel) -> Id {
    match property_get(this, "audioTimePitchAlgorithm") {
        Some(value) if value != 0 => value as Id,
        _ => counted::autorelease(string::make("Spectral")),
    }
}

extern "C" fn audio_set_pitch_algorithm(this: Id, _: Sel, algorithm: Id) {
    let copied = if algorithm != 0 {
        runtime::send(algorithm, "copy", &[])
    } else {
        0
    };
    property_set_object(this, "audioTimePitchAlgorithm", copied);
    counted::release(copied);
}

extern "C" fn video_comp_make(class: Class, _: Sel, tracks: Id, settings: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(video_comp_init(instance, 0, tracks, settings))
}

extern "C" fn video_comp_init(this: Id, _: Sel, tracks: Id, settings: Id) -> Id {
    let list = collections::array_items(tracks);
    let array = collections::array_from(&list);
    property_set_object(this, "videoTracks", array);
    counted::release(array);
    if let Some(&first_track) = list.first() {
        property_set(this, "track", first_track as u64);
    }
    property_set_held(this, "settings", settings);
    this
}

extern "C" fn video_comp_tracks(this: Id, _: Sel) -> Id {
    property_get(this, "videoTracks").unwrap_or(0) as Id
}

extern "C" fn video_comp_get(this: Id, _: Sel) -> Id {
    property_get(this, "videoComposition").unwrap_or(0) as Id
}

extern "C" fn video_comp_set(this: Id, _: Sel, composition: Id) {
    let copied = if composition != 0 {
        runtime::send(composition, "copy", &[])
    } else {
        0
    };
    property_set_object(this, "videoComposition", copied);
    counted::release(copied);
}

extern "C" fn video_comp_custom(this: Id, _: Sel) -> Id {
    property_get(this, "customVideoCompositor").unwrap_or(0) as Id
}

extern "C" fn sample_ref_make(class: Class, _: Sel, track: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(sample_ref_init(instance, 0, track))
}

extern "C" fn sample_ref_init(this: Id, _: Sel, track: Id) -> Id {
    property_set(this, "track", track as u64);
    property_set_held(this, "settings", 0);
    this
}

extern "C" fn sample_ref_track(this: Id, _: Sel) -> Id {
    property_get(this, "track").unwrap_or(0) as Id
}

extern "C" fn metadata_adaptor_make(class: Class, _: Sel, output: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(metadata_adaptor_init(instance, 0, output))
}

extern "C" fn metadata_adaptor_init(this: Id, _: Sel, output: Id) -> Id {
    if output == 0 {
        return 0;
    }
    property_set_object(this, "trackOutput", output);
    this
}

extern "C" fn metadata_adaptor_output(this: Id, _: Sel) -> Id {
    property_get(this, "trackOutput").unwrap_or(0) as Id
}

extern "C" fn metadata_adaptor_next(this: Id, _: Sel) -> Id {
    let output = metadata_adaptor_output(this, 0);
    if output == 0 {
        return 0;
    }
    let sample = runtime::send(output, "copyNextSampleBuffer", &[]);
    if sample == 0 {
        return 0;
    }
    let group = writer::decode_timed_group(sample);
    core_video::released(sample);
    if group == 0 {
        0
    } else {
        counted::autorelease(group)
    }
}
