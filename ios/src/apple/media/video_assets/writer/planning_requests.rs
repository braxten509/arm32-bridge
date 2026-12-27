//! `AVPlannedSegmentWritingRequest`, `AVPlannedVideoSegmentWritingRequest`, and step execution.
//!
//! Used by `super::planning` to drive each planned segment's generator block, create resumable
//! `AVAssetWriterInput` or `VTCompressionSession` instances, pass saved client state to the next
//! segment, and assemble finished segments into an `AVMutableComposition`.
//!
//! Uses `super::planning::set_error`, `crate::apple::core_data`, `crate::apple::media::core_video`,
//! `crate::apple::services::extras`, `crate::apple::shared`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: execution state types, `register`, step dispatch and composition assembly,
//! and writing request Objective-C handlers.

use std::sync::{Arc, Mutex};

use super::super::{ERROR_DOMAIN, ERROR_UNKNOWN};
use super::planning::set_error;
pub(super) use super::planning_assembly::complete_plan_block;
use super::planning_assembly::{finish_execution_with_composition, FinishedSegment};
use crate::apple::core_data::{data, run_loop, string};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols;

const OBJECT_SIZE_WITH_VALUE: usize = 16;
const MP4_FILE_TYPE: &str = "public.mpeg-4";

pub(super) struct PendingStep {
    pub(super) track_plan: Id,
    pub(super) generator_block: usize,
    pub(super) segment_index: usize,
    pub(super) time_range: CmTimeRange,
    pub(super) frame_count: isize,
    pub(super) media_type: String,
    pub(super) assembly_track_id: i32,
    pub(super) track_progress: Id,
}

impl Drop for PendingStep {
    fn drop(&mut self) {
        counted::release(self.track_plan);
        counted::release(self.track_progress);
        if self.generator_block != 0 {
            block_release(self.generator_block as *mut BlockHeader);
        }
    }
}

pub(super) struct ExecutionRun {
    pub(super) temp_directory: String,
    pub(super) pending_steps: Vec<PendingStep>,
    pub(super) current_step: usize,
    pub(super) finished_segments: Vec<FinishedSegment>,
    pub(super) track_client_states: Vec<(Id, Id)>,
    pub(super) overall_progress: Id,
    pub(super) completion_queue: usize,
    pub(super) completion_block: usize,
    pub(super) completed: bool,
}

impl Drop for ExecutionRun {
    fn drop(&mut self) {
        self.pending_steps.clear();
        for (plan, state_data) in self.track_client_states.drain(..) {
            counted::release(plan);
            counted::release(state_data);
        }
        counted::release(self.overall_progress);
        if self.completion_block != 0 {
            block_release(self.completion_block as *mut BlockHeader);
        }
    }
}

struct WritingRequestState {
    run: Arc<Mutex<ExecutionRun>>,
    track_plan: Id,
    time_range: CmTimeRange,
    frame_count: isize,
    client_state_to_restore: Id,
    segment_path: String,
    segment_url: Id,
    media_type: String,
    assembly_track_id: i32,
    progress: Id,
    track_progress: Id,
    writer: Id,
    input: Id,
    used_compression_session: bool,
    finished: bool,
}

impl Drop for WritingRequestState {
    fn drop(&mut self) {
        counted::release(self.track_plan);
        counted::release(self.client_state_to_restore);
        counted::release(self.segment_url);
        counted::release(self.progress);
        counted::release(self.track_progress);
        counted::release(self.writer);
        counted::release(self.input);
    }
}

static WRITING_REQUESTS: Kind<Mutex<WritingRequestState>> = Kind::new("AVPlannedSegmentWritingRequest");

/// Registers `AVPlannedSegmentWritingRequest` and `AVPlannedVideoSegmentWritingRequest`.
pub(super) fn register() {
    WRITING_REQUESTS.define();
    methods(
        WRITING_REQUESTS.class(),
        &[
            ("assemblyTrackID", request_assembly_track_id as usize),
            ("timeRange", request_time_range as usize),
            ("segmentFileOutputURL", request_segment_url as usize),
            ("clientStateToRestore", request_client_state as usize),
            ("progress", request_progress as usize),
            ("finish", request_finish as usize),
            ("finishWithClientState:", request_finish_with_state as usize),
            ("finishWithError:", request_finish_with_error as usize),
            ("cancel", request_cancel as usize),
        ],
    );

    let video_request = define_class(
        "AVPlannedVideoSegmentWritingRequest",
        "AVPlannedSegmentWritingRequest",
        OBJECT_SIZE_WITH_VALUE,
    );
    methods(
        video_request,
        &[
            ("frameCount", request_frame_count as usize),
            (
                "resumableAssetWriterInputWithMediaType:outputSettings:sourceFormatHint:returningError:",
                request_make_writer_input as usize,
            ),
            (
                "createResumableCompressionSessionWithAllocator:width:height:codecType:encoderSpecification:sourceImageBufferAttributes:compressedDataAllocator:outputCallback:outputCallbackRefCon:returningError:",
                request_make_compression_session as usize,
            ),
        ],
    );
}

/// Dispatches the next pending segment request or assembles the final composition when done.
pub(super) fn dispatch_next_step(run: Arc<Mutex<ExecutionRun>>) {
    let next_item = {
        let mut state = run.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.completed {
            return;
        }
        if state.current_step >= state.pending_steps.len() {
            state.completed = true;
            let completion = state.completion_block;
            let queue = state.completion_queue;
            state.completion_block = 0;
            let finished = std::mem::take(&mut state.finished_segments);
            drop(state);
            finish_execution_with_composition(finished, queue, completion);
            return;
        }
        let step_index = state.current_step;
        let step = &state.pending_steps[step_index];
        let segment_path = format!(
            "{}/segment_track{}_{}.mp4",
            state.temp_directory, step.assembly_track_id, step.segment_index
        );
        let restored_state = state
            .track_client_states
            .iter()
            .find(|&&(plan, _)| plan == step.track_plan)
            .map(|&(_, state_data)| counted::retain(state_data))
            .unwrap_or(0);
        let copied_block = block_copy(step.generator_block as *mut BlockHeader) as usize;
        (
            counted::retain(step.track_plan),
            copied_block,
            step.time_range,
            step.frame_count,
            restored_state,
            segment_path,
            step.media_type.clone(),
            step.assembly_track_id,
            counted::retain(step.track_progress),
        )
    };

    let (
        track_plan,
        block,
        time_range,
        frame_count,
        client_state_to_restore,
        segment_path,
        media_type,
        assembly_track_id,
        track_progress,
    ) = next_item;
    let path_text = counted::autorelease(string::make(&segment_path));
    let segment_url = counted::retain(runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[path_text],
    ));
    let progress_class = runtime::class_named("NSProgress");
    let segment_progress = if progress_class != 0 {
        counted::retain(runtime::send(progress_class, "progressWithTotalUnitCount:", &[1]))
    } else {
        0
    };
    let request = runtime::alloc_instance(runtime::class_named("AVPlannedVideoSegmentWritingRequest"));
    WRITING_REQUESTS.adopt(
        request,
        Mutex::new(WritingRequestState {
            run,
            track_plan,
            time_range,
            frame_count,
            client_state_to_restore,
            segment_path,
            segment_url,
            media_type,
            assembly_track_id,
            progress: segment_progress,
            track_progress,
            writer: 0,
            input: 0,
            used_compression_session: false,
            finished: false,
        }),
    );

    if block != 0 {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
        call(block, request);
        block_release(block as *mut BlockHeader);
    }
    counted::release(request);
}

fn finish_request(this: Id, next_client_state: Option<Id>, failure: Option<Id>, cancelled: bool) {
    let Some(lock) = WRITING_REQUESTS.value(this) else {
        return;
    };
    let extracted = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.finished {
            return;
        }
        state.finished = true;
        let writer = std::mem::replace(&mut state.writer, 0);
        let input = std::mem::replace(&mut state.input, 0);
        (
            state.run.clone(),
            counted::retain(state.track_plan),
            writer,
            input,
            counted::retain(state.progress),
            counted::retain(state.track_progress),
            state.assembly_track_id,
            state.media_type.clone(),
            state.time_range,
            state.segment_path.clone(),
        )
    };
    let (
        run,
        track_plan,
        writer,
        input,
        segment_progress,
        track_progress,
        assembly_track_id,
        media_type,
        time_range,
        segment_path,
    ) = extracted;
    let mut has_written_file = false;
    let mut effective_failure = failure;
    if writer != 0 {
        if input != 0 {
            runtime::send(input, "markAsFinished", &[]);
        }
        if effective_failure.is_some() || cancelled {
            runtime::send(writer, "cancelWriting", &[]);
        } else {
            let finished_ok = runtime::send(writer, "finishWriting", &[]) & 0xFF != 0;
            if finished_ok {
                has_written_file = true;
            } else {
                let writer_error = runtime::send(writer, "error", &[]);
                effective_failure = Some(if writer_error != 0 {
                    writer_error
                } else {
                    counted::autorelease(extras::error(
                        ERROR_DOMAIN,
                        ERROR_UNKNOWN,
                        "Segment asset writer failed to finish writing",
                    ))
                });
            }
        }
        counted::release(input);
        counted::release(writer);
    } else if effective_failure.is_none() && !cancelled {
        has_written_file = std::fs::metadata(&segment_path).is_ok_and(|meta| meta.len() > 0);
    }
    if segment_progress != 0 {
        runtime::send(segment_progress, "setCompletedUnitCount:", &[1]);
        counted::release(segment_progress);
    }
    if effective_failure.is_some() || cancelled {
        counted::release(track_plan);
        counted::release(track_progress);
        let (queue, completion) = {
            let mut run_state = run.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if run_state.completed {
                return;
            }
            run_state.completed = true;
            let block = run_state.completion_block;
            run_state.completion_block = 0;
            (run_state.completion_queue, block)
        };
        let error_object = effective_failure.unwrap_or_else(|| {
            counted::autorelease(extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, "Writing plan was cancelled"))
        });
        complete_plan_block(queue, completion, 0, error_object);
        return;
    }
    let copied_state = next_client_state
        .filter(|&value| value != 0 && data::is_data(value))
        .map(|value| data::make(&data::bytes(value)));
    let (overall_progress, completed_overall) = {
        let mut run_state = run.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state_data) = copied_state {
            if let Some(existing) = run_state
                .track_client_states
                .iter_mut()
                .find(|(plan, _)| *plan == track_plan)
            {
                let old = std::mem::replace(&mut existing.1, state_data);
                counted::release(old);
            } else {
                run_state
                    .track_client_states
                    .push((counted::retain(track_plan), state_data));
            }
        }
        run_state.finished_segments.push(FinishedSegment {
            assembly_track_id,
            media_type,
            time_range,
            segment_path,
            has_written_file,
        });
        run_state.current_step += 1;
        (counted::retain(run_state.overall_progress), run_state.current_step)
    };
    if track_progress != 0 {
        let done = runtime::send(track_progress, "completedUnitCount", &[]) + 1;
        runtime::send(track_progress, "setCompletedUnitCount:", &[done]);
        counted::release(track_progress);
    }
    if overall_progress != 0 {
        runtime::send(overall_progress, "setCompletedUnitCount:", &[completed_overall]);
        counted::release(overall_progress);
    }
    counted::release(track_plan);
    run_loop::post(run_loop::Work::Native(Box::new(move || dispatch_next_step(run))));
}

extern "C" fn request_assembly_track_id(this: Id, _: Sel) -> i32 {
    WRITING_REQUESTS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .assembly_track_id
    })
}

extern "C" fn request_time_range(this: Id, _: Sel) -> CmTimeRange {
    WRITING_REQUESTS.value(this).map_or_else(CmTimeRange::default, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).time_range
    })
}

extern "C" fn request_frame_count(this: Id, _: Sel) -> isize {
    WRITING_REQUESTS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).frame_count
    })
}

extern "C" fn request_segment_url(this: Id, _: Sel) -> Id {
    WRITING_REQUESTS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).segment_url
    })
}

extern "C" fn request_client_state(this: Id, _: Sel) -> Id {
    WRITING_REQUESTS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .client_state_to_restore
    })
}

extern "C" fn request_progress(this: Id, _: Sel) -> Id {
    WRITING_REQUESTS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).progress
    })
}

extern "C" fn request_finish(this: Id, _: Sel) {
    finish_request(this, None, None, false);
}

extern "C" fn request_finish_with_state(this: Id, _: Sel, state_data: Id) {
    finish_request(this, Some(state_data), None, false);
}

extern "C" fn request_finish_with_error(this: Id, _: Sel, error: Id) {
    finish_request(this, None, Some(error), false);
}

extern "C" fn request_cancel(this: Id, _: Sel) {
    finish_request(this, None, None, true);
}

extern "C" fn request_make_writer_input(
    this: Id,
    _: Sel,
    media_type: Id,
    output_settings: Id,
    format_hint: Id,
    error: *mut Id,
) -> Id {
    let Some(lock) = WRITING_REQUESTS.value(this) else {
        set_error(error, "Segment writing request is not initialized");
        return 0;
    };
    let (segment_url, start_time) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.used_compression_session {
            set_error(error, "Segment request already created a compression session");
            return 0;
        }
        if state.input != 0 {
            return state.input;
        }
        (counted::retain(state.segment_url), state.time_range.start)
    };
    let file_type = counted::autorelease(string::make(MP4_FILE_TYPE));
    let writer_class = runtime::class_named("AVAssetWriter");
    let writer_alloc = runtime::send(writer_class, "alloc", &[]);
    let mut writer_error: Id = 0;
    let writer = runtime::send(
        writer_alloc,
        "initWithURL:fileType:error:",
        &[segment_url, file_type, &mut writer_error as *mut Id as usize],
    );
    counted::release(segment_url);
    if writer == 0 {
        if !error.is_null() && writer_error != 0 {
            unsafe { *error = writer_error };
        } else {
            set_error(error, "Cannot create segment asset writer");
        }
        return 0;
    }
    let input_alloc = runtime::send(runtime::class_named("AVAssetWriterInput"), "alloc", &[]);
    let input = runtime::send(
        input_alloc,
        "initWithMediaType:outputSettings:sourceFormatHint:",
        &[media_type, output_settings, format_hint],
    );
    if input == 0 {
        counted::release(writer);
        set_error(error, "Cannot create segment asset writer input");
        return 0;
    }
    runtime::send(writer, "addInput:", &[input]);
    if runtime::send(writer, "startWriting", &[]) & 0xFF == 0 {
        counted::release(input);
        counted::release(writer);
        set_error(error, "Cannot start segment writing");
        return 0;
    }
    let selector = runtime::sel("startSessionAtSourceTime:");
    if let Some(implementation) = runtime::imp_for(writer, selector) {
        let start_session: extern "C" fn(Id, Sel, CmTime) = unsafe { std::mem::transmute(implementation) };
        start_session(writer, selector, start_time);
    }
    {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.writer = writer;
        state.input = input;
    }
    input
}

#[allow(clippy::too_many_arguments)]
extern "C" fn request_make_compression_session(
    this: Id,
    _: Sel,
    allocator: usize,
    width: i32,
    height: i32,
    codec_type: u32,
    encoder_specification: Id,
    source_attributes: Id,
    compressed_allocator: usize,
    output_callback: usize,
    output_callback_refcon: usize,
    error: *mut Id,
) -> Id {
    if let Some(lock) = WRITING_REQUESTS.value(this) {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.input != 0 {
            set_error(error, "Segment request already created a writer input");
            return 0;
        }
    }
    let Some((address, _)) = symbols::lookup("VTCompressionSessionCreate") else {
        set_error(error, "VTCompressionSessionCreate is unavailable");
        return 0;
    };
    let create: unsafe extern "C" fn(usize, i32, i32, u32, Id, Id, usize, usize, usize, *mut Id) -> i32 =
        unsafe { std::mem::transmute(address) };
    let mut created: Id = 0;
    let status = unsafe {
        create(
            allocator,
            width,
            height,
            codec_type,
            encoder_specification,
            source_attributes,
            compressed_allocator,
            output_callback,
            output_callback_refcon,
            &mut created,
        )
    };
    if status != 0 || created == 0 {
        set_error(error, "Failed to create resumable compression session");
        return 0;
    }
    if let Some(lock) = WRITING_REQUESTS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .used_compression_session = true;
    }
    created
}
