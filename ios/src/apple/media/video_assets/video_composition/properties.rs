//! The properties of a video composition and its validity checks.
//!
//! Used by `super::register`.
//!
//! Uses the composition state in `super`, Foundation arrays and blocks.
//!
//! Main parts, in order: readers and setters by property, then the validity calls and copying.

use super::building::clone_composition;
use super::{ensure_composition, snapshot_composition};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Size;
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) extern "C" fn composition_render_size(this: Id, _: Sel) -> Size {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .render_size
}

pub(super) extern "C" fn composition_set_render_size(this: Id, _: Sel, size: Size) {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .render_size = size;
}

pub(super) extern "C" fn composition_frame_duration(this: Id, _: Sel) -> CmTime {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .frame_duration
}

pub(super) extern "C" fn composition_set_frame_duration(this: Id, _: Sel, duration: CmTime) {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .frame_duration = duration;
}

pub(super) extern "C" fn composition_render_scale(this: Id, _: Sel) -> f32 {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .render_scale
}

pub(super) extern "C" fn composition_set_render_scale(this: Id, _: Sel, scale: f32) {
    if scale.is_finite() && scale > 0.0 {
        ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .render_scale = scale;
    }
}

pub(super) extern "C" fn composition_instructions(this: Id, _: Sel) -> Id {
    let items = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .instructions
        .clone();
    collections::array_autoreleased(&items)
}

pub(super) extern "C" fn composition_set_instructions(this: Id, _: Sel, instructions_array: Id) {
    let retained: Vec<Id> = collections::array_items(instructions_array)
        .into_iter()
        .map(|instruction| {
            if runtime::responds(instruction, "copy") {
                runtime::send(instruction, "copy", &[])
            } else {
                counted::retain(instruction)
            }
        })
        .collect();
    let old = {
        let mut state = ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.instructions, retained)
    };
    for instruction in old {
        counted::release(instruction);
    }
}

pub(super) extern "C" fn composition_custom_class(this: Id, _: Sel) -> Class {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .custom_compositor_class
}

pub(super) extern "C" fn composition_set_custom_class(this: Id, _: Sel, custom_class: Class) {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .custom_compositor_class = custom_class;
}

pub(super) extern "C" fn composition_animation_tool(this: Id, _: Sel) -> Id {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .animation_tool
}

pub(super) extern "C" fn composition_set_animation_tool(this: Id, _: Sel, tool: Id) {
    let old = {
        let mut state = ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.animation_tool, counted::retain(tool))
    };
    counted::release(old);
}

pub(super) extern "C" fn composition_source_track_for_timing(this: Id, _: Sel) -> i32 {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .source_track_id_for_frame_timing
}

pub(super) extern "C" fn composition_set_source_track_for_timing(this: Id, _: Sel, track_id: i32) {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .source_track_id_for_frame_timing = track_id;
}

pub(super) extern "C" fn composition_color_primaries(this: Id, _: Sel) -> Id {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .color_primaries
}

pub(super) extern "C" fn composition_set_color_primaries(this: Id, _: Sel, primaries: Id) {
    let copied = if primaries != 0 {
        runtime::send(primaries, "copy", &[])
    } else {
        0
    };
    let old = std::mem::replace(
        &mut ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .color_primaries,
        copied,
    );
    counted::release(old);
}

pub(super) extern "C" fn composition_color_transfer(this: Id, _: Sel) -> Id {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .color_transfer_function
}

pub(super) extern "C" fn composition_set_color_transfer(this: Id, _: Sel, transfer: Id) {
    let copied = if transfer != 0 {
        runtime::send(transfer, "copy", &[])
    } else {
        0
    };
    let old = std::mem::replace(
        &mut ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .color_transfer_function,
        copied,
    );
    counted::release(old);
}

pub(super) extern "C" fn composition_color_matrix(this: Id, _: Sel) -> Id {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .color_ycbcr_matrix
}

pub(super) extern "C" fn composition_set_color_matrix(this: Id, _: Sel, matrix: Id) {
    let copied = if matrix != 0 {
        runtime::send(matrix, "copy", &[])
    } else {
        0
    };
    let old = std::mem::replace(
        &mut ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .color_ycbcr_matrix,
        copied,
    );
    counted::release(old);
}

pub(super) extern "C" fn composition_sample_data_tracks(this: Id, _: Sel) -> Id {
    let items = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .source_sample_data_track_ids
        .clone();
    collections::array_autoreleased(&items)
}

pub(super) extern "C" fn composition_set_sample_data_tracks(this: Id, _: Sel, tracks: Id) {
    let retained: Vec<Id> = collections::array_items(tracks)
        .into_iter()
        .map(counted::retain)
        .collect();
    let old = std::mem::replace(
        &mut ensure_composition(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .source_sample_data_track_ids,
        retained,
    );
    for item in old {
        counted::release(item);
    }
}

fn validate_composition(this: Id, _time_range: CmTimeRange) -> bool {
    let Some(snapshot) = snapshot_composition(this) else {
        return false;
    };
    if snapshot.render_size.width <= 0.0 || snapshot.render_size.height <= 0.0 {
        return false;
    }
    if !snapshot.frame_duration.is_numeric() || snapshot.frame_duration.seconds() <= 0.0 {
        return false;
    }
    if snapshot.ci_filter_block != 0 {
        return true;
    }
    !snapshot.instructions.is_empty()
}

pub(super) extern "C" fn composition_is_valid(
    this: Id,
    _: Sel,
    _asset: Id,
    time_range: CmTimeRange,
    _delegate: Id,
) -> bool {
    validate_composition(this, time_range)
}

pub(super) extern "C" fn composition_is_valid_tracks(
    this: Id,
    _: Sel,
    _tracks: Id,
    _duration: CmTime,
    time_range: CmTimeRange,
    _delegate: Id,
) -> bool {
    validate_composition(this, time_range)
}

pub(super) extern "C" fn composition_determine_validity(
    this: Id,
    _: Sel,
    _asset: Id,
    time_range: CmTimeRange,
    _delegate: Id,
    completion: usize,
) {
    let valid = validate_composition(this, time_range);
    done_blocks::tell(completion, &[usize::from(valid), 0]);
}

pub(super) extern "C" fn composition_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_composition(this, false)
}

pub(super) extern "C" fn composition_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_composition(this, true)
}
