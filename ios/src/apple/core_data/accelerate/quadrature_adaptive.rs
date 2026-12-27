//! Adaptive Gauss-Kronrod drivers (`QAG`, `QAGS`), workspace storage, and Wynn's epsilon table.
//!
//! Used by `super::quadrature`. Uses `super::quadrature_rules::{rule_for_points, Rule}` and
//! `super::quadrature::{evaluate_rule, tolerance_bound, DomainTransform, IntegrandCallback}`.
//!
//! Main parts, in order: `IntervalEstimate`, `IntervalStorage` (caller workspace or owned `Vec`),
//! `integrate_qag`, `integrate_qags`, interval selection helpers, and `EpsilonTable`.

use std::ffi::c_void;
use std::mem::{align_of, size_of, MaybeUninit};

use super::quadrature::{
    evaluate_rule, tolerance_bound, DomainTransform, IntegrandCallback, STATUS_BAD_INTEGRAND, STATUS_INVALID_ARG,
    STATUS_MAX_EVAL, STATUS_SUCCESS,
};
use super::quadrature_rules::{rule_for_points, Rule};

const DEFAULT_MAX_INTERVALS: usize = 200;

#[derive(Clone, Copy)]
pub(super) struct IntervalEstimate {
    pub lower: f64,
    pub upper: f64,
    pub result: f64,
    pub error: f64,
    pub level: usize,
}

/// Interval list backed by either the caller's workspace buffer (zero heap allocation) or a `Vec`.
pub(super) enum IntervalStorage<'a> {
    Workspace {
        slots: &'a mut [MaybeUninit<IntervalEstimate>],
        length: usize,
    },
    Owned(Vec<IntervalEstimate>),
}

impl<'a> IntervalStorage<'a> {
    pub(super) fn from_workspace(
        workspace: *mut c_void,
        workspace_size: usize,
        requested: usize,
    ) -> Option<(Self, usize)> {
        if workspace.is_null() {
            let limit = if requested == 0 {
                DEFAULT_MAX_INTERVALS
            } else {
                requested
            };
            return Some((Self::Owned(Vec::with_capacity(limit)), limit));
        }
        let align = align_of::<IntervalEstimate>();
        let address = workspace as usize;
        let padding = (align - (address % align)) % align;
        if workspace_size <= padding {
            return None;
        }
        let capacity = (workspace_size - padding) / size_of::<IntervalEstimate>();
        if capacity == 0 {
            return None;
        }
        let limit = if requested == 0 {
            capacity.min(DEFAULT_MAX_INTERVALS)
        } else if capacity < requested {
            return None;
        } else {
            requested
        };
        let aligned = (address + padding) as *mut MaybeUninit<IntervalEstimate>;
        let slots = unsafe { std::slice::from_raw_parts_mut(aligned, capacity) };
        Some((Self::Workspace { slots, length: 0 }, limit))
    }

    fn len(&self) -> usize {
        match self {
            Self::Workspace { length, .. } => *length,
            Self::Owned(items) => items.len(),
        }
    }

    fn as_slice(&self) -> &[IntervalEstimate] {
        match self {
            Self::Workspace { slots, length } => unsafe {
                std::slice::from_raw_parts(slots.as_ptr().cast::<IntervalEstimate>(), *length)
            },
            Self::Owned(items) => items.as_slice(),
        }
    }

    fn push(&mut self, item: IntervalEstimate) {
        match self {
            Self::Workspace { slots, length } => {
                slots[*length].write(item);
                *length += 1;
            }
            Self::Owned(items) => items.push(item),
        }
    }

    fn swap_remove(&mut self, index: usize) -> IntervalEstimate {
        match self {
            Self::Workspace { slots, length } => {
                let removed = unsafe { slots[index].assume_init() };
                *length -= 1;
                if index < *length {
                    let last = unsafe { slots[*length].assume_init() };
                    slots[index].write(last);
                }
                removed
            }
            Self::Owned(items) => items.swap_remove(index),
        }
    }
}

/// Wynn's epsilon extrapolation table for QAGS convergence acceleration.
struct EpsilonTable {
    entries: Vec<f64>,
    last_results: [f64; 3],
    result_count: usize,
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn integrate_qag(
    callback: IntegrandCallback,
    argument: *mut c_void,
    lower: f64,
    upper: f64,
    rule: &Rule,
    absolute_tolerance: f64,
    relative_tolerance: f64,
    max_intervals: usize,
    intervals: &mut IntervalStorage<'_>,
) -> (f64, f64, i32) {
    let (initial_value, initial_error, _, _) =
        evaluate_rule(callback, argument, DomainTransform::Finite, lower, upper, rule);
    if !initial_value.is_finite() {
        return (initial_value, f64::NAN, STATUS_BAD_INTEGRAND);
    }
    if initial_error <= tolerance_bound(initial_value, absolute_tolerance, relative_tolerance) {
        return (initial_value, initial_error, STATUS_SUCCESS);
    }
    if max_intervals <= 1 {
        return (initial_value, initial_error, STATUS_MAX_EVAL);
    }

    intervals.push(IntervalEstimate {
        lower,
        upper,
        result: initial_value,
        error: initial_error,
        level: 0,
    });
    let mut total_result = initial_value;
    let mut total_error = initial_error;

    while intervals.len() < max_intervals {
        let worst = worst_interval_index(intervals.as_slice());
        let chosen = intervals.swap_remove(worst);
        let midpoint = 0.5 * (chosen.lower + chosen.upper);
        if midpoint <= chosen.lower || midpoint >= chosen.upper {
            intervals.push(chosen);
            return (total_result, total_error, STATUS_BAD_INTEGRAND);
        }
        let (left_value, left_error, _, _) = evaluate_rule(
            callback,
            argument,
            DomainTransform::Finite,
            chosen.lower,
            midpoint,
            rule,
        );
        let (right_value, right_error, _, _) = evaluate_rule(
            callback,
            argument,
            DomainTransform::Finite,
            midpoint,
            chosen.upper,
            rule,
        );
        if !left_value.is_finite() || !right_value.is_finite() {
            return (total_result, total_error, STATUS_BAD_INTEGRAND);
        }
        let next_level = chosen.level + 1;
        total_result = total_result - chosen.result + left_value + right_value;
        total_error = (total_error - chosen.error + left_error + right_error).max(0.0);
        intervals.push(IntervalEstimate {
            lower: chosen.lower,
            upper: midpoint,
            result: left_value,
            error: left_error,
            level: next_level,
        });
        intervals.push(IntervalEstimate {
            lower: midpoint,
            upper: chosen.upper,
            result: right_value,
            error: right_error,
            level: next_level,
        });
        if total_error <= tolerance_bound(total_result, absolute_tolerance, relative_tolerance) {
            let sum: f64 = intervals.as_slice().iter().map(|item| item.result).sum();
            return (sum, total_error, STATUS_SUCCESS);
        }
    }

    let sum: f64 = intervals.as_slice().iter().map(|item| item.result).sum();
    (sum, total_error, STATUS_MAX_EVAL)
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn integrate_qags(
    callback: IntegrandCallback,
    argument: *mut c_void,
    lower: f64,
    upper: f64,
    transform: DomainTransform,
    absolute_tolerance: f64,
    relative_tolerance: f64,
    max_intervals: usize,
    intervals: &mut IntervalStorage<'_>,
) -> (f64, f64, i32) {
    let Some(rule) = rule_for_points(21) else {
        return (f64::NAN, 0.0, STATUS_INVALID_ARG);
    };
    let (initial_value, initial_error, _, _) = evaluate_rule(callback, argument, transform, lower, upper, rule);
    if !initial_value.is_finite() {
        return (initial_value, f64::NAN, STATUS_BAD_INTEGRAND);
    }
    if initial_error <= tolerance_bound(initial_value, absolute_tolerance, relative_tolerance) {
        return (initial_value, initial_error, STATUS_SUCCESS);
    }
    if max_intervals <= 1 {
        return (initial_value, initial_error, STATUS_MAX_EVAL);
    }

    intervals.push(IntervalEstimate {
        lower,
        upper,
        result: initial_value,
        error: initial_error,
        level: 0,
    });
    let mut area = initial_value;
    let mut error_sum = initial_error;
    let mut best_result = initial_value;
    let mut best_error = f64::MAX;
    let mut table = EpsilonTable::new();
    table.extrapolate(initial_value);

    let mut max_level = 0usize;
    let mut extrapolate = false;

    while intervals.len() < max_intervals {
        let chosen_index = if extrapolate {
            largest_error_below_level(intervals.as_slice(), max_level)
                .unwrap_or_else(|| worst_interval_index(intervals.as_slice()))
        } else {
            worst_interval_index(intervals.as_slice())
        };
        let chosen = intervals.swap_remove(chosen_index);
        let midpoint = 0.5 * (chosen.lower + chosen.upper);
        if midpoint <= chosen.lower || midpoint >= chosen.upper {
            intervals.push(chosen);
            return (best_result, best_error.min(error_sum), STATUS_BAD_INTEGRAND);
        }
        let (left_value, left_error, _, _) = evaluate_rule(callback, argument, transform, chosen.lower, midpoint, rule);
        let (right_value, right_error, _, _) =
            evaluate_rule(callback, argument, transform, midpoint, chosen.upper, rule);
        if !left_value.is_finite() || !right_value.is_finite() {
            return (best_result, best_error.min(error_sum), STATUS_BAD_INTEGRAND);
        }
        let next_level = chosen.level + 1;
        area = area - chosen.result + left_value + right_value;
        error_sum = (error_sum - chosen.error + left_error + right_error).max(0.0);
        if next_level > max_level {
            max_level = next_level;
            extrapolate = true;
        }
        intervals.push(IntervalEstimate {
            lower: chosen.lower,
            upper: midpoint,
            result: left_value,
            error: left_error,
            level: next_level,
        });
        intervals.push(IntervalEstimate {
            lower: midpoint,
            upper: chosen.upper,
            result: right_value,
            error: right_error,
            level: next_level,
        });

        let bound = tolerance_bound(area, absolute_tolerance, relative_tolerance);
        if error_sum <= bound {
            let sum: f64 = intervals.as_slice().iter().map(|item| item.result).sum();
            return (sum, error_sum, STATUS_SUCCESS);
        }

        // The larger pieces are split only while they still hold an error that matters; then the
        // smallest piece alone carries the difficulty and the areas so far can be extrapolated.
        if extrapolate && larger_error_sum(intervals.as_slice(), max_level) <= bound {
            if let Some((extrapolated, extrapolated_error)) = table.extrapolate(area) {
                if extrapolated.is_finite() && extrapolated_error < best_error {
                    best_result = extrapolated;
                    best_error = extrapolated_error;
                    if best_error <= tolerance_bound(best_result, absolute_tolerance, relative_tolerance) {
                        return (best_result, best_error, STATUS_SUCCESS);
                    }
                }
            }
            extrapolate = false;
        }
    }

    if best_error < error_sum && best_result.is_finite() {
        (best_result, best_error, STATUS_MAX_EVAL)
    } else {
        let sum: f64 = intervals.as_slice().iter().map(|item| item.result).sum();
        (sum, error_sum, STATUS_MAX_EVAL)
    }
}

fn worst_interval_index(intervals: &[IntervalEstimate]) -> usize {
    let mut best_index = 0usize;
    let mut best_error = -1.0;
    for (index, interval) in intervals.iter().enumerate() {
        if interval.error > best_error {
            best_error = interval.error;
            best_index = index;
        }
    }
    best_index
}

fn largest_error_below_level(intervals: &[IntervalEstimate], max_level: usize) -> Option<usize> {
    let mut found = None;
    let mut best_error = -1.0;
    for (index, interval) in intervals.iter().enumerate() {
        if interval.level < max_level && interval.error > best_error {
            best_error = interval.error;
            found = Some(index);
        }
    }
    found
}

/// The error held by the pieces that are larger than the smallest ones.
fn larger_error_sum(intervals: &[IntervalEstimate], max_level: usize) -> f64 {
    intervals
        .iter()
        .filter(|interval| interval.level < max_level)
        .map(|interval| interval.error)
        .sum()
}

impl EpsilonTable {
    fn new() -> EpsilonTable {
        EpsilonTable {
            entries: Vec::new(),
            last_results: [0.0; 3],
            result_count: 0,
        }
    }

    /// Adds the next area and returns the limit the areas are heading for with its error (Wynn's
    /// epsilon algorithm), once there are three earlier limits to judge it by.
    fn extrapolate(&mut self, area: f64) -> Option<(f64, f64)> {
        self.entries.push(area);
        let last = self.entries.len() - 1;
        let mut two_columns_back = 0.0;
        for index in (1..=last).rev() {
            let one_column_back = self.entries[index - 1];
            let difference = self.entries[index] - one_column_back;
            self.entries[index - 1] = if difference.abs() <= f64::MIN_POSITIVE {
                f64::MAX
            } else {
                two_columns_back + 1.0 / difference
            };
            two_columns_back = one_column_back;
        }
        // Only every other column holds limits; the ones between are helpers.
        let result = self.entries[last % 2];
        let spread: f64 = self.last_results.iter().map(|earlier| (result - earlier).abs()).sum();
        self.last_results.rotate_left(1);
        self.last_results[2] = result;
        self.result_count += 1;
        (self.result_count > 3).then(|| (result, spread.max(5.0 * f64::EPSILON * result.abs())))
    }
}
