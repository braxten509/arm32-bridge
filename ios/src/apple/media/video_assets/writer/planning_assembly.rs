//! Final composition assembly and completion delivery for `AVAssetWritingPlanner`.
//!
//! Used by `super::planning_requests` once all planned segment steps finish, assembling each
//! written segment file into an `AVMutableComposition` and reporting any missing or unreadable
//! segment as an `AVFoundationErrorDomain` failure.
//!
//! Uses `super::super::{ERROR_DOMAIN, ERROR_UNKNOWN}`, `crate::apple::core_data`,
//! `crate::apple::media::core_video`, `crate::apple::services::extras`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `FinishedSegment`, `complete_plan_block`, and
//! `finish_execution_with_composition`.

use super::super::{ERROR_DOMAIN, ERROR_UNKNOWN};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

/// Metadata recorded for each completed segment step prior to final composition assembly.
pub(super) struct FinishedSegment {
    pub(super) assembly_track_id: i32,
    pub(super) media_type: String,
    pub(super) time_range: CmTimeRange,
    pub(super) segment_path: String,
    pub(super) has_written_file: bool,
}

/// Posts the planner completion block on the run loop with `composition` and `error`.
pub(super) fn complete_plan_block(queue: usize, block: usize, composition: Id, error: Id) {
    if block == 0 {
        return;
    }
    counted::retain(composition);
    counted::retain(error);
    let _ = queue;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
        call(block, composition, error);
        block_release(block as *mut BlockHeader);
        counted::release(composition);
        counted::release(error);
    })));
}

/// Assembles all finished segment files into an `AVMutableComposition` and invokes `completion_block`.
pub(super) fn finish_execution_with_composition(segments: Vec<FinishedSegment>, queue: usize, completion_block: usize) {
    let composition = runtime::send(runtime::class_named("AVMutableComposition"), "composition", &[]);
    let mut track_map: Vec<(i32, Id)> = Vec::new();
    for segment in segments {
        let track = if let Some(&(_, existing)) = track_map.iter().find(|&&(id, _)| id == segment.assembly_track_id) {
            existing
        } else {
            let media = counted::autorelease(string::make(&segment.media_type));
            let created = runtime::send(
                composition,
                "addMutableTrackWithMediaType:preferredTrackID:",
                &[media, segment.assembly_track_id as usize],
            );
            track_map.push((segment.assembly_track_id, created));
            created
        };
        if segment.has_written_file {
            if let Err(failure) = insert_written_segment(track, &segment) {
                complete_plan_block(queue, completion_block, 0, failure);
                return;
            }
        } else {
            let selector = runtime::sel("insertEmptyTimeRange:");
            if let Some(implementation) = runtime::imp_for(track, selector) {
                let insert_empty: extern "C" fn(Id, Sel, CmTimeRange) = unsafe { std::mem::transmute(implementation) };
                insert_empty(track, selector, segment.time_range);
            }
        }
    }
    complete_plan_block(queue, completion_block, composition, 0);
}

fn insert_written_segment(track: Id, segment: &FinishedSegment) -> Result<(), Id> {
    if !std::path::Path::new(&segment.segment_path).exists() {
        return Err(counted::autorelease(extras::error(
            ERROR_DOMAIN,
            ERROR_UNKNOWN,
            "Planned segment output file is missing",
        )));
    }
    let path_string = counted::autorelease(string::make(&segment.segment_path));
    let url = runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path_string]);
    let asset = runtime::send(
        runtime::class_named("AVURLAsset"),
        "URLAssetWithURL:options:",
        &[url, 0],
    );
    let tracks = collections::array_items(runtime::send(asset, "tracks", &[]));
    let Some(&source_track) = tracks.first() else {
        return Err(counted::autorelease(extras::error(
            ERROR_DOMAIN,
            ERROR_UNKNOWN,
            "Planned segment output file has no readable tracks",
        )));
    };
    let selector = runtime::sel("insertTimeRange:ofTrack:atTime:error:");
    let Some(implementation) = runtime::imp_for(track, selector) else {
        return Err(counted::autorelease(extras::error(
            ERROR_DOMAIN,
            ERROR_UNKNOWN,
            "Composition track cannot insert planned segment",
        )));
    };
    let insert: extern "C" fn(Id, Sel, CmTimeRange, Id, CmTime, *mut Id) -> bool =
        unsafe { std::mem::transmute(implementation) };
    let source_range = CmTimeRange {
        start: CmTime::new(0, segment.time_range.duration.timescale.max(1)),
        duration: segment.time_range.duration,
    };
    let mut insert_error: Id = 0;
    if !insert(
        track,
        selector,
        source_range,
        source_track,
        segment.time_range.start,
        &mut insert_error,
    ) {
        let error_object = if insert_error != 0 {
            insert_error
        } else {
            counted::autorelease(extras::error(
                ERROR_DOMAIN,
                ERROR_UNKNOWN,
                "Failed to insert planned segment into composition",
            ))
        };
        return Err(error_object);
    }
    Ok(())
}
