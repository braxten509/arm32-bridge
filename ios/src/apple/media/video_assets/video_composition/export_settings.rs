//! The settings and state an export session shows the program.
//!
//! Used by `super::export_session::register`.
//!
//! Uses the session state in `super::export_session`, the run loop, blocks and Foundation
//! values.
//!
//! Main parts, in order: the lists of presets and file types, the settings by property, then
//! status, estimates and cancelling.

use std::sync::atomic::Ordering;

use super::export_session::{SESSIONS, STATUS_CANCELLED, STATUS_EXPORTING};
use super::export_session::{STATUS_UNKNOWN, STATUS_WAITING, SUPPORTED_FILE_TYPES, SUPPORTED_PRESETS};
use super::export_work::asset_duration_seconds;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_TIMESCALE: i32 = 600;

pub(super) extern "C" fn session_all_presets(_: Class, _: Sel) -> Id {
    let items: Vec<Id> = SUPPORTED_PRESETS.iter().map(|name| string::make(name)).collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

pub(super) extern "C" fn session_compatible_presets(class: Class, selector: Sel, _asset: Id) -> Id {
    session_all_presets(class, selector)
}

pub(super) extern "C" fn session_determine_compat(
    _: Class,
    _: Sel,
    preset: Id,
    _asset: Id,
    file_type: Id,
    completion: usize,
) {
    let preset_ok = SUPPORTED_PRESETS.contains(&string::get(preset).as_str());
    let type_ok = file_type == 0 || SUPPORTED_FILE_TYPES.contains(&string::get(file_type).as_str());
    done_blocks::tell(completion, &[usize::from(preset_ok && type_ok)]);
}

pub(super) extern "C" fn session_asset(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).asset
    })
}

pub(super) extern "C" fn session_preset(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).preset_name
    })
}

pub(super) extern "C" fn session_output_url(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).output_url
    })
}

pub(super) extern "C" fn session_set_output_url(this: Id, _: Sel, url: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let old = std::mem::replace(
            &mut lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).output_url,
            counted::retain(url),
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_output_file_type(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .output_file_type
    })
}

pub(super) extern "C" fn session_set_output_file_type(this: Id, _: Sel, file_type: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let copied = if file_type != 0 {
            runtime::send(file_type, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .output_file_type,
            copied,
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_supported_file_types(_this: Id, _: Sel) -> Id {
    let items: Vec<Id> = SUPPORTED_FILE_TYPES.iter().map(|name| string::make(name)).collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

pub(super) extern "C" fn session_determine_file_types(this: Id, selector: Sel, completion: usize) {
    let types = session_supported_file_types(this, selector);
    done_blocks::tell(completion, &[types]);
}

pub(super) extern "C" fn session_optimize_network(this: Id, _: Sel) -> bool {
    SESSIONS.value(this).is_some_and(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .should_optimize_for_network_use
    })
}

pub(super) extern "C" fn session_set_optimize_network(this: Id, _: Sel, optimize: bool) {
    if let Some(lock) = SESSIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .should_optimize_for_network_use = optimize;
    }
}

pub(super) extern "C" fn session_video_composition(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .video_composition
    })
}

pub(super) extern "C" fn session_set_video_composition(this: Id, _: Sel, composition: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let copied = if composition != 0 {
            runtime::send(composition, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .video_composition,
            copied,
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_custom_compositor(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .custom_compositor
    })
}

pub(super) extern "C" fn session_audio_mix(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).audio_mix
    })
}

pub(super) extern "C" fn session_set_audio_mix(this: Id, _: Sel, mix: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let copied = if mix != 0 { runtime::send(mix, "copy", &[]) } else { 0 };
        let old = std::mem::replace(
            &mut lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).audio_mix,
            copied,
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_metadata(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).metadata
    })
}

pub(super) extern "C" fn session_set_metadata(this: Id, _: Sel, metadata: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let copied = if metadata != 0 {
            collections::array_from(&collections::array_items(metadata))
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).metadata,
            copied,
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_metadata_filter(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .metadata_item_filter
    })
}

pub(super) extern "C" fn session_set_metadata_filter(this: Id, _: Sel, filter: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .metadata_item_filter,
            counted::retain(filter),
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_time_range(this: Id, _: Sel) -> CmTimeRange {
    SESSIONS.value(this).map_or_else(CmTimeRange::default, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).time_range
    })
}

pub(super) extern "C" fn session_set_time_range(this: Id, _: Sel, range: CmTimeRange) {
    if let Some(lock) = SESSIONS.value(this) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).time_range = range;
    }
}

pub(super) extern "C" fn session_file_length_limit(this: Id, _: Sel) -> i64 {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .file_length_limit
    })
}

pub(super) extern "C" fn session_set_file_length_limit(this: Id, _: Sel, limit: i64) {
    if let Some(lock) = SESSIONS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .file_length_limit = limit;
    }
}

pub(super) extern "C" fn session_temporary_directory(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .directory_for_temporary_files
    })
}

pub(super) extern "C" fn session_set_temporary_directory(this: Id, _: Sel, url: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .directory_for_temporary_files,
            counted::retain(url),
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_pitch_algorithm(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .audio_time_pitch_algorithm
    })
}

pub(super) extern "C" fn session_set_pitch_algorithm(this: Id, _: Sel, algorithm: Id) {
    if let Some(lock) = SESSIONS.value(this) {
        let copied = if algorithm != 0 {
            runtime::send(algorithm, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .audio_time_pitch_algorithm,
            copied,
        );
        counted::release(old);
    }
}

pub(super) extern "C" fn session_status(this: Id, _: Sel) -> isize {
    SESSIONS.value(this).map_or(STATUS_UNKNOWN, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).status
    })
}

pub(super) extern "C" fn session_error(this: Id, _: Sel) -> Id {
    SESSIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).error
    })
}

pub(super) extern "C" fn session_progress(this: Id, _: Sel) -> f32 {
    SESSIONS.value(this).map_or(0.0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).progress
    })
}

pub(super) extern "C" fn session_max_duration(this: Id, _: Sel) -> CmTime {
    let asset = session_asset(this, 0);
    time_from_seconds(asset_duration_seconds(asset), DEFAULT_TIMESCALE)
}

pub(super) extern "C" fn session_estimated_length(this: Id, _: Sel) -> i64 {
    let seconds = asset_duration_seconds(session_asset(this, 0));
    (seconds * 250_000.0).round().max(0.0) as i64
}

pub(super) extern "C" fn session_estimate_max_duration(this: Id, _: Sel, completion: usize) {
    let duration = session_max_duration(this, 0);
    if completion == 0 {
        return;
    }
    let block =
        crate::apple_system::mach::block_copy(completion as *mut crate::apple_system::mach::BlockHeader) as usize;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let header = block as *const crate::apple_system::mach::BlockHeader;
        let invoke: extern "C" fn(usize, CmTime, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, duration, 0);
        crate::apple_system::mach::block_release(block as *mut crate::apple_system::mach::BlockHeader);
    })));
}

pub(super) extern "C" fn session_estimate_length_async(this: Id, _: Sel, completion: usize) {
    let estimate = session_estimated_length(this, 0) as usize;
    done_blocks::tell(completion, &[estimate, 0]);
}

pub(super) extern "C" fn session_cancel(this: Id, _: Sel) {
    if let Some(lock) = SESSIONS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.cancelled.store(true, Ordering::Release);
        if matches!(state.status, STATUS_WAITING | STATUS_EXPORTING) {
            state.status = STATUS_CANCELLED;
        }
    }
}
