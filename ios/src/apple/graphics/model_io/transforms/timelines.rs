//! What an `MDLTransform` holds: each of its four parts has a timeline of its own.
//!
//! Used by `super::methods` and `super::matrices`. Uses `super::TransformSample`.
//!
//! Main parts, in order: `Timeline` (one part) and `TransformState` (all four).

use super::TransformSample;

/// One part of a transform, such as its scale: the same at all times until a time is named.
#[derive(Clone)]
pub(super) struct Timeline {
    /// The times in order, each with its value; none while the part is the same at all times.
    points: Vec<(f64, [f64; 3])>,
    /// What was set last, which the calls without a time answer.
    pub(super) latest: [f64; 3],
}

impl Timeline {
    fn steady(value: [f64; 3]) -> Self {
        Self {
            points: Vec::new(),
            latest: value,
        }
    }

    /// Sets the value for all times.
    pub(super) fn set(&mut self, value: [f64; 3]) {
        *self = Self::steady(value);
    }

    fn set_at(&mut self, time: f64, value: [f64; 3]) {
        self.latest = value;
        match self.points.binary_search_by(|point| point.0.total_cmp(&time)) {
            Ok(slot) => self.points[slot].1 = value,
            Err(slot) => self.points.insert(slot, (time, value)),
        }
    }

    /// The value at a time: straight from one point to the next, and steady before the first and after the last.
    fn at(&self, time: f64) -> [f64; 3] {
        let next = self.points.partition_point(|point| point.0 <= time);
        let Some(&(end, target)) = self.points.get(next) else {
            return self.points.last().map_or(self.latest, |point| point.1);
        };
        let Some(&(start, value)) = next.checked_sub(1).and_then(|before| self.points.get(before)) else {
            return target;
        };
        let fraction = (time - start) / (end - start);
        std::array::from_fn(|axis| value[axis] + (target[axis] - value[axis]) * fraction)
    }
}

#[derive(Clone)]
pub(super) struct TransformState {
    pub(super) translation: Timeline,
    pub(super) rotation: Timeline,
    pub(super) scale: Timeline,
    pub(super) shear: Timeline,
    /// The time that was named last; `matrix` is the transform then.
    named_time: f64,
    pub(super) resets_transform: bool,
}

impl Default for TransformState {
    fn default() -> Self {
        Self::steady(TransformSample::default(), false)
    }
}

impl TransformState {
    /// A transform that is the same at all times.
    pub(super) fn steady(sample: TransformSample, resets_transform: bool) -> Self {
        Self {
            translation: Timeline::steady(sample.translation),
            rotation: Timeline::steady(sample.rotation),
            scale: Timeline::steady(sample.scale),
            shear: Timeline::steady(sample.shear),
            named_time: 0.0,
            resets_transform,
        }
    }

    fn parts(&self) -> [&Timeline; 4] {
        [&self.translation, &self.rotation, &self.scale, &self.shear]
    }

    /// Sets one part, chosen by `part`, at a time.
    pub(super) fn set_part(&mut self, part: fn(&mut Self) -> &mut Timeline, time: f64, value: [f64; 3]) {
        part(self).set_at(time, value);
        self.named_time = time;
    }

    /// Sets all four parts at a time.
    pub(super) fn set_all(&mut self, time: f64, sample: &TransformSample) {
        self.set_part(|state| &mut state.translation, time, sample.translation);
        self.set_part(|state| &mut state.rotation, time, sample.rotation);
        self.set_part(|state| &mut state.scale, time, sample.scale);
        self.set_part(|state| &mut state.shear, time, sample.shear);
    }

    pub(super) fn sample_at(&self, time: f64) -> TransformSample {
        TransformSample {
            translation: self.translation.at(time),
            rotation: self.rotation.at(time),
            scale: self.scale.at(time),
            shear: self.shear.at(time),
        }
    }

    /// The transform at the time that was named last.
    pub(super) fn plain_sample(&self) -> TransformSample {
        self.sample_at(self.named_time)
    }

    /// The times that were named, in order.
    fn named_times(&self) -> Vec<f64> {
        let points = self.parts().into_iter().flat_map(|part| &part.points);
        let mut times: Vec<f64> = points.map(|point| point.0).collect();
        times.sort_by(f64::total_cmp);
        times.dedup();
        times
    }

    /// The first and the last named time.
    pub(super) fn time_span(&self) -> (f64, f64) {
        let times = self.named_times();
        let edge = |time: Option<&f64>| time.copied().unwrap_or(0.0);
        (edge(times.first()), edge(times.last()))
    }

    /// The named times after one more for the parts that are the same at all times, as Apple lists them.
    pub(super) fn key_times(&self) -> Vec<f64> {
        let mut times = self.named_times();
        if self.parts().iter().any(|part| part.points.is_empty()) {
            times.insert(0, 0.0);
        }
        times
    }
}
