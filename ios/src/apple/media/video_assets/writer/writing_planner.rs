//! AVFoundation planned incremental writing classes (`AVAssetWritingPlanner` family).
//!
//! Defines `AVAssetWritingPlanner`, `AVAssetTrackPlan`, `AVAssetVideoTrackPlan`,
//! `AVPlannedSegmentConfiguration`, and `AVPlannedVideoSegmentConfiguration` for apps that
//! reference Apple's planned segmented asset-writing APIs.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::collections`,
//! `crate::apple::media::core_video::CmTime`, `crate::apple::shared::{counted, object, properties,
//! sweeper}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `AVAssetWritingPlanner` methods, `AVAssetTrackPlan` and
//! `AVAssetVideoTrackPlan` methods, and `AVPlannedSegmentConfiguration` /
//! `AVPlannedVideoSegmentConfiguration` methods.

use crate::apple::core_data::collections;
use crate::apple::media::core_video::CmTime;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// Registers the planned writing classes (`AVAssetWritingPlanner`, track plans, and segment configs).
pub(super) fn register() {
    let planner = define_class("AVAssetWritingPlanner", "NSObject", INSTANCE_SIZE);
    methods(
        planner,
        &[
            ("init", init_plain as usize),
            ("initWithOutputURL:fileType:error:", planner_init as usize),
            ("outputURL", planner_output_url as usize),
            ("outputFileType", planner_output_file_type as usize),
            ("directoryForTemporaryFiles", planner_temporary_directory as usize),
            (
                "setDirectoryForTemporaryFiles:",
                planner_set_temporary_directory as usize,
            ),
            ("trackPlans", planner_track_plans as usize),
            ("addTrackPlan:", planner_add_track_plan as usize),
            ("canAddTrackPlan:", planner_can_add_track_plan as usize),
            ("cancel", planner_cancel as usize),
        ],
    );
    sweeper::sweep_releasing_class(planner, |_| {});

    let track_plan = define_class("AVAssetTrackPlan", "NSObject", INSTANCE_SIZE);
    methods(
        track_plan,
        &[
            ("init", init_plain as usize),
            ("mediaType", track_media_type as usize),
            ("persistentTrackID", track_persistent_id as usize),
            ("setPersistentTrackID:", track_set_persistent_id as usize),
            ("segmentConfigurations", track_segments as usize),
            ("setSegmentConfigurations:", track_set_segments as usize),
        ],
    );
    sweeper::sweep_releasing_class(track_plan, |_| {});

    let video_track_plan = define_class("AVAssetVideoTrackPlan", "AVAssetTrackPlan", INSTANCE_SIZE);
    methods(
        video_track_plan,
        &[
            (
                "initWithVideoCodecType:encoderSpecification:segmentConfigurations:persistentTrackID:",
                video_plan_init as usize,
            ),
            ("videoCodecType", video_codec_type as usize),
            ("setVideoCodecType:", video_set_codec_type as usize),
            ("encoderSpecification", video_encoder_spec as usize),
            ("setEncoderSpecification:", video_set_encoder_spec as usize),
        ],
    );
    sweeper::sweep_releasing_class(video_track_plan, |_| {});

    let segment_config = define_class("AVPlannedSegmentConfiguration", "NSObject", INSTANCE_SIZE);
    methods(
        segment_config,
        &[
            ("init", init_plain as usize),
            ("duration", segment_duration as usize),
            ("setDuration:", segment_set_duration as usize),
        ],
    );
    sweeper::sweep_releasing_class(segment_config, |_| {});

    let video_segment_config = define_class(
        "AVPlannedVideoSegmentConfiguration",
        "AVPlannedSegmentConfiguration",
        INSTANCE_SIZE,
    );
    methods(
        video_segment_config,
        &[
            ("initWithDuration:frameCount:", video_segment_init as usize),
            ("frameCount", video_segment_frame_count as usize),
            ("setFrameCount:", video_segment_set_frame_count as usize),
        ],
    );
    sweeper::sweep_releasing_class(video_segment_config, |_| {});
}

extern "C" fn init_plain(this: Id, _selector: Sel) -> Id {
    this
}

// ----- AVAssetWritingPlanner -----

extern "C" fn planner_init(this: Id, _selector: Sel, url: Id, file_type: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    property_set_held(this, "outputURL", url);
    property_set_held(this, "outputFileType", file_type);
    property_set_held(this, "trackPlans", collections::array_from(&[]));
    this
}

extern "C" fn planner_output_url(this: Id, _selector: Sel) -> Id {
    property_get(this, "outputURL").unwrap_or(0) as Id
}

extern "C" fn planner_output_file_type(this: Id, _selector: Sel) -> Id {
    property_get(this, "outputFileType").unwrap_or(0) as Id
}

extern "C" fn planner_temporary_directory(this: Id, _selector: Sel) -> Id {
    property_get(this, "directoryForTemporaryFiles").unwrap_or(0) as Id
}

extern "C" fn planner_set_temporary_directory(this: Id, _selector: Sel, url: Id) {
    property_set_held(this, "directoryForTemporaryFiles", url);
}

extern "C" fn planner_track_plans(this: Id, _selector: Sel) -> Id {
    match property_get(this, "trackPlans").unwrap_or(0) as Id {
        0 => collections::array_autoreleased(&[]),
        existing => existing,
    }
}

extern "C" fn planner_can_add_track_plan(_this: Id, _selector: Sel, plan: Id) -> bool {
    plan != 0
}

extern "C" fn planner_add_track_plan(this: Id, _selector: Sel, plan: Id) {
    if plan == 0 {
        return;
    }
    let current = property_get(this, "trackPlans").unwrap_or(0) as Id;
    let mut items = if current != 0 {
        collections::array_items(current)
    } else {
        Vec::new()
    };
    items.push(plan);
    let updated = collections::array_from(&items);
    property_set_held(this, "trackPlans", updated);
    crate::apple::shared::counted::release(updated);
}

extern "C" fn planner_cancel(this: Id, _selector: Sel) {
    property_set(this, "cancelled", 1);
}

// ----- AVAssetTrackPlan & AVAssetVideoTrackPlan -----

extern "C" fn track_media_type(this: Id, _selector: Sel) -> Id {
    match property_get(this, "mediaType").unwrap_or(0) as Id {
        0 => crate::apple::core_data::string::hand_out(super::super::VIDEO),
        existing => existing,
    }
}

extern "C" fn track_persistent_id(this: Id, _selector: Sel) -> i32 {
    property_get(this, "persistentTrackID").unwrap_or(0) as i32
}

extern "C" fn track_set_persistent_id(this: Id, _selector: Sel, track_id: i32) {
    property_set(this, "persistentTrackID", track_id as u64);
}

extern "C" fn track_segments(this: Id, _selector: Sel) -> Id {
    match property_get(this, "segmentConfigurations").unwrap_or(0) as Id {
        0 => collections::array_autoreleased(&[]),
        existing => existing,
    }
}

extern "C" fn track_set_segments(this: Id, _selector: Sel, segments: Id) {
    property_set_held(this, "segmentConfigurations", segments);
}

extern "C" fn video_plan_init(
    this: Id,
    _selector: Sel,
    codec_type: Id,
    encoder_spec: Id,
    segments: Id,
    track_id: i32,
) -> Id {
    property_set_held(this, "videoCodecType", codec_type);
    property_set_held(this, "encoderSpecification", encoder_spec);
    property_set_held(this, "segmentConfigurations", segments);
    property_set(this, "persistentTrackID", track_id as u64);
    this
}

extern "C" fn video_codec_type(this: Id, _selector: Sel) -> Id {
    property_get(this, "videoCodecType").unwrap_or(0) as Id
}

extern "C" fn video_set_codec_type(this: Id, _selector: Sel, codec_type: Id) {
    property_set_held(this, "videoCodecType", codec_type);
}

extern "C" fn video_encoder_spec(this: Id, _selector: Sel) -> Id {
    property_get(this, "encoderSpecification").unwrap_or(0) as Id
}

extern "C" fn video_set_encoder_spec(this: Id, _selector: Sel, spec: Id) {
    property_set_held(this, "encoderSpecification", spec);
}

// ----- AVPlannedSegmentConfiguration & AVPlannedVideoSegmentConfiguration -----

fn read_duration(this: Id) -> CmTime {
    match property_get(this, "durationSet") {
        Some(1) => CmTime {
            value: property_get(this, "durationValue").unwrap_or(0) as i64,
            timescale: property_get(this, "durationScale").unwrap_or(0) as i32,
            flags: property_get(this, "durationFlags").unwrap_or(0) as u32,
            epoch: property_get(this, "durationEpoch").unwrap_or(0) as i64,
        },
        _ => CmTime::INVALID,
    }
}

fn store_duration(this: Id, duration: CmTime) {
    property_set(this, "durationSet", 1);
    property_set(this, "durationValue", duration.value as u64);
    property_set(this, "durationScale", duration.timescale as u64);
    property_set(this, "durationFlags", u64::from(duration.flags));
    property_set(this, "durationEpoch", duration.epoch as u64);
}

extern "C" fn segment_duration(this: Id, _selector: Sel) -> CmTime {
    read_duration(this)
}

extern "C" fn segment_set_duration(this: Id, _selector: Sel, duration: CmTime) {
    store_duration(this, duration);
}

extern "C" fn video_segment_init(this: Id, _selector: Sel, duration: CmTime, frame_count: isize) -> Id {
    store_duration(this, duration);
    property_set(this, "frameCount", frame_count as u64);
    this
}

extern "C" fn video_segment_frame_count(this: Id, _selector: Sel) -> isize {
    property_get(this, "frameCount").unwrap_or(0) as isize
}

extern "C" fn video_segment_set_frame_count(this: Id, _selector: Sel, count: isize) {
    property_set(this, "frameCount", count as u64);
}
