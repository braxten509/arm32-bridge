//! Timed subtitle delivery and lifecycle tracking for `AVPlayerItemLegibleOutput`.
//!
//! Used by `super::{player_outputs, video_output, video_playback}` and `video_assets::media_selection`
//! when a legible output is attached, seeked, deallocated, or switched between subtitle tracks.
//!
//! Uses `super::{legible_parse, player_video_output, video_player}`, `crate::apple::core_data`,
//! `crate::apple::media::{core_video, video_assets}`, `crate::apple::shared`, and `runtime`.
//!
//! Main parts, in order: active output table, attachment/detachment/selection/seek hooks,
//! weak-reference polling scheduler, and delegate cue delivery.

use std::collections::HashMap;
use std::sync::Mutex;

use super::legible_parse::{load_hls_webvtt_cues, load_vtt_or_subtitle_playlist, parse_mp4_subtitle_cues, SubtitleCue};
use super::player_video_output::WeakSlot;
use super::video_player;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::media::core_video::{time_from_seconds, CmTime};
use crate::apple::media::video_assets::asset_path;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const POLL_INTERVAL_SECONDS: f64 = 0.05;
const CUE_TIMESCALE: i32 = 1000;

/// Selected subtitle source override set by `AVPlayerItem -selectMediaOption:inMediaSelectionGroup:`.
#[derive(Clone, Debug)]
enum SubtitleSelection {
    Default,
    Disabled,
    TrackId(i32),
    Uri(String),
}

struct LegibleState {
    output: WeakSlot,
    item_key: Id,
    item: WeakSlot,
    cues: Vec<SubtitleCue>,
    last_active: Vec<usize>,
    generation: u64,
}

static LEGIBLE_OUTPUTS: Mutex<Option<HashMap<Id, LegibleState>>> = Mutex::new(None);
static ITEM_SUBTITLE_SELECTION: Mutex<Option<HashMap<Id, SubtitleSelection>>> = Mutex::new(None);
/// Cues of remote videos, which arrive while they play.
static STREAMED_CUES: Mutex<Option<HashMap<Id, Vec<SubtitleCue>>>> = Mutex::new(None);

/// Attaches a legible output to `item`, parses its subtitle cues, and starts delivery polling.
pub(super) fn attach_output(output: Id, item: Id) {
    if !is_legible_output(output) || item == 0 {
        return;
    }
    let selection = selection_for_item(item);
    let cues = load_cues_for_item(item, &selection);
    let generation = {
        let mut guard = LEGIBLE_OUTPUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        let next_generation = table
            .get(&output)
            .map_or(1, |existing| existing.generation.wrapping_add(1));
        table.insert(
            output,
            LegibleState {
                output: WeakSlot::new(output),
                item_key: item,
                item: WeakSlot::new(item),
                cues,
                last_active: Vec::new(),
                generation: next_generation,
            },
        );
        next_generation
    };
    deliver_at_current_time(output);
    run_loop::post_after(
        POLL_INTERVAL_SECONDS,
        Box::new(move || poll_legible(output, generation)),
    );
}

/// Detaches a legible output from its item and stops future delivery callbacks.
pub(super) fn detach_output(output: Id) {
    if output == 0 {
        return;
    }
    LEGIBLE_OUTPUTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .map(|table| table.remove(&output));
}

/// Takes the cues a remote video has loaded so far and delivers what is now due.
pub(super) fn set_streaming_cues(item: Id, cues: Vec<SubtitleCue>) {
    STREAMED_CUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(item, cues);
    let cues = load_cues_for_item(item, &selection_for_item(item));
    let affected: Vec<Id> = {
        let mut guard = LEGIBLE_OUTPUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return;
        };
        let mut list = Vec::new();
        for (&output, state) in table.iter_mut() {
            if state.item_key != item {
                continue;
            }
            // New cues come after the known ones; a shorter list means another track.
            if cues.len() < state.cues.len() {
                state.last_active.clear();
            }
            state.cues.clone_from(&cues);
            list.push(output);
        }
        list
    };
    affected.into_iter().for_each(deliver_at_current_time);
}

/// Updates subtitle selection for `item` (switching track/URI or disabling subtitles when `disabled`).
pub(in crate::apple::media) fn selection_changed(item: Id, track_id: Option<i32>, uri: Option<String>, disabled: bool) {
    if item == 0 {
        return;
    }
    let selection = if disabled {
        SubtitleSelection::Disabled
    } else if let Some(uri_text) = uri {
        SubtitleSelection::Uri(uri_text)
    } else if let Some(identifier) = track_id {
        SubtitleSelection::TrackId(identifier)
    } else {
        SubtitleSelection::Default
    };
    ITEM_SUBTITLE_SELECTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(item, selection.clone());
    let address = match &selection {
        SubtitleSelection::Uri(uri) => Some(uri.clone()),
        _ => None,
    };
    super::streaming::select(item, false, address, disabled);
    let cues = load_cues_for_item(item, &selection);
    let affected: Vec<Id> = {
        let mut guard = LEGIBLE_OUTPUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return;
        };
        let mut list = Vec::new();
        for state in table.values_mut() {
            if state.item_key == item {
                state.cues = cues.clone();
                state.last_active.clear();
                let live = state.output.load_retained();
                if live != 0 {
                    list.push(live);
                }
            }
        }
        list
    };
    for output in affected {
        if disabled {
            deliver_empty_cues(output);
        } else {
            deliver_at_current_time(output);
        }
        counted::release(output);
    }
}

/// Notifies attached legible outputs on `item` that a seek occurred and flushes active cues.
pub(super) fn item_did_seek(item: Id) {
    let matching: Vec<Id> = {
        let mut guard = LEGIBLE_OUTPUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return;
        };
        let mut list = Vec::new();
        let mut dead = Vec::new();
        for (&key, state) in table.iter_mut() {
            if state.item_key != item {
                continue;
            }
            let live_output = state.output.load_retained();
            if live_output == 0 {
                dead.push(key);
                continue;
            }
            state.last_active.clear();
            list.push(live_output);
        }
        for key in dead {
            table.remove(&key);
        }
        list
    };
    for output in matching {
        let delegate = runtime::send(output, "delegate", &[]);
        let queue = runtime::send(output, "delegateQueue", &[]);
        if delegate != 0 && runtime::responds(delegate, "outputSequenceWasFlushed:") {
            counted::retain(output);
            counted::retain(delegate);
            done_blocks::run(queue, move || {
                runtime::send(delegate, "outputSequenceWasFlushed:", &[output]);
                counted::release(delegate);
                counted::release(output);
            });
        }
        deliver_at_current_time(output);
        counted::release(output);
    }
}

fn selection_for_item(item: Id) -> SubtitleSelection {
    ITEM_SUBTITLE_SELECTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&item).cloned())
        .unwrap_or(SubtitleSelection::Default)
}

fn is_legible_output(output: Id) -> bool {
    output != 0 && runtime::is_kind_of(output, runtime::class_named("AVPlayerItemLegibleOutput"))
}

fn poll_legible(output_key: Id, generation: u64) {
    let live_output = {
        let mut guard = LEGIBLE_OUTPUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return;
        };
        let Some(state) = table.get(&output_key) else {
            return;
        };
        if state.generation != generation {
            return;
        }
        let retained_output = state.output.load_retained();
        let retained_item = state.item.load_retained();
        if retained_output == 0 || retained_item == 0 {
            counted::release(retained_output);
            counted::release(retained_item);
            table.remove(&output_key);
            return;
        }
        counted::release(retained_item);
        retained_output
    };
    deliver_at_current_time(live_output);
    counted::release(live_output);
    run_loop::post_after(
        POLL_INTERVAL_SECONDS,
        Box::new(move || poll_legible(output_key, generation)),
    );
}

fn advance_interval_of(output: Id) -> f64 {
    let selector = runtime::sel("advanceIntervalForDelegateInvocation");
    let Some(implementation) = runtime::imp_for(output, selector) else {
        return 0.0;
    };
    let getter: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    getter(output, selector).max(0.0)
}

fn deliver_empty_cues(output: Id) {
    dispatch_cues(output, Vec::new(), CmTime::new(0, CUE_TIMESCALE));
}

fn deliver_at_current_time(output: Id) {
    let advance = advance_interval_of(output);
    let delivery = {
        let mut guard = LEGIBLE_OUTPUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return;
        };
        let Some(state) = table.get_mut(&output) else {
            return;
        };
        let live_item = state.item.load_retained();
        if live_item == 0 {
            table.remove(&output);
            return;
        }
        if state.cues.is_empty() {
            counted::release(live_item);
            return;
        }
        let item_time = video_player::item_time_at_host(live_item, mach::now_nanos());
        counted::release(live_item);
        let query_seconds = item_time.seconds().max(0.0) + advance;
        let active: Vec<usize> = state
            .cues
            .iter()
            .enumerate()
            .filter(|(_, cue)| query_seconds >= cue.start_seconds && query_seconds < cue.end_seconds)
            .map(|(index, _)| index)
            .collect();
        if active == state.last_active {
            return;
        }
        state.last_active = active.clone();
        let texts: Vec<String> = active.iter().map(|&index| state.cues[index].text.clone()).collect();
        let delivery_time = time_from_seconds(query_seconds, CUE_TIMESCALE);
        (texts, delivery_time)
    };
    let (texts, delivery_time) = delivery;
    dispatch_cues(output, texts, delivery_time);
}

fn dispatch_cues(output: Id, texts: Vec<String>, delivery_time: CmTime) {
    let delegate = runtime::send(output, "delegate", &[]);
    let queue = runtime::send(output, "delegateQueue", &[]);
    let selector_name = "legibleOutput:didOutputAttributedStrings:nativeSampleBuffers:forItemTime:";
    if delegate == 0 || !runtime::responds(delegate, selector_name) {
        return;
    }
    counted::retain(output);
    counted::retain(delegate);
    done_blocks::run(queue, move || {
        let attributed_class = runtime::class_named("NSAttributedString");
        let strings: Vec<Id> = texts
            .iter()
            .map(|text| {
                let raw = string::make(text);
                let allocated = runtime::send(attributed_class, "alloc", &[]);
                let built = runtime::send(allocated, "initWithString:", &[raw]);
                counted::release(raw);
                built
            })
            .collect();
        let strings_array = collections::array_from(&strings);
        let empty_native = collections::array_from(&[]);
        let selector = runtime::sel(selector_name);
        if let Some(implementation) = runtime::imp_for(delegate, selector) {
            let invoke: extern "C" fn(Id, Sel, Id, Id, Id, CmTime) = unsafe { std::mem::transmute(implementation) };
            invoke(delegate, selector, output, strings_array, empty_native, delivery_time);
        }
        counted::release(empty_native);
        counted::release(strings_array);
        for item in strings {
            counted::release(item);
        }
        counted::release(delegate);
        counted::release(output);
    });
}

fn load_cues_for_item(item: Id, selection: &SubtitleSelection) -> Vec<SubtitleCue> {
    if matches!(selection, SubtitleSelection::Disabled) {
        return Vec::new();
    }
    if super::streaming::is_streaming(item) {
        return STREAMED_CUES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|table| table.get(&item).cloned())
            .unwrap_or_default();
    }
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let Some(path) = asset_path(asset) else {
        return Vec::new();
    };
    if let SubtitleSelection::Uri(uri) = selection {
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|folder| folder.to_string_lossy().to_string())
            .unwrap_or_default();
        let resolved = if uri.starts_with('/') || parent.is_empty() {
            uri.clone()
        } else {
            format!("{parent}/{uri}")
        };
        return load_vtt_or_subtitle_playlist(&resolved);
    }
    if path.ends_with(".vtt") || path.ends_with(".webvtt") {
        // Apple's AVPlayerItem does not deliver cues from a standalone local WebVTT file.
        return Vec::new();
    }
    if path.ends_with(".m3u8") || path.ends_with(".m3u") {
        return load_hls_webvtt_cues(&path);
    }
    let wanted_track_id = match selection {
        SubtitleSelection::TrackId(identifier) => Some(*identifier),
        _ => None,
    };
    parse_mp4_subtitle_cues(&path, wanted_track_id).unwrap_or_default()
}
