//! `AVAssetTrackSegment`, `AVCompositionTrackSegment`, `AVAssetTrackGroup`, and segment editing math.
//!
//! Used by `super::{asset_metadata, compositions, mod, movies}` to represent track time mappings,
//! alternate track groups, and real insert/remove/scale timeline operations on tracks.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::media::core_video`,
//! `crate::apple::shared::{counted, held, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: shared segment timeline math (`TrackSegmentRecord` and edit operations),
//! `register`, `AVAssetTrackSegment` / `AVCompositionTrackSegment` handlers, and `AVAssetTrackGroup`.

use crate::apple::core_data::collections;
use crate::apple::media::core_video::{
    combine_times, compare_times, time_from_seconds, CmTime, CmTimeMapping, CmTimeRange, TIME_INDEFINITE, TIME_VALID,
};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_EDIT_TIMESCALE: i32 = 600;
const OBJECT_SIZE_WITH_VALUE: usize = 16;

/// One segment in an editable track timeline (`AVCompositionTrack` or `AVMovieTrack`).
#[derive(Clone, Debug)]
pub(super) struct TrackSegmentRecord {
    pub(super) source_url: Id,
    pub(super) source_track_id: i32,
    pub(super) mapping: CmTimeMapping,
}

impl Drop for TrackSegmentRecord {
    fn drop(&mut self) {
        counted::release(self.source_url);
    }
}

impl TrackSegmentRecord {
    /// Creates a new retained segment record with a media source reference.
    pub(super) fn with_source(source_url: Id, source_track_id: i32, mapping: CmTimeMapping) -> Self {
        Self {
            source_url: counted::retain(source_url),
            source_track_id,
            mapping,
        }
    }

    /// Creates an empty segment record covering `target`.
    pub(super) fn empty(target: CmTimeRange) -> Self {
        Self {
            source_url: 0,
            source_track_id: 0,
            mapping: CmTimeMapping {
                source: CmTimeRange {
                    start: CmTime::INVALID,
                    duration: CmTime::INVALID,
                },
                target,
            },
        }
    }

    /// Clones this record while properly retaining `source_url`.
    pub(super) fn duplicate(&self) -> Self {
        Self {
            source_url: counted::retain(self.source_url),
            source_track_id: self.source_track_id,
            mapping: self.mapping,
        }
    }

    /// Reports whether this segment represents empty time (invalid source range).
    pub(super) fn is_empty(&self) -> bool {
        self.mapping.source.start.flags & TIME_VALID == 0 || self.mapping.source.duration.flags & TIME_VALID == 0
    }
}

struct SegmentState {
    mapping: CmTimeMapping,
    source_url: Id,
    source_track_id: i32,
}

impl Drop for SegmentState {
    fn drop(&mut self) {
        counted::release(self.source_url);
    }
}

struct GroupState {
    track_ids: Vec<i32>,
}

static SEGMENTS: Kind<SegmentState> = Kind::new("AVAssetTrackSegment");
static TRACK_GROUPS: Kind<GroupState> = Kind::new("AVAssetTrackGroup");

/// Registers `AVAssetTrackSegment`, `AVCompositionTrackSegment`, and `AVAssetTrackGroup`.
pub(super) fn register() {
    SEGMENTS.define();
    let segment = SEGMENTS.class();
    methods(
        segment,
        &[
            ("timeMapping", segment_time_mapping as usize),
            ("isEmpty", segment_is_empty as usize),
            ("isEqual:", segment_is_equal as usize),
            ("hash", segment_hash as usize),
        ],
    );

    let composition_segment = define_class(
        "AVCompositionTrackSegment",
        "AVAssetTrackSegment",
        OBJECT_SIZE_WITH_VALUE,
    );
    class_methods(
        composition_segment,
        &[
            (
                "compositionTrackSegmentWithURL:trackID:sourceTimeRange:targetTimeRange:",
                composition_segment_make_url as usize,
            ),
            (
                "compositionTrackSegmentWithTimeRange:",
                composition_segment_make_empty as usize,
            ),
        ],
    );
    methods(
        composition_segment,
        &[
            (
                "initWithURL:trackID:sourceTimeRange:targetTimeRange:",
                composition_segment_init_url as usize,
            ),
            ("initWithTimeRange:", composition_segment_init_empty as usize),
            ("sourceURL", composition_segment_source_url as usize),
            ("sourceTrackID", composition_segment_source_track_id as usize),
        ],
    );

    TRACK_GROUPS.define();
    let group = TRACK_GROUPS.class();
    methods(
        group,
        &[
            ("trackIDs", group_track_ids as usize),
            ("copyWithZone:", group_copy as usize),
            ("isEqual:", group_is_equal as usize),
            ("hash", group_hash as usize),
        ],
    );
}

/// Creates a `+1` retained `AVAssetTrackSegment` from `mapping`.
pub(super) fn make_track_segment(mapping: CmTimeMapping) -> Id {
    SEGMENTS.make(SegmentState {
        mapping,
        source_url: 0,
        source_track_id: 0,
    })
}

/// Creates a `+1` retained `AVCompositionTrackSegment` from `record`.
pub(super) fn make_composition_segment(record: &TrackSegmentRecord) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("AVCompositionTrackSegment"));
    SEGMENTS.adopt(
        instance,
        SegmentState {
            mapping: record.mapping,
            source_url: counted::retain(record.source_url),
            source_track_id: record.source_track_id,
        },
    )
}

/// Reads the `TrackSegmentRecord` inside an `AVAssetTrackSegment` or `AVCompositionTrackSegment`.
pub(super) fn record_from_segment(object: Id) -> Option<TrackSegmentRecord> {
    let state = SEGMENTS.value(object)?;
    Some(TrackSegmentRecord {
        source_url: counted::retain(state.source_url),
        source_track_id: state.source_track_id,
        mapping: state.mapping,
    })
}

/// Creates a `+1` retained `AVAssetTrackGroup` for `track_ids`.
pub(super) fn make_track_group(track_ids: Vec<i32>) -> Id {
    TRACK_GROUPS.make(GroupState { track_ids })
}

/// Returns total duration of `records` in seconds (`NaN` if any segment has indefinite duration).
pub(super) fn total_duration_seconds(records: &[TrackSegmentRecord]) -> f64 {
    let mut total = 0.0f64;
    for record in records {
        if record.mapping.target.duration.flags & TIME_INDEFINITE != 0 {
            return f64::NAN;
        }
        let start = record.mapping.target.start.seconds().max(0.0);
        let length = record.mapping.target.duration.seconds().max(0.0);
        total = total.max(start + length);
    }
    total
}

fn range_contains_exact(range: &CmTimeRange, track_time: &CmTime) -> bool {
    if !range.start.is_numeric() || !range.duration.is_numeric() {
        return false;
    }
    if compare_times(track_time, &range.start) < 0 {
        return false;
    }
    let zero = CmTime::new(0, 1);
    if compare_times(&range.duration, &zero) <= 0 {
        return compare_times(track_time, &range.start) == 0;
    }
    let end = combine_times(&range.start, &range.duration, false);
    compare_times(track_time, &end) < 0
}

/// Maps `track_time` through `mappings` to the corresponding source sample presentation time using `[start, end)`.
pub(super) fn map_track_time(mappings: &[CmTimeMapping], track_time: CmTime) -> CmTime {
    if !track_time.is_numeric() {
        return CmTime::INVALID;
    }
    let Some(index) = segment_index_for_time(mappings, track_time) else {
        return CmTime::INVALID;
    };
    let mapping = mappings[index];
    if !mapping.source.start.is_numeric() || !mapping.source.duration.is_numeric() {
        return CmTime::INVALID;
    }
    let offset = combine_times(&track_time, &mapping.target.start, true);
    let target_duration = mapping.target.duration.seconds();
    let ratio = if target_duration > 0.0 {
        (offset.seconds() / target_duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let source_seconds = mapping.source.start.seconds() + ratio * mapping.source.duration.seconds();
    let scale = mapping.source.start.timescale.max(DEFAULT_EDIT_TIMESCALE);
    time_from_seconds(source_seconds, scale)
}

/// Finds the index of the segment whose half-open target range `[start, end)` contains `track_time`.
pub(super) fn segment_index_for_time(mappings: &[CmTimeMapping], track_time: CmTime) -> Option<usize> {
    if !track_time.is_numeric() {
        return None;
    }
    mappings
        .iter()
        .position(|mapping| range_contains_exact(&mapping.target, &track_time))
}

/// Recomputes contiguous target start times for all segments starting from 0.
pub(super) fn normalize_targets(records: &mut [TrackSegmentRecord]) {
    let mut cursor = 0.0f64;
    for record in records.iter_mut() {
        if record.mapping.target.duration.flags & TIME_INDEFINITE != 0 {
            let scale = record.mapping.target.start.timescale.max(DEFAULT_EDIT_TIMESCALE);
            record.mapping.target = CmTimeRange {
                start: time_from_seconds(cursor, scale),
                duration: CmTime::INDEFINITE,
            };
            continue;
        }
        let scale = record.mapping.target.duration.timescale.max(DEFAULT_EDIT_TIMESCALE);
        let duration = record.mapping.target.duration.seconds().max(0.0);
        record.mapping.target = CmTimeRange {
            start: time_from_seconds(cursor, scale),
            duration: time_from_seconds(duration, scale),
        };
        cursor += duration;
    }
}

/// Drops trailing empty segments after the last media segment so empty time past media does not grow duration.
pub(super) fn trim_trailing_empty(records: &mut Vec<TrackSegmentRecord>) {
    while records.last().is_some_and(TrackSegmentRecord::is_empty) {
        records.pop();
    }
}

/// Inserts `inserted` at `at_seconds`, splitting any segment straddling `at_seconds` and padding with empty time if past end.
pub(super) fn insert_record(records: &mut Vec<TrackSegmentRecord>, mut inserted: TrackSegmentRecord, at_seconds: f64) {
    let insert_at = at_seconds.max(0.0);
    let total = total_duration_seconds(records);
    let mut updated = Vec::with_capacity(records.len() + 2);
    if insert_at >= total {
        updated.append(records);
        let gap = insert_at - total;
        if gap > 1e-6 {
            updated.push(TrackSegmentRecord::empty(CmTimeRange {
                start: time_from_seconds(total, DEFAULT_EDIT_TIMESCALE),
                duration: time_from_seconds(gap, DEFAULT_EDIT_TIMESCALE),
            }));
        }
        inserted.mapping.target.start = time_from_seconds(insert_at, DEFAULT_EDIT_TIMESCALE);
        updated.push(inserted);
    } else {
        let mut placed = false;
        for record in records.drain(..) {
            let start = record.mapping.target.start.seconds().max(0.0);
            let length = record.mapping.target.duration.seconds().max(0.0);
            let end = start + length;
            if !placed && insert_at <= start + 1e-6 {
                updated.push(inserted.duplicate());
                placed = true;
                updated.push(record);
            } else if !placed && insert_at < end - 1e-6 {
                let (left, right) = split_record(&record, insert_at - start);
                updated.push(left);
                updated.push(inserted.duplicate());
                placed = true;
                updated.push(right);
            } else {
                updated.push(record);
            }
        }
        if !placed {
            updated.push(inserted);
        }
    }
    normalize_targets(&mut updated);
    trim_trailing_empty(&mut updated);
    *records = updated;
}

/// Removes `[start_seconds, start_seconds + duration_seconds)` from `records`, closing the gap.
pub(super) fn remove_range(records: &mut Vec<TrackSegmentRecord>, start_seconds: f64, duration_seconds: f64) {
    let remove_start = start_seconds.max(0.0);
    let remove_end = remove_start + duration_seconds.max(0.0);
    if remove_end <= remove_start {
        return;
    }
    let mut updated = Vec::with_capacity(records.len());
    for record in records.drain(..) {
        let start = record.mapping.target.start.seconds().max(0.0);
        let length = record.mapping.target.duration.seconds().max(0.0);
        let end = start + length;
        if end <= remove_start + 1e-6 || start >= remove_end - 1e-6 {
            updated.push(record);
            continue;
        }
        if start < remove_start - 1e-6 {
            let (left, _) = split_record(&record, remove_start - start);
            updated.push(left);
        }
        if end > remove_end + 1e-6 {
            let (_, right) = split_record(&record, remove_end - start);
            updated.push(right);
        }
    }
    normalize_targets(&mut updated);
    trim_trailing_empty(&mut updated);
    *records = updated;
}

/// Scales the portion of `records` inside `[start_seconds, start_seconds + old_duration)` to `new_duration`.
pub(super) fn scale_range(
    records: &mut Vec<TrackSegmentRecord>,
    start_seconds: f64,
    old_duration: f64,
    new_duration: f64,
) {
    if old_duration <= 1e-6 || new_duration < 0.0 {
        return;
    }
    if new_duration <= 1e-6 {
        remove_range(records, start_seconds, old_duration);
        return;
    }
    let scale_start = start_seconds.max(0.0);
    let scale_end = scale_start + old_duration;
    let factor = new_duration / old_duration;
    let mut updated = Vec::with_capacity(records.len() + 2);
    for record in records.drain(..) {
        let start = record.mapping.target.start.seconds().max(0.0);
        let length = record.mapping.target.duration.seconds().max(0.0);
        let end = start + length;
        if end <= scale_start + 1e-6 || start >= scale_end - 1e-6 {
            updated.push(record);
            continue;
        }
        let mut middle = record;
        if start < scale_start - 1e-6 {
            let (left, rest) = split_record(&middle, scale_start - start);
            updated.push(left);
            middle = rest;
        }
        let middle_start = middle.mapping.target.start.seconds().max(0.0);
        let middle_length = middle.mapping.target.duration.seconds().max(0.0);
        let mut tail = None;
        if middle_start + middle_length > scale_end + 1e-6 {
            let (inside, right) = split_record(&middle, scale_end - middle_start);
            middle = inside;
            tail = Some(right);
        }
        let inside_length = middle.mapping.target.duration.seconds().max(0.0);
        let scale = middle.mapping.target.duration.timescale.max(DEFAULT_EDIT_TIMESCALE);
        middle.mapping.target.duration = time_from_seconds(inside_length * factor, scale);
        updated.push(middle);
        if let Some(right) = tail {
            updated.push(right);
        }
    }
    normalize_targets(&mut updated);
    trim_trailing_empty(&mut updated);
    *records = updated;
}

/// Validates that `records` form contiguous non-overlapping target ranges starting at zero.
pub(super) fn validate_records(records: &[TrackSegmentRecord]) -> Result<(), &'static str> {
    let mut expected = 0.0f64;
    for record in records {
        if !record.mapping.target.start.is_numeric() || !record.mapping.target.duration.is_numeric() {
            return Err("Track segment target time range must be valid");
        }
        let start = record.mapping.target.start.seconds();
        let duration = record.mapping.target.duration.seconds();
        if duration < 0.0 {
            return Err("Track segment target duration cannot be negative");
        }
        if (start - expected).abs() > 1e-3 {
            return Err("Track segments must be contiguous starting at zero");
        }
        expected += duration;
    }
    Ok(())
}

fn split_record(record: &TrackSegmentRecord, offset_seconds: f64) -> (TrackSegmentRecord, TrackSegmentRecord) {
    let target_start = record.mapping.target.start.seconds().max(0.0);
    let target_duration = record.mapping.target.duration.seconds().max(0.0);
    let clamped = offset_seconds.clamp(0.0, target_duration);
    let ratio = if target_duration > 0.0 {
        clamped / target_duration
    } else {
        0.0
    };
    let target_scale = record.mapping.target.duration.timescale.max(DEFAULT_EDIT_TIMESCALE);
    let left_target = CmTimeRange {
        start: time_from_seconds(target_start, target_scale),
        duration: time_from_seconds(clamped, target_scale),
    };
    let right_target = CmTimeRange {
        start: time_from_seconds(target_start + clamped, target_scale),
        duration: time_from_seconds((target_duration - clamped).max(0.0), target_scale),
    };
    if record.is_empty() {
        return (
            TrackSegmentRecord::empty(left_target),
            TrackSegmentRecord::empty(right_target),
        );
    }
    let source_start = record.mapping.source.start.seconds().max(0.0);
    let source_duration = record.mapping.source.duration.seconds().max(0.0);
    let source_scale = record.mapping.source.duration.timescale.max(DEFAULT_EDIT_TIMESCALE);
    let source_split = source_duration * ratio;
    let left_source = CmTimeRange {
        start: time_from_seconds(source_start, source_scale),
        duration: time_from_seconds(source_split, source_scale),
    };
    let right_source = CmTimeRange {
        start: time_from_seconds(source_start + source_split, source_scale),
        duration: time_from_seconds((source_duration - source_split).max(0.0), source_scale),
    };
    (
        TrackSegmentRecord::with_source(
            record.source_url,
            record.source_track_id,
            CmTimeMapping {
                source: left_source,
                target: left_target,
            },
        ),
        TrackSegmentRecord::with_source(
            record.source_url,
            record.source_track_id,
            CmTimeMapping {
                source: right_source,
                target: right_target,
            },
        ),
    )
}

extern "C" fn segment_time_mapping(this: Id, _: Sel) -> CmTimeMapping {
    SEGMENTS
        .value(this)
        .map_or_else(CmTimeMapping::default, |state| state.mapping)
}

extern "C" fn segment_is_empty(this: Id, _: Sel) -> bool {
    SEGMENTS.value(this).is_none_or(|state| {
        state.mapping.source.start.flags & TIME_VALID == 0 || state.mapping.source.duration.flags & TIME_VALID == 0
    })
}

extern "C" fn segment_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let (Some(first), Some(second)) = (SEGMENTS.value(this), SEGMENTS.value(other)) else {
        return false;
    };
    compare_times(&first.mapping.source.start, &second.mapping.source.start) == 0
        && compare_times(&first.mapping.source.duration, &second.mapping.source.duration) == 0
        && compare_times(&first.mapping.target.start, &second.mapping.target.start) == 0
        && compare_times(&first.mapping.target.duration, &second.mapping.target.duration) == 0
        && first.source_track_id == second.source_track_id
}

extern "C" fn segment_hash(this: Id, _: Sel) -> usize {
    let Some(state) = SEGMENTS.value(this) else {
        return 0;
    };
    (state.mapping.target.start.value as usize)
        .wrapping_mul(31)
        .wrapping_add(state.mapping.target.duration.value as usize)
        .wrapping_add(state.source_track_id as usize)
}

extern "C" fn composition_segment_make_url(
    class: Class,
    _: Sel,
    url: Id,
    track_id: i32,
    source_range: CmTimeRange,
    target_range: CmTimeRange,
) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(composition_segment_init_url(
        instance,
        0,
        url,
        track_id,
        source_range,
        target_range,
    ))
}

extern "C" fn composition_segment_make_empty(class: Class, _: Sel, target_range: CmTimeRange) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(composition_segment_init_empty(instance, 0, target_range))
}

extern "C" fn composition_segment_init_url(
    this: Id,
    _: Sel,
    url: Id,
    track_id: i32,
    source_range: CmTimeRange,
    target_range: CmTimeRange,
) -> Id {
    SEGMENTS.adopt(
        this,
        SegmentState {
            mapping: CmTimeMapping {
                source: source_range,
                target: target_range,
            },
            source_url: counted::retain(url),
            source_track_id: track_id,
        },
    )
}

extern "C" fn composition_segment_init_empty(this: Id, _: Sel, target_range: CmTimeRange) -> Id {
    SEGMENTS.adopt(
        this,
        SegmentState {
            mapping: CmTimeMapping {
                source: CmTimeRange {
                    start: CmTime::INVALID,
                    duration: CmTime::INVALID,
                },
                target: target_range,
            },
            source_url: 0,
            source_track_id: 0,
        },
    )
}

extern "C" fn composition_segment_source_url(this: Id, _: Sel) -> Id {
    SEGMENTS.value(this).map_or(0, |state| state.source_url)
}

extern "C" fn composition_segment_source_track_id(this: Id, _: Sel) -> i32 {
    SEGMENTS.value(this).map_or(0, |state| state.source_track_id)
}

extern "C" fn group_track_ids(this: Id, _: Sel) -> Id {
    let Some(state) = TRACK_GROUPS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let numbers: Vec<Id> = state
        .track_ids
        .iter()
        .map(|&track_id| collections::number_int(i64::from(track_id)))
        .collect();
    let array = collections::array_autoreleased(&numbers);
    for number in numbers {
        counted::release(number);
    }
    array
}

extern "C" fn group_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn group_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    match (TRACK_GROUPS.value(this), TRACK_GROUPS.value(other)) {
        (Some(first), Some(second)) => first.track_ids == second.track_ids,
        _ => false,
    }
}

extern "C" fn group_hash(this: Id, _: Sel) -> usize {
    TRACK_GROUPS.value(this).map_or(0, |state| {
        state.track_ids.iter().fold(0usize, |hash, &track_id| {
            hash.wrapping_mul(31).wrapping_add(track_id as usize)
        })
    })
}
