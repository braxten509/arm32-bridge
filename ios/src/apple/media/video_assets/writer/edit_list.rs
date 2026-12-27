//! Where each written track lies in the movie: the edit list of one that starts late or ends early.
//!
//! Used by `super::boxes`, which also gives it the box packing.
//!
//! Main parts, in order: `Placement` and `build_edts`.

use super::boxes::{track_duration_in_movie_scale, wrap_box, wrap_full_box, FIXED_ONE};
use super::movie::{Track, MOVIE_SCALE};

/// Where a track lies in the movie, in the movie's ticks.
pub(super) struct Placement {
    /// Nothing of the track before this.
    pub(super) delay: u64,
    /// How long it shows after that.
    pub(super) shown: u64,
    /// It shows less than it holds.
    cut: bool,
}

impl Placement {
    pub(super) fn of(track: &Track) -> Placement {
        let scale = u64::from(track.scale.max(1));
        let first = track.entries.iter().map(|entry| entry.present).min().unwrap_or(0);
        let delay = (first.max(0) as u64).saturating_mul(u64::from(MOVIE_SCALE)) / scale;
        let held = track_duration_in_movie_scale(track);
        let most = track.show_until.map_or(u64::MAX, |end| {
            ((end * f64::from(MOVIE_SCALE)).round() as u64).saturating_sub(delay)
        });
        Placement {
            delay,
            shown: held.min(most),
            cut: held > most,
        }
    }

    pub(super) fn duration(&self) -> u64 {
        if self.shown == 0 {
            0
        } else {
            self.delay + self.shown
        }
    }
}

/// The edit list of a track that starts late or is cut short: empty time first, then its samples.
pub(super) fn build_edts(track: &Track, placement: &Placement) -> Option<Vec<u8>> {
    if placement.shown == 0 || (placement.delay == 0 && !placement.cut) {
        return None;
    }
    // Media time of the first picture shown, counted from the first decode.
    let first = track.entries.iter().map(|entry| entry.present).min().unwrap_or(0);
    let media_start = (first - track.entries.first().map_or(0, |entry| entry.decode)).max(0);
    let mut edits = vec![(placement.shown, media_start)];
    if placement.delay > 0 {
        edits.insert(0, (placement.delay, -1));
    }
    let mut body = Vec::new();
    body.extend_from_slice(&(edits.len() as u32).to_be_bytes());
    for (duration, media_time) in edits {
        body.extend_from_slice(&duration.to_be_bytes());
        body.extend_from_slice(&media_time.to_be_bytes());
        body.extend_from_slice(&FIXED_ONE.to_be_bytes());
    }
    Some(wrap_box(b"edts", &wrap_full_box(b"elst", 1, 0, &body)))
}
