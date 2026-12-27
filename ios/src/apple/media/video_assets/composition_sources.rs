//! What a composition's track says about the films it holds: formats, rates, sizes and scales.
//!
//! Used by `super::composition_tracks`, which registers these answers on `AVCompositionTrack`. Uses
//! `super::{composition_tracks, compositions, tracks}`, `media::core_video` and `shared::counted`.
//!
//! A composition keeps only where its pieces come from, so each answer reads the films again: the formats of all
//! of them, how many samples a second there are on the whole, and the size of the first.
//!
//! Main parts, in order: `Source`, the pieces with a film, and the answers.

use super::super::core_video::{CmTime, CmTimeRange};
use super::composition_tracks::track_segments_snapshot;
use super::compositions::url_path_of;
use super::segments::TrackSegmentRecord;
use super::tracks::{format_descriptions, least_frame_duration};
use super::{file_tracks, TrackInfo, VIDEO};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Id, Sel};

/// A piece of a composition's track with the track of the film it comes from.
struct Source {
    path: String,
    info: TrackInfo,
    /// How long the piece is in its film, and in the composition.
    taken: f64,
    shown: f64,
}

impl Source {
    fn of(record: &TrackSegmentRecord) -> Option<Source> {
        if record.is_empty() {
            return None;
        }
        let path = url_path_of(record.source_url)?;
        let infos = file_tracks(&path).ok()?;
        let info = infos.into_iter().find(|info| info.id == record.source_track_id)?;
        Some(Source {
            path,
            info,
            taken: record.mapping.source.duration.seconds(),
            shown: record.mapping.target.duration.seconds(),
        })
    }

    /// `whole`, which the film's track has in all its time, for the time taken of it.
    fn part_of(&self, whole: f64) -> f64 {
        match self.info.seconds() {
            seconds if seconds > 0.0 => whole / seconds * self.taken,
            _ => 0.0,
        }
    }
}

fn sources(track: Id) -> Vec<Source> {
    let records = track_segments_snapshot(track).unwrap_or_default();
    records.iter().filter_map(Source::of).collect()
}

/// How much of something there is in a second of what is shown, leaving out empty times.
fn per_second(sources: &[Source], amount: impl Fn(&Source) -> f64) -> f32 {
    let shown: f64 = sources.iter().map(|source| source.shown).sum();
    let all: f64 = sources.iter().map(amount).sum();
    if shown > 0.0 {
        (all / shown) as f32
    } else {
        0.0
    }
}

/// The size of the first film in the track, and none without one.
pub(super) fn size_of_sources(track: Id) -> Size {
    let sources = sources(track);
    let first = sources.iter().find(|source| source.info.media == VIDEO);
    first.map_or_else(Size::default, |source| Size {
        width: source.info.width,
        height: source.info.height,
    })
}

// ----- The answers -----

/// `-formatDescriptions`: those of each film, a film that comes more than once only the first time.
pub(super) extern "C" fn formats(this: Id, _: Sel) -> Id {
    let mut seen: Vec<(String, i32)> = Vec::new();
    let mut found = Vec::new();
    for source in sources(this) {
        let place = (source.path.clone(), source.info.id);
        if !seen.contains(&place) {
            seen.push(place);
            found.extend(format_descriptions(Some(source.path), &source.info));
        }
    }
    let list = collections::array_from(&found);
    for description in found {
        counted::release(description);
    }
    counted::autorelease(list)
}

/// `-nominalFrameRate`: samples a second as shown, so a stretched film has fewer.
pub(super) extern "C" fn frame_rate(this: Id, _: Sel) -> f32 {
    per_second(&sources(this), |source| source.part_of(source.info.samples as f64))
}

/// `-estimatedDataRate`: bits a second as shown.
pub(super) extern "C" fn data_rate(this: Id, _: Sel) -> f32 {
    per_second(&sources(this), |source| {
        let bytes = std::fs::metadata(&source.path).map_or(0, |file| file.len());
        source.part_of(bytes as f64 * 8.0)
    })
}

/// `-minFrameDuration`: the shortest of all films.
pub(super) extern "C" fn shortest_frame(this: Id, _: Sel) -> CmTime {
    let sources = sources(this);
    let frames = sources.iter().map(|source| least_frame_duration(&source.info));
    frames
        .filter(CmTime::is_numeric)
        .min_by(|one, other| one.seconds().total_cmp(&other.seconds()))
        .unwrap_or(CmTime::INVALID)
}

/// The time range of a track without any piece.
pub(super) const NO_RANGE: CmTimeRange = CmTimeRange {
    start: CmTime::INVALID,
    duration: CmTime::INVALID,
};
