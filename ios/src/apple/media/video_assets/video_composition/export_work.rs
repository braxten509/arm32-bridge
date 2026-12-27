//! The work of one export: reading frames and sound and handing them to the movie writer.
//!
//! Used by `super::export_session`, which starts it on its own thread.
//!
//! Uses `super::compositor`, the asset reader and writer classes, Video Toolbox streams, the
//! composed track times and `crate::apple::shared`.
//!
//! Main parts, in order: preset sizes and the job, `run_export`, then the picture and sound
//! loop, which takes one frame or one sound buffer at a time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::compositor::VideoCompositorSession;
use super::export_session::{set_session_compositor, set_session_progress, SUPPORTED_FILE_TYPES};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{self, time_from_seconds, CmTime, CmTimeRange};
use crate::apple::media::video_assets::compositions::{
    composition_duration_seconds, is_composition, resolve_composition_video_time,
};
use crate::apple::media::video_assets::tracks::asset_path;
use crate::apple::media::video_assets::{AUDIO, VIDEO};
use crate::apple::media::video_toolbox::{pixel_buffer_from_frame, VideoStream};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

const DEFAULT_TIMESCALE: i32 = 600;
/// `AVAssetReaderStatusFailed`.
const READER_FAILED: isize = 3;

fn preset_dimensions(preset: &str) -> Option<(usize, usize)> {
    match preset {
        "AVAssetExportPresetLowQuality" | "AVAssetExportPreset640x480" => Some((640, 480)),
        "AVAssetExportPresetMediumQuality" | "AVAssetExportPreset960x540" => Some((960, 540)),
        "AVAssetExportPreset1280x720" => Some((1280, 720)),
        "AVAssetExportPreset1920x1080" => Some((1920, 1080)),
        "AVAssetExportPreset3840x2160" => Some((3840, 2160)),
        _ => None,
    }
}

/// The length of an asset or composition in seconds, 0 when unknown.
pub(super) fn asset_duration_seconds(asset: Id) -> f64 {
    if is_composition(asset) {
        return composition_duration_seconds(asset);
    }
    if asset == 0 {
        return 0.0;
    }
    let selector = runtime::sel("duration");
    if let Some(implementation) = runtime::imp_for(asset, selector) {
        let query: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
        let seconds = query(asset, selector).seconds();
        if seconds.is_finite() && seconds > 0.0 {
            return seconds;
        }
    }
    0.0
}

/// Everything one export needs, retained for as long as its thread runs.
pub(super) struct ExportJob {
    pub(super) session: Id,
    pub(super) asset: Id,
    pub(super) preset: String,
    pub(super) output_url: Id,
    pub(super) output_file_type: Id,
    pub(super) video_composition: Id,
    pub(super) audio_mix: Id,
    pub(super) metadata: Id,
    pub(super) metadata_filter: Id,
    pub(super) time_range: CmTimeRange,
    pub(super) cancelled: Arc<AtomicBool>,
}

impl Drop for ExportJob {
    fn drop(&mut self) {
        counted::release(self.asset);
        counted::release(self.output_url);
        counted::release(self.output_file_type);
        counted::release(self.video_composition);
        counted::release(self.audio_mix);
        counted::release(self.metadata);
        counted::release(self.metadata_filter);
        counted::release(self.session);
    }
}

/// Writes the output file; the error text says why it could not.
pub(super) fn run_export(job: &ExportJob) -> Result<(), String> {
    if job.output_url == 0 {
        return Err("AVAssetExportSession requires outputURL".into());
    }
    let file_type = if job.output_file_type != 0 {
        counted::retain(job.output_file_type)
    } else if job.preset == "AVAssetExportPresetAppleM4A" {
        string::make("com.apple.m4a-audio")
    } else {
        string::make("public.mpeg-4")
    };
    let file_type_name = string::get(file_type);
    if !SUPPORTED_FILE_TYPES.contains(&file_type_name.as_str()) {
        counted::release(file_type);
        return Err(format!("Unsupported outputFileType '{file_type_name}'"));
    }

    let mut writer_error: Id = 0;
    let writer = runtime::send(
        runtime::alloc_instance(runtime::class_named("AVAssetWriter")),
        "initWithURL:fileType:error:",
        &[job.output_url, file_type, &mut writer_error as *mut Id as usize],
    );
    counted::release(file_type);
    if writer == 0 {
        return Err("Failed to create AVAssetWriter for export".into());
    }

    if job.metadata != 0 {
        let filtered = if job.metadata_filter != 0 {
            runtime::send(
                runtime::class_named("AVMetadataItem"),
                "metadataItemsFromArray:filteredByMetadataItemFilter:",
                &[job.metadata, job.metadata_filter],
            )
        } else {
            job.metadata
        };
        runtime::send(writer, "setMetadata:", &[filtered]);
    }

    let total_duration = asset_duration_seconds(job.asset);
    let start_seconds = if job.time_range.start.is_numeric() {
        job.time_range.start.seconds().max(0.0)
    } else {
        0.0
    };
    let end_seconds = if job.time_range.duration.is_numeric() && job.time_range.duration.seconds().is_finite() {
        (start_seconds + job.time_range.duration.seconds().max(0.0)).min(total_duration.max(start_seconds))
    } else {
        total_duration
    };
    let export_duration = (end_seconds - start_seconds).max(0.0);

    let audio_only = job.preset == "AVAssetExportPresetAppleM4A" || file_type_name == "com.apple.m4a-audio";
    let video_type = counted::autorelease(string::make(VIDEO));
    let audio_type = counted::autorelease(string::make(AUDIO));
    let video_tracks = collections::array_items(runtime::send(job.asset, "tracksWithMediaType:", &[video_type]));
    let audio_tracks = collections::array_items(runtime::send(job.asset, "tracksWithMediaType:", &[audio_type]));
    let has_video = !audio_only && (!video_tracks.is_empty() || job.video_composition != 0);
    let has_audio = !audio_tracks.is_empty();

    let mut compositor_session = if has_video && job.video_composition != 0 {
        let session = VideoCompositorSession::new(job.asset, job.video_composition, true, true)?;
        set_session_compositor(job.session, session.custom_compositor());
        Some(session)
    } else {
        None
    };

    let (video_width, video_height) = if let Some(session) = compositor_session.as_ref() {
        session.output_dimensions()?
    } else if let Some((width, height)) = preset_dimensions(&job.preset) {
        (width, height)
    } else {
        (640, 480)
    };

    let video_input;
    let pixel_adaptor;
    if has_video {
        let hevc = job.preset.contains("HEVC");
        let codec = string::make(if hevc { "hvc1" } else { "avc1" });
        let width_number = collections::number_int(video_width as i64);
        let height_number = collections::number_int(video_height as i64);
        let settings = collections::dictionary_from(&[
            (string::make("AVVideoCodecKey"), codec),
            (string::make("AVVideoWidthKey"), width_number),
            (string::make("AVVideoHeightKey"), height_number),
        ]);
        video_input = runtime::send(
            runtime::alloc_instance(runtime::class_named("AVAssetWriterInput")),
            "initWithMediaType:outputSettings:",
            &[video_type, settings],
        );
        counted::release(settings);
        pixel_adaptor = runtime::send(
            runtime::alloc_instance(runtime::class_named("AVAssetWriterInputPixelBufferAdaptor")),
            "initWithAssetWriterInput:sourcePixelBufferAttributes:",
            &[video_input, 0],
        );
        runtime::send(writer, "addInput:", &[video_input]);
    } else {
        video_input = 0;
        pixel_adaptor = 0;
    }

    let audio_input = if has_audio {
        let settings = collections::dictionary_from(&[
            (
                string::make("AVFormatIDKey"),
                collections::number_int(i64::from(u32::from_be_bytes(*b"aac "))),
            ),
            (string::make("AVSampleRateKey"), collections::number_float(44_100.0)),
            (string::make("AVNumberOfChannelsKey"), collections::number_int(2)),
        ]);
        let input = runtime::send(
            runtime::alloc_instance(runtime::class_named("AVAssetWriterInput")),
            "initWithMediaType:outputSettings:",
            &[audio_type, settings],
        );
        counted::release(settings);
        runtime::send(writer, "addInput:", &[input]);
        input
    } else {
        0
    };

    let started = runtime::send(writer, "startWriting", &[]) & 0xFF != 0;
    if !started {
        counted::release(pixel_adaptor);
        counted::release(video_input);
        counted::release(audio_input);
        counted::release(writer);
        return Err("AVAssetWriter failed to start writing".into());
    }
    let start_cm = CmTime::new(0, DEFAULT_TIMESCALE);
    let session_selector = runtime::sel("startSessionAtSourceTime:");
    if let Some(implementation) = runtime::imp_for(writer, session_selector) {
        let start_session: extern "C" fn(Id, Sel, CmTime) = unsafe { std::mem::transmute(implementation) };
        start_session(writer, session_selector, start_cm);
    }

    let export_result = export_media_tracks(
        job,
        &mut compositor_session,
        pixel_adaptor,
        audio_input,
        &audio_tracks,
        start_seconds,
        end_seconds,
        export_duration,
    );

    if video_input != 0 {
        runtime::send(video_input, "markAsFinished", &[]);
    }
    if audio_input != 0 {
        runtime::send(audio_input, "markAsFinished", &[]);
    }

    let result = match export_result {
        Ok(()) => {
            if job.cancelled.load(Ordering::Acquire) {
                runtime::send(writer, "cancelWriting", &[]);
                Err("Export cancelled".into())
            } else if runtime::send(writer, "finishWriting", &[]) & 0xFF != 0 {
                set_session_progress(job.session, 1.0);
                Ok(())
            } else {
                Err("AVAssetWriter failed to finish writing".into())
            }
        }
        Err(reason) => {
            runtime::send(writer, "cancelWriting", &[]);
            Err(reason)
        }
    };
    counted::release(pixel_adaptor);
    counted::release(video_input);
    counted::release(audio_input);
    counted::release(writer);
    result
}

#[allow(clippy::too_many_arguments)]
fn export_media_tracks(
    job: &ExportJob,
    compositor_session: &mut Option<VideoCompositorSession>,
    pixel_adaptor: Id,
    audio_input: Id,
    audio_tracks: &[Id],
    start_seconds: f64,
    end_seconds: f64,
    export_duration: f64,
) -> Result<(), String> {
    if pixel_adaptor != 0 && export_duration > 0.0 {
        let append_selector = runtime::sel("appendPixelBuffer:withPresentationTime:");
        let append_imp = runtime::imp_for(pixel_adaptor, append_selector)
            .ok_or_else(|| "Pixel buffer adaptor missing append method".to_string())?;
        let append: extern "C" fn(Id, Sel, Id, CmTime) -> bool = unsafe { std::mem::transmute(append_imp) };

        if let Some(session) = compositor_session.as_mut() {
            let step = session.frame_duration_seconds();
            let mut cursor = start_seconds;
            while cursor < end_seconds - 1e-4 {
                if job.cancelled.load(Ordering::Acquire) {
                    return Ok(());
                }
                let buffer = session.render_pixel_buffer(cursor)?;
                let pts = time_from_seconds((cursor - start_seconds).max(0.0), DEFAULT_TIMESCALE);
                let ok = append(pixel_adaptor, append_selector, buffer, pts);
                core_video::released(buffer);
                if !ok {
                    return Err("Failed appending composed video frame".into());
                }
                set_session_progress(job.session, ((cursor - start_seconds) / export_duration) as f32 * 0.7);
                cursor += step;
            }
        } else if is_composition(job.asset) {
            let step = 1.0 / 30.0;
            let mut streams: std::collections::HashMap<(String, Option<i32>), VideoStream> =
                std::collections::HashMap::new();
            let mut cursor = start_seconds;
            while cursor < end_seconds - 1e-4 {
                if job.cancelled.load(Ordering::Acquire) {
                    return Ok(());
                }
                if let Some(Some((path, track_id, source_time))) = resolve_composition_video_time(job.asset, cursor) {
                    let wanted = (track_id > 0).then_some(track_id);
                    let key = (path.clone(), wanted);
                    if let std::collections::hash_map::Entry::Vacant(slot) = streams.entry(key.clone()) {
                        slot.insert(VideoStream::open(&path, wanted, true)?);
                    }
                    if let Some(stream) = streams.get_mut(&key) {
                        if let Some((frame, _)) = stream.frame_at_seconds(source_time) {
                            if let Some(buffer) = pixel_buffer_from_frame(&frame, core_video::FORMAT_BGRA) {
                                let pts = time_from_seconds((cursor - start_seconds).max(0.0), DEFAULT_TIMESCALE);
                                let ok = append(pixel_adaptor, append_selector, buffer, pts);
                                core_video::released(buffer);
                                if !ok {
                                    return Err("Failed appending a video frame".into());
                                }
                            }
                        }
                    }
                }
                set_session_progress(job.session, ((cursor - start_seconds) / export_duration) as f32 * 0.7);
                cursor += step;
            }
        } else if let Some(path) = asset_path(job.asset) {
            let mut stream = VideoStream::open(&path, None, true)?;
            if start_seconds > 0.0 {
                stream.seek_to_keyframe_before(start_seconds);
            }
            while let Some((frame, pts, _)) = stream.next_decoded_frame() {
                if job.cancelled.load(Ordering::Acquire) {
                    return Ok(());
                }
                let seconds = pts.seconds();
                if seconds + 1e-4 < start_seconds {
                    continue;
                }
                if seconds >= end_seconds {
                    break;
                }
                if let Some(buffer) = pixel_buffer_from_frame(&frame, core_video::FORMAT_BGRA) {
                    let shifted = time_from_seconds((seconds - start_seconds).max(0.0), DEFAULT_TIMESCALE);
                    let ok = append(pixel_adaptor, append_selector, buffer, shifted);
                    core_video::released(buffer);
                    if !ok {
                        return Err("Failed appending a video frame".into());
                    }
                }
                set_session_progress(job.session, ((seconds - start_seconds) / export_duration) as f32 * 0.7);
            }
        }
    }

    if audio_input != 0 && !audio_tracks.is_empty() {
        let mut reader_error: Id = 0;
        let reader = runtime::send(
            runtime::alloc_instance(runtime::class_named("AVAssetReader")),
            "initWithAsset:error:",
            &[job.asset, &mut reader_error as *mut Id as usize],
        );
        if reader == 0 {
            return Err("The sound could not be read".into());
        }
        if start_seconds > 0.0 || end_seconds.is_finite() {
            let range_selector = runtime::sel("setTimeRange:");
            if let Some(implementation) = runtime::imp_for(reader, range_selector) {
                let set_range: extern "C" fn(Id, Sel, CmTimeRange) = unsafe { std::mem::transmute(implementation) };
                set_range(
                    reader,
                    range_selector,
                    CmTimeRange {
                        start: time_from_seconds(start_seconds, DEFAULT_TIMESCALE),
                        duration: time_from_seconds(export_duration, DEFAULT_TIMESCALE),
                    },
                );
            }
        }
        let pcm_settings = collections::dictionary_from(&[
            (
                string::make("AVFormatIDKey"),
                collections::number_int(i64::from(u32::from_be_bytes(*b"lpcm"))),
            ),
            (string::make("AVSampleRateKey"), collections::number_float(44_100.0)),
            (string::make("AVNumberOfChannelsKey"), collections::number_int(2)),
            (string::make("AVLinearPCMBitDepthKey"), collections::number_int(16)),
            (string::make("AVLinearPCMIsFloatKey"), collections::number_bool(false)),
            (
                string::make("AVLinearPCMIsBigEndianKey"),
                collections::number_bool(false),
            ),
        ]);
        let tracks_array = collections::array_autoreleased(audio_tracks);
        let output = runtime::send(
            runtime::alloc_instance(runtime::class_named("AVAssetReaderAudioMixOutput")),
            "initWithAudioTracks:audioSettings:",
            &[tracks_array, pcm_settings],
        );
        counted::release(pcm_settings);
        if job.audio_mix != 0 {
            runtime::send(output, "setAudioMix:", &[job.audio_mix]);
        }
        runtime::send(reader, "addOutput:", &[output]);
        let mut failure = None;
        if runtime::send(reader, "startReading", &[]) & 0xFF == 0 {
            failure = Some("The sound could not be read");
        } else {
            loop {
                if job.cancelled.load(Ordering::Acquire) {
                    runtime::send(reader, "cancelReading", &[]);
                    break;
                }
                let sample = runtime::send(output, "copyNextSampleBuffer", &[]);
                if sample == 0 {
                    // Running out and breaking off look alike here.
                    if runtime::send(reader, "status", &[]) as isize == READER_FAILED {
                        failure = Some("Reading the sound broke off");
                    }
                    break;
                }
                let taken = runtime::send(audio_input, "appendSampleBuffer:", &[sample]) & 0xFF != 0;
                core_video::released(sample);
                if !taken {
                    failure = Some("Failed appending sound");
                    break;
                }
            }
        }
        counted::release(output);
        counted::release(reader);
        if let Some(reason) = failure {
            return Err(reason.into());
        }
        set_session_progress(job.session, 0.95);
    }
    Ok(())
}
