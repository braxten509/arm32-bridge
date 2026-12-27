//! `AVAssetWritingPlanner`, `AVAssetWritingPlannerProgress`, `AVAssetTrackPlan`, and segment configs.
//!
//! Used by `super::mod` so apps can plan segmented track writing, inspect progress and segment
//! boundary recommendations, and execute plans through `super::planning_requests` into an
//! `AVMutableComposition`.
//!
//! Uses `super::planning_requests`, `crate::apple::core_data`, `crate::apple::media::core_video`,
//! `crate::apple::services::extras`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: state structs and tables, `register`, segment configuration and track plan
//! handlers, planner progress handlers, and `AVAssetWritingPlanner` Objective-C handlers.

use std::sync::{Arc, Mutex};

use super::super::{ERROR_DOMAIN, ERROR_UNKNOWN};
use super::planning_requests::{self, complete_plan_block, dispatch_next_step, ExecutionRun, PendingStep};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeRange, TIME_POSITIVE_INFINITY, TIME_VALID};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const OBJECT_SIZE_WITH_VALUE: usize = 16;

/// C struct matching `AVPlannedVideoSegmentBoundaryGuidelines` returned by
/// `+segmentBoundaryGuidelinesForVideoCodecType:videoEncoderSpecification:`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SegmentBoundaryGuidelines {
    minimum_frame_count: isize,
    minimum_duration: CmTime,
}

struct SegmentConfigState {
    duration: CmTime,
    frame_count: isize,
}

struct TrackPlanState {
    video_codec_type: Id,
    encoder_specification: Id,
    media_type: Id,
    segment_configurations: Vec<Id>,
    assembly_track_id: i32,
}

impl Drop for TrackPlanState {
    fn drop(&mut self) {
        counted::release(self.video_codec_type);
        counted::release(self.encoder_specification);
        counted::release(self.media_type);
        for item in self.segment_configurations.drain(..) {
            counted::release(item);
        }
    }
}

struct PlannedTask {
    track_plan: Id,
    generator_block: usize,
    track_progress: Id,
}

impl Drop for PlannedTask {
    fn drop(&mut self) {
        counted::release(self.track_plan);
        counted::release(self.track_progress);
        if self.generator_block != 0 {
            block_release(self.generator_block as *mut BlockHeader);
        }
    }
}

struct PlannerProgressState {
    overall_progress: Id,
    per_track: Vec<(Id, Id)>,
}

impl Drop for PlannerProgressState {
    fn drop(&mut self) {
        counted::release(self.overall_progress);
        for (plan, progress) in self.per_track.drain(..) {
            counted::release(plan);
            counted::release(progress);
        }
    }
}

struct PlannerState {
    temp_directory_url: Id,
    temp_directory_path: String,
    planned_tasks: Vec<PlannedTask>,
    planner_progress: Id,
    executing: bool,
}

impl Drop for PlannerState {
    fn drop(&mut self) {
        counted::release(self.temp_directory_url);
        counted::release(self.planner_progress);
        self.planned_tasks.clear();
    }
}

static SEGMENT_CONFIGS: Kind<SegmentConfigState> = Kind::new("AVPlannedSegmentConfiguration");
static TRACK_PLANS: Kind<TrackPlanState> = Kind::new("AVAssetTrackPlan");
static PLANNER_PROGRESS: Kind<Mutex<PlannerProgressState>> = Kind::new("AVAssetWritingPlannerProgress");
static PLANNERS: Kind<Mutex<PlannerState>> = Kind::new("AVAssetWritingPlanner");

/// Registers `AVAssetWritingPlanner`, `AVAssetWritingPlannerProgress`, `AVAssetTrackPlan`,
/// `AVAssetVideoTrackPlan`, `AVPlannedSegmentConfiguration`, `AVPlannedVideoSegmentConfiguration`,
/// and segment writing request classes.
pub(super) fn register() {
    SEGMENT_CONFIGS.define();
    methods(
        SEGMENT_CONFIGS.class(),
        &[
            ("initWithDuration:", config_init_duration as usize),
            ("duration", config_duration as usize),
            ("copyWithZone:", config_copy as usize),
        ],
    );

    let video_config = define_class(
        "AVPlannedVideoSegmentConfiguration",
        "AVPlannedSegmentConfiguration",
        OBJECT_SIZE_WITH_VALUE,
    );
    methods(
        video_config,
        &[
            ("initWithNumberOfFrames:duration:", config_init_video as usize),
            ("frameCount", config_frame_count as usize),
        ],
    );

    TRACK_PLANS.define();
    methods(
        TRACK_PLANS.class(),
        &[
            (
                "initWithMediaType:segmentConfigurations:assemblyTrackID:",
                track_plan_init as usize,
            ),
            ("mediaType", track_plan_media_type as usize),
            ("assemblyTrackID", track_plan_assembly_id as usize),
            ("segmentConfigurations", track_plan_configs as usize),
        ],
    );

    let video_plan = define_class("AVAssetVideoTrackPlan", "AVAssetTrackPlan", OBJECT_SIZE_WITH_VALUE);
    methods(
        video_plan,
        &[
            (
                "initWithVideoCodecType:encoderSpecification:mediaType:segmentConfigurations:assemblyTrackID:",
                video_plan_init as usize,
            ),
            ("videoCodecType", track_plan_codec_type as usize),
        ],
    );

    PLANNER_PROGRESS.define();
    methods(
        PLANNER_PROGRESS.class(),
        &[
            ("overallProgress", planner_progress_overall as usize),
            ("progressForTrack:", planner_progress_for_track as usize),
        ],
    );

    planning_requests::register();

    PLANNERS.define();
    let planner = PLANNERS.class();
    class_methods(
        planner,
        &[
            (
                "segmentBoundaryGuidelinesForVideoCodecType:videoEncoderSpecification:",
                planner_guidelines as usize,
            ),
            (
                "segmentBoundaryRecommendationsForVideoAVAssetTrack:minimumSegmentDuration:minimumSegmentFrameCount:",
                planner_recommendations as usize,
            ),
        ],
    );
    methods(
        planner,
        &[
            ("initWithDirectoryForTemporaryFiles:", planner_init as usize),
            ("planTrack:withSegmentsGeneratedBy:", planner_plan_track as usize),
            ("executePlanWithCompletionHandler:", planner_execute as usize),
            (
                "executePlanOnQueue:withCompletionHandler:",
                planner_execute_on_queue as usize,
            ),
            ("progress", planner_progress as usize),
        ],
    );
}

/// Writes an autoreleased `AVFoundationErrorDomain` error into `error` when non-null.
pub(super) fn set_error(error: *mut Id, message: &str) {
    if !error.is_null() {
        let created = extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, message);
        unsafe { *error = counted::autorelease(created) };
    }
}

fn make_progress_object(total_units: usize) -> Id {
    let class = runtime::class_named("NSProgress");
    if class == 0 {
        return 0;
    }
    let created = runtime::send(class, "progressWithTotalUnitCount:", &[total_units]);
    counted::retain(created)
}

extern "C" fn config_init_duration(this: Id, _: Sel, duration: CmTime) -> Id {
    if !duration.is_numeric() || duration.seconds() <= 0.0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "AVPlannedSegmentConfiguration duration must be numeric and positive".to_string(),
        );
        return 0;
    }
    SEGMENT_CONFIGS.adopt(
        this,
        SegmentConfigState {
            duration,
            frame_count: 0,
        },
    )
}

extern "C" fn config_init_video(this: Id, _: Sel, frame_count: isize, duration: CmTime) -> Id {
    if frame_count <= 0 || !duration.is_numeric() || duration.seconds() <= 0.0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "AVPlannedVideoSegmentConfiguration requires frameCount > 0 and a numeric positive duration".to_string(),
        );
        return 0;
    }
    SEGMENT_CONFIGS.adopt(this, SegmentConfigState { duration, frame_count })
}

extern "C" fn config_duration(this: Id, _: Sel) -> CmTime {
    SEGMENT_CONFIGS
        .value(this)
        .map_or(CmTime::INVALID, |state| state.duration)
}

extern "C" fn config_frame_count(this: Id, _: Sel) -> isize {
    SEGMENT_CONFIGS.value(this).map_or(0, |state| state.frame_count)
}

extern "C" fn config_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn track_plan_init(this: Id, _: Sel, media_type: Id, segment_configs: Id, assembly_track_id: i32) -> Id {
    video_plan_init(this, 0, 0, 0, media_type, segment_configs, assembly_track_id)
}

extern "C" fn video_plan_init(
    this: Id,
    _: Sel,
    codec_type: Id,
    encoder_specification: Id,
    media_type: Id,
    segment_configs: Id,
    assembly_track_id: i32,
) -> Id {
    let configs: Vec<Id> = collections::array_items(segment_configs)
        .into_iter()
        .map(counted::retain)
        .collect();
    TRACK_PLANS.adopt(
        this,
        TrackPlanState {
            video_codec_type: if codec_type != 0 {
                runtime::send(codec_type, "copy", &[])
            } else {
                string::make("avc1")
            },
            encoder_specification: if encoder_specification != 0 {
                runtime::send(encoder_specification, "copy", &[])
            } else {
                0
            },
            media_type: if media_type != 0 {
                runtime::send(media_type, "copy", &[])
            } else {
                string::make("vide")
            },
            segment_configurations: configs,
            assembly_track_id,
        },
    )
}

extern "C" fn track_plan_codec_type(this: Id, _: Sel) -> Id {
    TRACK_PLANS.value(this).map_or(0, |state| state.video_codec_type)
}

extern "C" fn track_plan_media_type(this: Id, _: Sel) -> Id {
    TRACK_PLANS.value(this).map_or(0, |state| state.media_type)
}

extern "C" fn track_plan_assembly_id(this: Id, _: Sel) -> i32 {
    TRACK_PLANS.value(this).map_or(0, |state| state.assembly_track_id)
}

extern "C" fn track_plan_configs(this: Id, _: Sel) -> Id {
    TRACK_PLANS.value(this).map_or_else(
        || collections::array_autoreleased(&[]),
        |state| collections::array_autoreleased(&state.segment_configurations),
    )
}

extern "C" fn planner_progress_overall(this: Id, _: Sel) -> Id {
    PLANNER_PROGRESS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .overall_progress
    })
}

extern "C" fn planner_progress_for_track(this: Id, _: Sel, track_plan: Id) -> Id {
    let Some(lock) = PLANNER_PROGRESS.value(this) else {
        return 0;
    };
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .per_track
        .iter()
        .find(|&&(plan, _)| plan == track_plan)
        .map(|&(_, progress)| progress)
        .unwrap_or(0)
}

extern "C" fn planner_guidelines(
    _: Class,
    _: Sel,
    codec_type: Id,
    _encoder_specification: Id,
) -> SegmentBoundaryGuidelines {
    let codec = string::get(codec_type);
    let supported = matches!(
        codec.as_str(),
        "avc1" | "hvc1" | "hev1" | "apcn" | "apch" | "apcs" | "apco" | "ap4h" | "av01"
    );
    if supported {
        SegmentBoundaryGuidelines {
            minimum_frame_count: 1,
            minimum_duration: CmTime::new(0, 1),
        }
    } else {
        SegmentBoundaryGuidelines {
            minimum_frame_count: 0,
            minimum_duration: CmTime {
                value: 0,
                timescale: 0,
                flags: TIME_VALID | TIME_POSITIVE_INFINITY,
                epoch: 0,
            },
        }
    }
}

extern "C" fn planner_recommendations(
    _: Class,
    _: Sel,
    track: Id,
    minimum_duration: CmTime,
    minimum_frame_count: isize,
) -> Id {
    if track == 0 {
        return collections::array_autoreleased(&[]);
    }
    let duration_seconds = if let Some((_, info)) = super::super::tracks::track_of(track) {
        if info.timescale > 0 {
            info.duration as f64 / f64::from(info.timescale)
        } else {
            0.0
        }
    } else {
        let range_selector = runtime::sel("timeRange");
        if let Some(implementation) = runtime::imp_for(track, range_selector) {
            let read_range: extern "C" fn(Id, Sel) -> CmTimeRange = unsafe { std::mem::transmute(implementation) };
            read_range(track, range_selector).duration.seconds().max(0.0)
        } else {
            0.0
        }
    };
    if duration_seconds <= 0.0 {
        return collections::array_autoreleased(&[]);
    }
    let frame_rate = 30.0f64;
    let min_from_duration = if minimum_duration.is_numeric() && minimum_duration.seconds() > 0.0 {
        minimum_duration.seconds()
    } else {
        1.0
    };
    let min_from_frames = if minimum_frame_count > 0 {
        minimum_frame_count as f64 / frame_rate
    } else {
        0.0
    };
    let segment_seconds = min_from_duration.max(min_from_frames).max(1.0 / frame_rate);
    let mut configs = Vec::new();
    let mut remaining = duration_seconds;
    while remaining > 1e-6 {
        let chunk = remaining.min(segment_seconds);
        let frames = (chunk * frame_rate).round().max(1.0) as isize;
        let allocated = runtime::alloc_instance(runtime::class_named("AVPlannedVideoSegmentConfiguration"));
        let config = config_init_video(allocated, 0, frames, time_from_seconds(chunk, 600));
        if config != 0 {
            configs.push(config);
        }
        remaining -= chunk;
    }
    let array = collections::array_autoreleased(&configs);
    for config in configs {
        counted::release(config);
    }
    array
}

extern "C" fn planner_init(this: Id, _: Sel, directory_url: Id) -> Id {
    if directory_url == 0 || !runtime::responds(directory_url, "path") {
        return 0;
    }
    let path = string::get(runtime::send(directory_url, "path", &[]));
    if path.is_empty() || std::fs::create_dir_all(&path).is_err() {
        return 0;
    }
    let overall_progress = make_progress_object(0);
    let planner_progress = PLANNER_PROGRESS.make(Mutex::new(PlannerProgressState {
        overall_progress,
        per_track: Vec::new(),
    }));
    PLANNERS.adopt(
        this,
        Mutex::new(PlannerState {
            temp_directory_url: counted::retain(directory_url),
            temp_directory_path: path,
            planned_tasks: Vec::new(),
            planner_progress,
            executing: false,
        }),
    )
}

extern "C" fn planner_progress(this: Id, _: Sel) -> Id {
    PLANNERS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planner_progress
    })
}

extern "C" fn planner_plan_track(this: Id, _: Sel, track_plan: Id, block: usize) {
    if track_plan == 0 || block == 0 {
        return;
    }
    let Some(lock) = PLANNERS.value(this) else {
        return;
    };
    let segment_count = TRACK_PLANS
        .value(track_plan)
        .map_or(0, |plan| plan.segment_configurations.len());
    let track_progress = make_progress_object(segment_count);
    let copied = block_copy(block as *mut BlockHeader) as usize;
    let progress_holder = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.executing {
            drop(state);
            counted::release(track_progress);
            if copied != 0 {
                block_release(copied as *mut BlockHeader);
            }
            return;
        }
        state.planned_tasks.push(PlannedTask {
            track_plan: counted::retain(track_plan),
            generator_block: copied,
            track_progress: counted::retain(track_progress),
        });
        state.planner_progress
    };
    if let Some(progress_lock) = PLANNER_PROGRESS.value(progress_holder) {
        let mut progress_state = progress_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        progress_state
            .per_track
            .push((counted::retain(track_plan), counted::retain(track_progress)));
        let total: usize = progress_state
            .per_track
            .iter()
            .filter_map(|&(plan, _)| TRACK_PLANS.value(plan).map(|entry| entry.segment_configurations.len()))
            .sum();
        if progress_state.overall_progress != 0 {
            runtime::send(progress_state.overall_progress, "setTotalUnitCount:", &[total]);
        }
    }
    counted::release(track_progress);
}

extern "C" fn planner_execute(this: Id, _: Sel, completion_handler: usize) {
    planner_execute_on_queue(this, 0, 0, completion_handler);
}

extern "C" fn planner_execute_on_queue(this: Id, _: Sel, queue: usize, completion_handler: usize) {
    let copied_completion = if completion_handler != 0 {
        block_copy(completion_handler as *mut BlockHeader) as usize
    } else {
        0
    };
    let Some(lock) = PLANNERS.value(this) else {
        let error = counted::autorelease(extras::error(
            ERROR_DOMAIN,
            ERROR_UNKNOWN,
            "Writing planner is not initialized",
        ));
        complete_plan_block(queue, copied_completion, 0, error);
        return;
    };
    let (temp_directory, overall_progress, steps) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.executing {
            drop(state);
            let error = counted::autorelease(extras::error(
                ERROR_DOMAIN,
                ERROR_UNKNOWN,
                "Writing planner is already executing",
            ));
            complete_plan_block(queue, copied_completion, 0, error);
            return;
        }
        state.executing = true;
        let overall = PLANNER_PROGRESS
            .value(state.planner_progress)
            .map_or(0, |progress_lock| {
                counted::retain(
                    progress_lock
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .overall_progress,
                )
            });
        let mut collected = Vec::new();
        for task in &state.planned_tasks {
            let Some(plan) = TRACK_PLANS.value(task.track_plan) else {
                continue;
            };
            let media_text = string::get(plan.media_type);
            let mut cursor_seconds = 0.0f64;
            for (index, &config) in plan.segment_configurations.iter().enumerate() {
                let duration = config_duration(config, 0);
                let frame_count = config_frame_count(config, 0);
                let scale = duration.timescale.max(600);
                let range = CmTimeRange {
                    start: time_from_seconds(cursor_seconds, scale),
                    duration,
                };
                cursor_seconds += duration.seconds().max(0.0);
                let copied_generator = block_copy(task.generator_block as *mut BlockHeader) as usize;
                collected.push(PendingStep {
                    track_plan: counted::retain(task.track_plan),
                    generator_block: copied_generator,
                    segment_index: index,
                    time_range: range,
                    frame_count,
                    media_type: media_text.clone(),
                    assembly_track_id: plan.assembly_track_id,
                    track_progress: counted::retain(task.track_progress),
                });
            }
        }
        (state.temp_directory_path.clone(), overall, collected)
    };
    let run = Arc::new(Mutex::new(ExecutionRun {
        temp_directory,
        pending_steps: steps,
        current_step: 0,
        finished_segments: Vec::new(),
        track_client_states: Vec::new(),
        overall_progress,
        completion_queue: queue,
        completion_block: copied_completion,
        completed: false,
    }));
    dispatch_next_step(run);
}
