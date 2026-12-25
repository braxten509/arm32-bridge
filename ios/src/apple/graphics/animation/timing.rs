//! `CAMediaTiming` state evaluation: begin time, speed, repeats, autoreverse, offset, and fill modes.
//!
//! Used by `super::{program, query, running}` and re-exported from `super` for `pictures` and tests.
//! Uses `super::objects::{anim_fill_mode, number}`, `crate::apple::core_data::string`, and
//! `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: integer-lap tolerance constant, `Timing` and `State` types, `Timing`
//! evaluation methods, and `timing_of` to read timing settings from an animation object.

use super::objects::{anim_fill_mode, number};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;

const WHOLE_LAP_EPSILON: f64 = 1e-9;

/// An animation's `CAMediaTiming` settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub begin: f64,
    pub duration: f64,
    pub speed: f64,
    pub offset: f64,
    pub repeat_count: f64,
    pub repeat_duration: f64,
    pub autoreverses: bool,
    pub forwards: bool,
    pub backwards: bool,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            begin: 0.0,
            duration: 1.0,
            speed: 1.0,
            offset: 0.0,
            repeat_count: 0.0,
            repeat_duration: 0.0,
            autoreverses: false,
            forwards: false,
            backwards: false,
        }
    }
}

/// Where an animation stands at some moment of its parent's time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub started: bool,
    pub ended: bool,
    /// Normalized progress through the simple duration (`0.0..=1.0`), when visible.
    pub progress: Option<f64>,
}

impl Timing {
    /// Returns how long the animation is active in its own local time.
    pub fn active(&self) -> f64 {
        let cycle = self.cycle_duration();
        if self.repeat_duration > 0.0 {
            self.repeat_duration
        } else if self.repeat_count > 0.0 {
            cycle * self.repeat_count
        } else {
            cycle
        }
    }

    /// Evaluates whether the animation has started, ended, and what progress it shows at parent `time`.
    pub fn state(&self, time: f64) -> State {
        if time < self.begin {
            return State {
                started: false,
                ended: false,
                progress: self.backwards.then(|| self.progress_at(self.offset.max(0.0))),
            };
        }
        if self.over(time) {
            return State {
                started: true,
                ended: true,
                progress: self.forwards.then(|| self.end_progress()),
            };
        }
        State {
            started: true,
            ended: false,
            progress: Some(self.progress_at(self.local(time))),
        }
    }

    /// Returns how many complete cycles have elapsed before parent `time` (for cumulative repeats).
    pub fn lap(&self, time: f64) -> f64 {
        let cycle = self.cycle_duration();
        if time < self.begin || cycle <= 0.0 {
            return 0.0;
        }
        if self.over(time) {
            ((self.active() / cycle).ceil() - 1.0).max(0.0)
        } else {
            (self.local(time) / cycle).floor()
        }
    }

    /// How many times the values were gone through by parent `time`, there and back counting as two (1.5: halfway the second).
    pub fn laps_done(&self, time: f64) -> f64 {
        if time < self.begin || self.duration <= 0.0 {
            return -1.0;
        }
        ((time - self.begin) * self.speed).min(self.active()) / self.duration
    }

    /// Returns when the animation finishes in its parent's time (infinity at `speed <= 0` or infinite repeat).
    pub fn end(&self) -> f64 {
        if self.speed <= 0.0 {
            return f64::INFINITY;
        }
        self.begin + self.active() / self.speed
    }

    fn cycle_duration(&self) -> f64 {
        if self.autoreverses {
            2.0 * self.duration
        } else {
            self.duration
        }
    }

    /// Evaluates normalized progress at `local` time within the active interval.
    fn progress_at(&self, local: f64) -> f64 {
        let duration = self.duration;
        if duration <= 0.0 {
            return 1.0;
        }
        let cycle = self.cycle_duration();
        let within = local.rem_euclid(cycle);
        if self.autoreverses && within > duration {
            (cycle - within) / duration
        } else {
            within / duration
        }
    }

    /// Evaluates progress held at the exact end of the active interval.
    fn end_progress(&self) -> f64 {
        let active = self.active();
        let cycle = self.cycle_duration();
        if cycle <= 0.0 || !active.is_finite() {
            return 1.0;
        }
        let laps = active / cycle;
        if (laps - laps.round()).abs() < WHOLE_LAP_EPSILON {
            if self.autoreverses {
                0.0
            } else {
                1.0
            }
        } else {
            self.progress_at(active)
        }
    }

    /// Maps parent `time` into active local time, wrapping `timeOffset` around the active duration.
    fn local(&self, time: f64) -> f64 {
        let (local, active) = ((time - self.begin) * self.speed + self.offset, self.active());
        if active.is_finite() && active > 0.0 && local >= active {
            local.rem_euclid(active)
        } else {
            local.max(0.0)
        }
    }

    /// Reports whether the active duration has elapsed by parent `time`.
    fn over(&self, time: f64) -> bool {
        (time - self.begin) * self.speed >= self.active()
    }
}

/// Reads `CAMediaTiming` properties from `animation`, using `fallback` when its duration is zero.
pub(super) fn timing_of(animation: Id, fallback: f64) -> Timing {
    let fill = string::get(anim_fill_mode(animation, 0));
    let duration = number(animation, "duration", 0.0);
    Timing {
        begin: number(animation, "beginTime", 0.0),
        duration: if duration > 0.0 { duration } else { fallback },
        speed: number(animation, "speed", 1.0),
        offset: number(animation, "timeOffset", 0.0),
        repeat_count: number(animation, "repeatCount", 0.0),
        repeat_duration: number(animation, "repeatDuration", 0.0),
        autoreverses: number(animation, "autoreverses", 0.0) != 0.0,
        forwards: matches!(fill.as_str(), "forwards" | "both"),
        backwards: matches!(fill.as_str(), "backwards" | "both"),
    }
}
