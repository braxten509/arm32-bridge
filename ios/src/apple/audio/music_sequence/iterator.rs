//! AudioToolbox `MusicEventIterator` cursor traversal and event editing APIs.
//!
//! Used by `music_sequence::register` to expose all 11 `MusicEventIterator*` C functions. Uses
//! `music_sequence` track storage, `music_sequence::track::copy_event_payload`, and
//! `loader::symbols`.
//!
//! Main parts, in order: iterator state table, `register()`, lookup helper, and private
//! `MusicEventIterator*` C ABI entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::track::copy_event_payload;
use super::{
    find_track, CANNOT_DO_IN_CURRENT_CONTEXT, END_OF_TRACK, INVALID_EVENT_TYPE, PARAMETER_ERROR, START_OF_TRACK,
};
use crate::loader::symbols::{leak, Registry};

static ITERATORS: Mutex<Option<HashMap<usize, Arc<Mutex<IteratorState>>>>> = Mutex::new(None);

struct IteratorState {
    track: usize,
    index: usize,
    current_payload: Vec<u8>,
}

/// Registers all 11 `MusicEventIterator*` C functions in the symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NewMusicEventIterator", new_iterator as usize);
    registry.function("DisposeMusicEventIterator", dispose_iterator as usize);
    registry.function("MusicEventIteratorSeek", iterator_seek as usize);
    registry.function("MusicEventIteratorNextEvent", iterator_next as usize);
    registry.function("MusicEventIteratorPreviousEvent", iterator_previous as usize);
    registry.function("MusicEventIteratorGetEventInfo", iterator_get_info as usize);
    registry.function("MusicEventIteratorSetEventInfo", iterator_set_info as usize);
    registry.function("MusicEventIteratorSetEventTime", iterator_set_time as usize);
    registry.function("MusicEventIteratorDeleteEvent", iterator_delete as usize);
    registry.function("MusicEventIteratorHasPreviousEvent", iterator_has_previous as usize);
    registry.function("MusicEventIteratorHasNextEvent", iterator_has_next as usize);
    registry.function("MusicEventIteratorHasCurrentEvent", iterator_has_current as usize);
}

fn find_iterator(handle: usize) -> Option<Arc<Mutex<IteratorState>>> {
    ITERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

extern "C" fn new_iterator(track_handle: usize, out_iterator: *mut usize) -> i32 {
    if find_track(track_handle).is_none() || out_iterator.is_null() {
        return PARAMETER_ERROR;
    }
    let handle = leak([0usize; 2]);
    ITERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            handle,
            Arc::new(Mutex::new(IteratorState {
                track: track_handle,
                index: 0,
                current_payload: Vec::new(),
            })),
        );
    unsafe { *out_iterator = handle };
    0
}

extern "C" fn dispose_iterator(handle: usize) -> i32 {
    let removed = ITERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&handle));
    if removed.is_some() {
        0
    } else {
        PARAMETER_ERROR
    }
}

extern "C" fn iterator_seek(handle: usize, timestamp: f64) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let mut iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(track_ref) = find_track(iterator.track) else {
        return PARAMETER_ERROR;
    };
    let track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    iterator.index = track
        .events
        .iter()
        .position(|event| event.timestamp >= timestamp)
        .unwrap_or(track.events.len());
    0
}

extern "C" fn iterator_next(handle: usize) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let mut iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(track_ref) = find_track(iterator.track) else {
        return PARAMETER_ERROR;
    };
    let len = track_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .events
        .len();
    if iterator.index >= len {
        return END_OF_TRACK;
    }
    iterator.index += 1;
    0
}

extern "C" fn iterator_previous(handle: usize) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let mut iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if iterator.index == 0 {
        return START_OF_TRACK;
    }
    iterator.index -= 1;
    0
}

extern "C" fn iterator_get_info(
    handle: usize,
    out_timestamp: *mut f64,
    out_event_type: *mut u32,
    out_event_data: *mut *const u8,
    out_event_size: *mut u32,
) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let mut iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(track_ref) = find_track(iterator.track) else {
        return PARAMETER_ERROR;
    };
    let found = track_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .events
        .get(iterator.index)
        .cloned();
    let Some(event) = found else {
        return END_OF_TRACK;
    };
    iterator.current_payload = event.payload;
    if !out_timestamp.is_null() {
        unsafe { *out_timestamp = event.timestamp };
    }
    if !out_event_type.is_null() {
        unsafe { *out_event_type = event.event_type };
    }
    if !out_event_data.is_null() {
        unsafe { *out_event_data = iterator.current_payload.as_ptr() };
    }
    if !out_event_size.is_null() {
        unsafe { *out_event_size = iterator.current_payload.len() as u32 };
    }
    0
}

extern "C" fn iterator_set_info(handle: usize, event_type: u32, event_data: *const u8) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let Some(payload) = copy_event_payload(event_type, event_data) else {
        return INVALID_EVENT_TYPE;
    };
    let iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(track_ref) = find_track(iterator.track) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(slot) = track.events.get_mut(iterator.index) else {
        return END_OF_TRACK;
    };
    if slot.event_type != event_type {
        return INVALID_EVENT_TYPE;
    }
    slot.payload = payload;
    0
}

extern "C" fn iterator_set_time(handle: usize, timestamp: f64) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let mut iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(track_ref) = find_track(iterator.track) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if iterator.index >= track.events.len() {
        return END_OF_TRACK;
    }
    let mut moved = track.events.remove(iterator.index);
    moved.timestamp = timestamp;
    let new_index = track
        .events
        .iter()
        .position(|event| event.timestamp > timestamp)
        .unwrap_or(track.events.len());
    track.events.insert(new_index, moved);
    iterator.index = new_index;
    0
}

extern "C" fn iterator_delete(handle: usize) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    let iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(track_ref) = find_track(iterator.track) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if iterator.index >= track.events.len() {
        return CANNOT_DO_IN_CURRENT_CONTEXT;
    }
    track.events.remove(iterator.index);
    0
}

extern "C" fn iterator_has_previous(handle: usize, out_has_previous: *mut u8) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    if out_has_previous.is_null() {
        return PARAMETER_ERROR;
    }
    let index = iterator_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .index;
    unsafe { *out_has_previous = u8::from(index > 0) };
    0
}

extern "C" fn iterator_has_next(handle: usize, out_has_next: *mut u8) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    if out_has_next.is_null() {
        return PARAMETER_ERROR;
    }
    let iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let len = find_track(iterator.track).map_or(0, |track| {
        track
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .events
            .len()
    });
    unsafe { *out_has_next = u8::from(iterator.index + 1 < len) };
    0
}

extern "C" fn iterator_has_current(handle: usize, out_has_current: *mut u8) -> i32 {
    let Some(iterator_ref) = find_iterator(handle) else {
        return PARAMETER_ERROR;
    };
    if out_has_current.is_null() {
        return PARAMETER_ERROR;
    }
    let iterator = iterator_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let len = find_track(iterator.track).map_or(0, |track| {
        track
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .events
            .len()
    });
    unsafe { *out_has_current = u8::from(iterator.index < len) };
    0
}
