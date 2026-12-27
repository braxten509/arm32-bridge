//! `AVAssetExportSession`: writes assets and compositions to MP4, MOV and M4A files.
//!
//! With `AVVideoComposition`, the Core Animation tool, `AVAudioMix` and metadata filtering.
//!
//! Used by `super::register` to transcode video/audio through `AVAssetWriter` + `VideoCompositorSession`
//! on a background thread while updating `status` and `progress` and invoking completion blocks on
//! the main run loop.
//!
//! Uses `super::{export_work, export_settings}`, Foundation values, the run loop,
//! `crate::apple::shared` and the runtime.
//!
//! Main parts, in order: constants and state, `register`, making a session and starting its
//! export. The writing is in `super::export_work`, the properties in `super::export_settings`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::export_settings::*;
use super::export_work::{run_export, ExportJob};
use crate::apple::core_data::{run_loop, string};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::media::video_assets::{ERROR_DOMAIN, ERROR_UNKNOWN};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const STATUS_UNKNOWN: isize = 0;
pub(super) const STATUS_WAITING: isize = 1;
pub(super) const STATUS_EXPORTING: isize = 2;
const STATUS_COMPLETED: isize = 3;
const STATUS_FAILED: isize = 4;
pub(super) const STATUS_CANCELLED: isize = 5;
const DEFAULT_TIMESCALE: i32 = 600;

pub(super) const SUPPORTED_PRESETS: &[&str] = &[
    "AVAssetExportPresetLowQuality",
    "AVAssetExportPresetMediumQuality",
    "AVAssetExportPresetHighestQuality",
    "AVAssetExportPreset640x480",
    "AVAssetExportPreset960x540",
    "AVAssetExportPreset1280x720",
    "AVAssetExportPreset1920x1080",
    "AVAssetExportPreset3840x2160",
    "AVAssetExportPresetHEVCHighestQuality",
    "AVAssetExportPresetAppleM4A",
    "AVAssetExportPresetPassthrough",
];

pub(super) const SUPPORTED_FILE_TYPES: &[&str] = &[
    "com.apple.quicktime-movie",
    "public.mpeg-4",
    "com.apple.m4v-video",
    "com.apple.m4a-audio",
];

pub(super) struct ExportState {
    pub(super) asset: Id,
    pub(super) preset_name: Id,
    pub(super) output_url: Id,
    pub(super) output_file_type: Id,
    pub(super) should_optimize_for_network_use: bool,
    pub(super) video_composition: Id,
    pub(super) custom_compositor: Id,
    pub(super) audio_mix: Id,
    pub(super) metadata: Id,
    pub(super) metadata_item_filter: Id,
    pub(super) time_range: CmTimeRange,
    pub(super) file_length_limit: i64,
    pub(super) directory_for_temporary_files: Id,
    pub(super) audio_time_pitch_algorithm: Id,
    pub(super) status: isize,
    pub(super) error: Id,
    pub(super) progress: f32,
    pub(super) cancelled: Arc<AtomicBool>,
}

impl Drop for ExportState {
    fn drop(&mut self) {
        counted::release(self.asset);
        counted::release(self.preset_name);
        counted::release(self.output_url);
        counted::release(self.output_file_type);
        counted::release(self.video_composition);
        counted::release(self.custom_compositor);
        counted::release(self.audio_mix);
        counted::release(self.metadata);
        counted::release(self.metadata_item_filter);
        counted::release(self.directory_for_temporary_files);
        counted::release(self.audio_time_pitch_algorithm);
        counted::release(self.error);
    }
}

pub(super) static SESSIONS: Kind<Mutex<ExportState>> = Kind::new("AVAssetExportSession");

/// Registers `AVAssetExportSession` with real MP4/MOV/M4A export via `AVAssetWriter`.
pub(super) fn register() {
    SESSIONS.define();
    let class = SESSIONS.class();
    class_methods(
        class,
        &[
            ("exportSessionWithAsset:presetName:", session_make as usize),
            ("allExportPresets", session_all_presets as usize),
            ("exportPresetsCompatibleWithAsset:", session_compatible_presets as usize),
            (
                "determineCompatibilityOfExportPreset:withAsset:outputFileType:completionHandler:",
                session_determine_compat as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("initWithAsset:presetName:", session_init as usize),
            ("asset", session_asset as usize),
            ("presetName", session_preset as usize),
            ("outputURL", session_output_url as usize),
            ("setOutputURL:", session_set_output_url as usize),
            ("outputFileType", session_output_file_type as usize),
            ("setOutputFileType:", session_set_output_file_type as usize),
            ("supportedFileTypes", session_supported_file_types as usize),
            (
                "determineCompatibleFileTypesWithCompletionHandler:",
                session_determine_file_types as usize,
            ),
            ("shouldOptimizeForNetworkUse", session_optimize_network as usize),
            ("setShouldOptimizeForNetworkUse:", session_set_optimize_network as usize),
            ("videoComposition", session_video_composition as usize),
            ("setVideoComposition:", session_set_video_composition as usize),
            ("customVideoCompositor", session_custom_compositor as usize),
            ("audioMix", session_audio_mix as usize),
            ("setAudioMix:", session_set_audio_mix as usize),
            ("metadata", session_metadata as usize),
            ("setMetadata:", session_set_metadata as usize),
            ("metadataItemFilter", session_metadata_filter as usize),
            ("setMetadataItemFilter:", session_set_metadata_filter as usize),
            ("timeRange", session_time_range as usize),
            ("setTimeRange:", session_set_time_range as usize),
            ("fileLengthLimit", session_file_length_limit as usize),
            ("setFileLengthLimit:", session_set_file_length_limit as usize),
            ("directoryForTemporaryFiles", session_temporary_directory as usize),
            (
                "setDirectoryForTemporaryFiles:",
                session_set_temporary_directory as usize,
            ),
            ("audioTimePitchAlgorithm", session_pitch_algorithm as usize),
            ("setAudioTimePitchAlgorithm:", session_set_pitch_algorithm as usize),
            ("status", session_status as usize),
            ("error", session_error as usize),
            ("progress", session_progress as usize),
            ("maxDuration", session_max_duration as usize),
            ("estimatedOutputFileLength", session_estimated_length as usize),
            (
                "estimateMaximumDurationWithCompletionHandler:",
                session_estimate_max_duration as usize,
            ),
            (
                "estimateOutputFileLengthWithCompletionHandler:",
                session_estimate_length_async as usize,
            ),
            (
                "exportAsynchronouslyWithCompletionHandler:",
                session_export_async as usize,
            ),
            ("cancelExport", session_cancel as usize),
        ],
    );
}

/// Moves the progress shown for a running export.
pub(super) fn set_session_progress(session: Id, progress: f32) {
    if let Some(lock) = SESSIONS.value(session) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).progress = progress.clamp(0.0, 1.0);
    }
}

/// Keeps the custom compositor of a running export for `customVideoCompositor`.
pub(super) fn set_session_compositor(session: Id, compositor: Id) {
    if compositor == 0 {
        return;
    }
    let Some(lock) = SESSIONS.value(session) else {
        return;
    };
    let old = std::mem::replace(
        &mut lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .custom_compositor,
        counted::retain(compositor),
    );
    counted::release(old);
}

extern "C" fn session_make(class: Class, _: Sel, asset: Id, preset: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(session_init(instance, 0, asset, preset))
}

extern "C" fn session_init(this: Id, _: Sel, asset: Id, preset: Id) -> Id {
    if asset == 0 || preset == 0 {
        counted::release(this);
        return 0;
    }
    let copied_preset = runtime::send(preset, "copy", &[]);
    SESSIONS.adopt(
        this,
        Mutex::new(ExportState {
            asset: counted::retain(asset),
            preset_name: copied_preset,
            output_url: 0,
            output_file_type: 0,
            should_optimize_for_network_use: false,
            video_composition: 0,
            custom_compositor: 0,
            audio_mix: 0,
            metadata: 0,
            metadata_item_filter: 0,
            time_range: CmTimeRange {
                start: CmTime::new(0, DEFAULT_TIMESCALE),
                duration: CmTime::POSITIVE_INFINITY,
            },
            file_length_limit: 0,
            directory_for_temporary_files: 0,
            audio_time_pitch_algorithm: 0,
            status: STATUS_UNKNOWN,
            error: 0,
            progress: 0.0,
            cancelled: Arc::new(AtomicBool::new(false)),
        }),
    )
}

extern "C" fn session_export_async(this: Id, _: Sel, completion: usize) {
    let Some(lock) = SESSIONS.value(this) else {
        done_blocks::tell(completion, &[]);
        return;
    };
    let job = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.status = STATUS_EXPORTING;
        state.progress = 0.0;
        let old_error = std::mem::replace(&mut state.error, 0);
        counted::release(old_error);
        state.cancelled.store(false, Ordering::Release);
        ExportJob {
            session: counted::retain(this),
            asset: counted::retain(state.asset),
            preset: string::get(state.preset_name),
            output_url: counted::retain(state.output_url),
            output_file_type: counted::retain(state.output_file_type),
            video_composition: counted::retain(state.video_composition),
            audio_mix: counted::retain(state.audio_mix),
            metadata: counted::retain(state.metadata),
            metadata_filter: counted::retain(state.metadata_item_filter),
            time_range: state.time_range,
            cancelled: Arc::clone(&state.cancelled),
        }
    };
    let done = done_blocks::DoneBlock::new(completion, &[]);
    let spawned = std::thread::Builder::new().name("ios-av-export".into()).spawn(move || {
        let outcome = run_export(&job);
        let session_id = counted::retain(job.session);
        let was_cancelled = job.cancelled.load(Ordering::Acquire);
        drop(job);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if let Some(session_lock) = SESSIONS.value(session_id) {
                let mut state = session_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if was_cancelled {
                    state.status = STATUS_CANCELLED;
                } else {
                    match outcome {
                        Ok(()) => {
                            state.status = STATUS_COMPLETED;
                            state.progress = 1.0;
                        }
                        Err(reason) => {
                            state.status = STATUS_FAILED;
                            let old_error = std::mem::replace(
                                &mut state.error,
                                extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, &reason),
                            );
                            counted::release(old_error);
                        }
                    }
                }
            }
            if let Some(done_block) = done {
                done_block.give(&[]);
            }
            counted::release(session_id);
        })));
    });
    if spawned.is_err() {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.status = STATUS_FAILED;
        let old_error = std::mem::replace(
            &mut state.error,
            extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, "Could not start export worker thread"),
        );
        counted::release(old_error);
        // The game's handler may ask the session things.
        drop(state);
        done_blocks::tell(completion, &[]);
    }
}
