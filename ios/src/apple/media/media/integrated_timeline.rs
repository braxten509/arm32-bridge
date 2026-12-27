//! `AVPlayerItemSegment`, `AVPlayerItemIntegratedTimeline`, and `AVPlayerItemIntegratedTimelineSnapshot`.
//!
//! Used by `super::register` so apps and Swift's `AVPlayerItemIntegratedTimeline` wrappers can
//! inspect primary and interstitial playback segments, map timeline times to segment offsets, and
//! register periodic or segment-boundary observers.
//!
//! Uses `super::video_player`, `crate::apple::core_data::{collections, run_loop}`,
//! `crate::apple::media::core_video`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: segment/snapshot/timeline structs and observer table, `register`, snapshot
//! construction, Objective-C handlers, and timeline observer polling.

use std::collections::HashMap;
use std::sync::Mutex;

use super::player_video_output::WeakSlot;
use super::{interstitials, video_player};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeMapping, CmTimeRange};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, block_copy, block_release, BlockHeader};

/// `AVPlayerItemSegmentTypePrimary`.
const SEGMENT_TYPE_PRIMARY: isize = 0;
/// `AVPlayerItemSegmentTypeInterstitial`.
const SEGMENT_TYPE_INTERSTITIAL: isize = 1;
const TIMELINE_SCALE: i32 = 1000;
const MIN_POLL_SECONDS: f64 = 0.05;
const MAX_POLL_SECONDS: f64 = 0.25;

struct SegmentState {
    segment_type: isize,
    time_mapping: CmTimeMapping,
    loaded_ranges: Vec<CmTimeRange>,
    start_date: Id,
    interstitial_event: Id,
}

impl Drop for SegmentState {
    fn drop(&mut self) {
        counted::release(self.start_date);
        counted::release(self.interstitial_event);
    }
}

struct SnapshotState {
    duration: CmTime,
    current_time: CmTime,
    current_date: Id,
    segments: Vec<Id>,
    current_segment: Id,
}

impl Drop for SnapshotState {
    fn drop(&mut self) {
        counted::release(self.current_date);
        for segment in self.segments.drain(..) {
            counted::release(segment);
        }
        counted::release(self.current_segment);
    }
}

struct TimelineState {
    item: WeakSlot,
}

struct TimelineObserver {
    timeline: WeakSlot,
    queue: usize,
    block: usize,
    periodic: Option<f64>,
    boundaries: Vec<f64>,
    last_time: Option<f64>,
}

static SEGMENTS: Kind<SegmentState> = Kind::new("AVPlayerItemSegment");
static SNAPSHOTS: Kind<SnapshotState> = Kind::new("AVPlayerItemIntegratedTimelineSnapshot");
static TIMELINES: Kind<TimelineState> = Kind::new("AVPlayerItemIntegratedTimeline");
static TIMELINE_OBSERVERS: Mutex<Option<HashMap<Id, TimelineObserver>>> = Mutex::new(None);

/// Registers `AVPlayerItemSegment`, `AVPlayerItemIntegratedTimelineSnapshot`,
/// `AVPlayerItemIntegratedTimeline`, and `AVPlayerItem -integratedTimeline`.
pub(super) fn register() {
    SEGMENTS.define();
    methods(
        SEGMENTS.class(),
        &[
            ("segmentType", segment_type as usize),
            ("timeMapping", segment_time_mapping as usize),
            ("loadedTimeRanges", segment_loaded_ranges as usize),
            ("startDate", segment_start_date as usize),
            ("interstitialEvent", segment_interstitial_event as usize),
        ],
    );

    SNAPSHOTS.define();
    methods(
        SNAPSHOTS.class(),
        &[
            ("duration", snapshot_duration as usize),
            ("currentSegment", snapshot_current_segment as usize),
            ("segments", snapshot_segments as usize),
            ("currentTime", snapshot_current_time as usize),
            ("currentDate", snapshot_current_date as usize),
            ("mapTime:toSegment:atSegmentOffset:", snapshot_map_time as usize),
        ],
    );

    TIMELINES.define();
    methods(
        TIMELINES.class(),
        &[
            ("currentSnapshot", timeline_current_snapshot as usize),
            (
                "addPeriodicTimeObserverForInterval:queue:usingBlock:",
                timeline_add_periodic as usize,
            ),
            (
                "addBoundaryTimeObserverForSegment:offsetsIntoSegment:queue:usingBlock:",
                timeline_add_boundary as usize,
            ),
            ("removeTimeObserver:", timeline_remove_observer as usize),
        ],
    );

    methods(
        runtime::class_named("AVPlayerItem"),
        &[("integratedTimeline", item_integrated_timeline as usize)],
    );
}

fn item_duration_cm(item: Id) -> CmTime {
    if item == 0 {
        return CmTime::new(0, 1);
    }
    let selector = runtime::sel("duration");
    let Some(implementation) = runtime::imp_for(item, selector) else {
        return CmTime::new(0, 1);
    };
    let get_duration: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
    let duration = get_duration(item, selector);
    if duration.is_numeric() {
        duration
    } else {
        CmTime::new(0, 1)
    }
}

fn read_item_loaded_ranges(item: Id) -> Vec<CmTimeRange> {
    if item == 0 || !runtime::responds(item, "loadedTimeRanges") {
        return Vec::new();
    }
    let array = runtime::send(item, "loadedTimeRanges", &[]);
    let selector = runtime::sel("CMTimeRangeValue");
    collections::array_items(array)
        .into_iter()
        .filter_map(|value| {
            let implementation = runtime::imp_for(value, selector)?;
            let read: extern "C" fn(Id, Sel) -> CmTimeRange = unsafe { std::mem::transmute(implementation) };
            let range = read(value, selector);
            (range.start.is_numeric() && range.duration.is_numeric()).then_some(range)
        })
        .collect()
}

fn read_event_time(event: Id, selector_name: &str) -> CmTime {
    let selector = runtime::sel(selector_name);
    let Some(implementation) = runtime::imp_for(event, selector) else {
        return CmTime::INVALID;
    };
    let read: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
    read(event, selector)
}

fn interstitial_duration_seconds(event: Id) -> f64 {
    let planned = read_event_time(event, "plannedDuration");
    if planned.is_numeric() && planned.seconds() > 0.0 {
        return planned.seconds();
    }
    let templates = collections::array_items(runtime::send(event, "templateItems", &[]));
    templates
        .into_iter()
        .map(|template| item_duration_cm(template).seconds().max(0.0))
        .sum()
}

fn build_snapshot(item: Id) -> Id {
    let duration = item_duration_cm(item);
    let primary_seconds = duration.seconds().max(0.0);
    let current_time = if item != 0 {
        video_player::item_time_at_host(item, mach::now_nanos())
    } else {
        CmTime::new(0, 1)
    };
    let loaded_ranges = read_item_loaded_ranges(item);
    let events = interstitials::events_for_item(item);
    let mut timed_events: Vec<(f64, Id)> = events
        .into_iter()
        .map(|event| {
            let event_time = read_event_time(event, "time");
            let at_seconds = if event_time.is_numeric() {
                event_time.seconds().clamp(0.0, primary_seconds)
            } else {
                0.0
            };
            (at_seconds, event)
        })
        .collect();
    timed_events.sort_by(|first, second| first.0.total_cmp(&second.0));

    let mut segments = Vec::new();
    let mut primary_cursor = 0.0f64;
    let mut timeline_cursor = 0.0f64;
    let scale = duration.timescale.max(TIMELINE_SCALE);

    for (event_at, event) in timed_events {
        if event_at > primary_cursor + 1e-6 {
            let slice_seconds = event_at - primary_cursor;
            let source = CmTimeRange {
                start: time_from_seconds(primary_cursor, scale),
                duration: time_from_seconds(slice_seconds, scale),
            };
            let target = CmTimeRange {
                start: time_from_seconds(timeline_cursor, scale),
                duration: time_from_seconds(slice_seconds, scale),
            };
            segments.push(SEGMENTS.make(SegmentState {
                segment_type: SEGMENT_TYPE_PRIMARY,
                time_mapping: CmTimeMapping { source, target },
                loaded_ranges: loaded_ranges.clone(),
                start_date: 0,
                interstitial_event: 0,
            }));
            primary_cursor = event_at;
            timeline_cursor += slice_seconds;
        }
        let ad_seconds = interstitial_duration_seconds(event);
        let source = CmTimeRange {
            start: CmTime::new(0, scale),
            duration: time_from_seconds(ad_seconds, scale),
        };
        let target = CmTimeRange {
            start: time_from_seconds(timeline_cursor, scale),
            duration: time_from_seconds(ad_seconds, scale),
        };
        let start_date = counted::retain(runtime::send(event, "date", &[]));
        segments.push(SEGMENTS.make(SegmentState {
            segment_type: SEGMENT_TYPE_INTERSTITIAL,
            time_mapping: CmTimeMapping { source, target },
            loaded_ranges: Vec::new(),
            start_date,
            interstitial_event: event,
        }));
        timeline_cursor += ad_seconds;
    }

    if primary_seconds > primary_cursor + 1e-6 {
        let remaining = (primary_seconds - primary_cursor).max(0.0);
        let source = CmTimeRange {
            start: time_from_seconds(primary_cursor, scale),
            duration: time_from_seconds(remaining, scale),
        };
        let target = CmTimeRange {
            start: time_from_seconds(timeline_cursor, scale),
            duration: time_from_seconds(remaining, scale),
        };
        segments.push(SEGMENTS.make(SegmentState {
            segment_type: SEGMENT_TYPE_PRIMARY,
            time_mapping: CmTimeMapping { source, target },
            loaded_ranges,
            start_date: 0,
            interstitial_event: 0,
        }));
        timeline_cursor += remaining;
    }

    let query_seconds = current_time.seconds().max(0.0);
    let chosen_segment = segments
        .iter()
        .copied()
        .find(|&segment| {
            let mapping = segment_time_mapping(segment, 0);
            let start = mapping.target.start.seconds().max(0.0);
            let end = start + mapping.target.duration.seconds().max(0.0);
            query_seconds >= start && query_seconds < end
        })
        .or_else(|| segments.first().copied())
        .unwrap_or(0);
    let current_segment = counted::retain(chosen_segment);
    let total_duration = if timeline_cursor > 0.0 {
        time_from_seconds(timeline_cursor, scale)
    } else {
        duration
    };
    SNAPSHOTS.make(SnapshotState {
        duration: total_duration,
        current_time,
        current_date: 0,
        segments,
        current_segment,
    })
}

fn drop_timeline_observer(token: Id) {
    let removed = TIMELINE_OBSERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&token));
    if let Some(observer) = removed {
        block_release(observer.block as *mut BlockHeader);
    }
}

fn poll_timeline_observer(token: Id) {
    let snapshot = {
        let mut guard = TIMELINE_OBSERVERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(observer) = guard.as_mut().and_then(|table| table.get_mut(&token)) else {
            return;
        };
        let timeline_id = observer.timeline.load_retained();
        if timeline_id == 0 {
            if let Some(removed) = guard.as_mut().and_then(|table| table.remove(&token)) {
                block_release(removed.block as *mut BlockHeader);
            }
            return;
        }
        let item_id = TIMELINES
            .value(timeline_id)
            .map_or(0, |state| state.item.load_retained());
        counted::release(timeline_id);
        if item_id == 0 {
            if let Some(removed) = guard.as_mut().and_then(|table| table.remove(&token)) {
                block_release(removed.block as *mut BlockHeader);
            }
            return;
        }
        let now = video_player::item_time_at_host(item_id, mach::now_nanos());
        counted::release(item_id);
        let now_seconds = now.seconds().max(0.0);
        let previous = observer.last_time.replace(now_seconds);
        let (should_fire, next_delay) = if let Some(interval) = observer.periodic {
            let step = (now_seconds / interval).floor();
            let changed = previous.is_none_or(|old| (old / interval).floor() != step);
            (
                changed,
                ((step + 1.0) * interval - now_seconds).clamp(MIN_POLL_SECONDS, MAX_POLL_SECONDS),
            )
        } else {
            let from = previous.filter(|&old| old <= now_seconds).unwrap_or(-1.0);
            let crossed = observer.boundaries.iter().any(|&at| from < at && at <= now_seconds);
            (crossed, MAX_POLL_SECONDS)
        };
        let block = if should_fire {
            block_copy(observer.block as *mut BlockHeader) as usize
        } else {
            0
        };
        (block, observer.queue, observer.periodic.is_some(), now, next_delay)
    };
    let (block, queue, is_periodic, now, next_delay) = snapshot;
    if block != 0 {
        let invoke = move || {
            let entry = unsafe { (*(block as *const BlockHeader)).invoke };
            if is_periodic {
                let call: extern "C" fn(usize, CmTime) = unsafe { std::mem::transmute(entry) };
                call(block, now);
            } else {
                let call: extern "C" fn(usize, u8) = unsafe { std::mem::transmute(entry) };
                call(block, 1);
            }
            block_release(block as *mut BlockHeader);
        };
        if queue == 0 {
            invoke();
        } else {
            done_blocks::run(queue, invoke);
        }
    }
    run_loop::post_after(next_delay, Box::new(move || poll_timeline_observer(token)));
}

extern "C" fn item_integrated_timeline(this: Id, _: Sel) -> Id {
    if let Some(existing) = property_get(this, "integratedTimeline") {
        if existing != 0 {
            return existing as Id;
        }
    }
    let timeline = TIMELINES.make(TimelineState {
        item: WeakSlot::new(this),
    });
    property_set_object(this, "integratedTimeline", timeline);
    counted::release(timeline);
    property_get(this, "integratedTimeline").unwrap_or(0) as Id
}

extern "C" fn segment_type(this: Id, _: Sel) -> isize {
    SEGMENTS
        .value(this)
        .map_or(SEGMENT_TYPE_PRIMARY, |state| state.segment_type)
}

extern "C" fn segment_time_mapping(this: Id, _: Sel) -> CmTimeMapping {
    SEGMENTS
        .value(this)
        .map_or_else(CmTimeMapping::default, |state| state.time_mapping)
}

extern "C" fn segment_loaded_ranges(this: Id, _: Sel) -> Id {
    let Some(state) = SEGMENTS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let values: Vec<Id> = state
        .loaded_ranges
        .iter()
        .map(|range| {
            runtime::send(
                runtime::class_named("NSValue"),
                "valueWithCMTimeRange:",
                &[range as *const CmTimeRange as usize],
            )
        })
        .collect();
    collections::array_autoreleased(&values)
}

extern "C" fn segment_start_date(this: Id, _: Sel) -> Id {
    SEGMENTS.value(this).map_or(0, |state| state.start_date)
}

extern "C" fn segment_interstitial_event(this: Id, _: Sel) -> Id {
    SEGMENTS.value(this).map_or(0, |state| state.interstitial_event)
}

extern "C" fn snapshot_duration(this: Id, _: Sel) -> CmTime {
    SNAPSHOTS.value(this).map_or(CmTime::INVALID, |state| state.duration)
}

extern "C" fn snapshot_current_segment(this: Id, _: Sel) -> Id {
    SNAPSHOTS.value(this).map_or(0, |state| state.current_segment)
}

extern "C" fn snapshot_segments(this: Id, _: Sel) -> Id {
    SNAPSHOTS.value(this).map_or_else(
        || collections::array_autoreleased(&[]),
        |state| collections::array_autoreleased(&state.segments),
    )
}

extern "C" fn snapshot_current_time(this: Id, _: Sel) -> CmTime {
    SNAPSHOTS
        .value(this)
        .map_or(CmTime::INVALID, |state| state.current_time)
}

extern "C" fn snapshot_current_date(this: Id, _: Sel) -> Id {
    SNAPSHOTS.value(this).map_or(0, |state| state.current_date)
}

extern "C" fn snapshot_map_time(
    this: Id,
    _: Sel,
    timeline_time: CmTime,
    segment_out: *mut Id,
    offset_out: *mut CmTime,
) {
    let Some(state) = SNAPSHOTS.value(this) else {
        return;
    };
    let query = timeline_time.seconds().max(0.0);
    let mut chosen = state.segments.last().copied().unwrap_or(0);
    let mut offset = CmTime::new(0, TIMELINE_SCALE);
    for &segment in &state.segments {
        let mapping = segment_time_mapping(segment, 0);
        let start = mapping.target.start.seconds().max(0.0);
        let end = start + mapping.target.duration.seconds().max(0.0);
        if query < end {
            chosen = segment;
            offset = time_from_seconds((query - start).max(0.0), TIMELINE_SCALE);
            break;
        }
        offset = mapping.target.duration;
    }
    if !segment_out.is_null() {
        unsafe { *segment_out = chosen };
    }
    if !offset_out.is_null() {
        unsafe { *offset_out = offset };
    }
}

extern "C" fn timeline_current_snapshot(this: Id, _: Sel) -> Id {
    let item = TIMELINES.value(this).map_or(0, |state| state.item.load_retained());
    let snapshot = build_snapshot(item);
    counted::release(item);
    counted::autorelease(snapshot)
}

extern "C" fn timeline_add_periodic(this: Id, _: Sel, interval: CmTime, queue: usize, block: usize) -> Id {
    let token = runtime::alloc_instance(runtime::class_named("_GBAVPlayerTimeObserver"));
    counted::track(token, drop_timeline_observer);
    if block != 0 {
        let step = if interval.is_numeric() && interval.seconds() > 0.0 {
            interval.seconds().max(MIN_POLL_SECONDS)
        } else {
            MAX_POLL_SECONDS
        };
        TIMELINE_OBSERVERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(
                token,
                TimelineObserver {
                    timeline: WeakSlot::new(this),
                    queue,
                    block: block_copy(block as *mut BlockHeader) as usize,
                    periodic: Some(step),
                    boundaries: Vec::new(),
                    last_time: None,
                },
            );
        run_loop::post_after(MIN_POLL_SECONDS, Box::new(move || poll_timeline_observer(token)));
    }
    counted::autorelease(token)
}

extern "C" fn timeline_add_boundary(
    this: Id,
    _: Sel,
    segment: Id,
    offsets_array: Id,
    queue: usize,
    block: usize,
) -> Id {
    let token = runtime::alloc_instance(runtime::class_named("_GBAVPlayerTimeObserver"));
    counted::track(token, drop_timeline_observer);
    if block != 0 {
        let base = segment_time_mapping(segment, 0).target.start.seconds().max(0.0);
        let selector = runtime::sel("CMTimeValue");
        let times: Vec<f64> = collections::array_items(offsets_array)
            .into_iter()
            .filter_map(|value| {
                let implementation = runtime::imp_for(value, selector)?;
                let read: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
                Some(base + read(value, selector).seconds().max(0.0))
            })
            .collect();
        TIMELINE_OBSERVERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(
                token,
                TimelineObserver {
                    timeline: WeakSlot::new(this),
                    queue,
                    block: block_copy(block as *mut BlockHeader) as usize,
                    periodic: None,
                    boundaries: times,
                    last_time: None,
                },
            );
        run_loop::post_after(MIN_POLL_SECONDS, Box::new(move || poll_timeline_observer(token)));
    }
    counted::autorelease(token)
}

extern "C" fn timeline_remove_observer(_this: Id, _: Sel, token: Id) {
    drop_timeline_observer(token);
}
