//! Accelerate `quadrature_integrate`: QNG, QAG, and QAGS numerical integration with error estimates.
//!
//! Used by `super::register`. Uses `super::quadrature_adaptive` for adaptive QAG/QAGS drivers and
//! workspace storage, `super::quadrature_rules` and `super::quadrature_rules_high` for nodes and
//! weights, and `crate::loader::symbols::Registry`.
//!
//! Implements Apple's `<Accelerate/Accelerate.h>` (`Quadrature/Integration.h`) C ABI: nested
//! non-adaptive QNG (21/43/87 points reusing earlier samples), globally adaptive QAG (15..61
//! points), and globally adaptive QAGS with Wynn's epsilon extrapolation and QAGI infinite-bound
//! transformations.
//!
//! Main parts, in order: status and integrator constants, C ABI types, `register` and C entry
//! point, domain-transformed Gauss-Kronrod rule evaluation, and nested Patterson QNG.

use std::ffi::c_void;

use super::quadrature_adaptive::{integrate_qag, integrate_qags, IntervalStorage};
use super::quadrature_rules::{rule_for_points, Rule};
use super::quadrature_rules_high::{
    PATTERSON_43_NEW_ABSCISSAE, PATTERSON_43_WEIGHTS, PATTERSON_87_NEW_ABSCISSAE, PATTERSON_87_WEIGHTS,
};
use crate::loader::symbols::Registry;

const INTEGRATOR_QNG: u32 = 0;
const INTEGRATOR_QAG: u32 = 1;
const INTEGRATOR_QAGS: u32 = 2;

pub(super) const STATUS_SUCCESS: i32 = 0;
pub(super) const STATUS_INVALID_ARG: i32 = -2;
pub(super) const STATUS_MAX_EVAL: i32 = -101;
pub(super) const STATUS_BAD_INTEGRAND: i32 = -102;

const DEFAULT_QAG_POINTS: usize = 21;
const MAX_RULE_POINTS: usize = 61;

pub(super) type IntegrandCallback = unsafe extern "C" fn(*mut c_void, usize, *const f64, *mut f64);

/// Apple's `quadrature_integrate_function`.
#[repr(C)]
struct IntegrateFunction {
    callback: Option<IntegrandCallback>,
    argument: *mut c_void,
}

/// Apple's `quadrature_integrate_options`.
#[repr(C)]
struct IntegrateOptions {
    integrator: u32,
    absolute_tolerance: f64,
    relative_tolerance: f64,
    qag_points_per_interval: usize,
    max_intervals: usize,
}

/// Variable substitution mapping finite or infinite bounds onto a finite integration interval.
#[derive(Clone, Copy)]
pub(super) enum DomainTransform {
    Finite,
    SemiInfiniteUpper(f64),
    SemiInfiniteLower(f64),
    DoublyInfinite,
}

/// Registers `quadrature_integrate` in the Accelerate symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("quadrature_integrate", quadrature_integrate as usize);
}

unsafe extern "C" fn quadrature_integrate(
    function: *const IntegrateFunction,
    lower_bound: f64,
    upper_bound: f64,
    options: *const IntegrateOptions,
    status_out: *mut i32,
    absolute_error_out: *mut f64,
    workspace_size: usize,
    workspace: *mut c_void,
) -> f64 {
    let write_outputs = |status: i32, error: f64| {
        if !status_out.is_null() {
            *status_out = status;
        }
        if !absolute_error_out.is_null() {
            *absolute_error_out = error;
        }
    };

    if function.is_null() || options.is_null() {
        write_outputs(STATUS_INVALID_ARG, 0.0);
        return f64::NAN;
    }
    let Some(callback) = (*function).callback else {
        write_outputs(STATUS_INVALID_ARG, 0.0);
        return f64::NAN;
    };
    let argument = (*function).argument;
    let opts = &*options;
    if lower_bound.is_nan()
        || upper_bound.is_nan()
        || !opts.absolute_tolerance.is_finite()
        || !opts.relative_tolerance.is_finite()
        || opts.absolute_tolerance < 0.0
        || opts.relative_tolerance < 0.0
        || (opts.absolute_tolerance == 0.0 && opts.relative_tolerance == 0.0)
    {
        write_outputs(STATUS_INVALID_ARG, 0.0);
        return f64::NAN;
    }
    let has_infinite_bound = !lower_bound.is_finite() || !upper_bound.is_finite();
    if has_infinite_bound && (opts.integrator != INTEGRATOR_QAGS || lower_bound == upper_bound) {
        write_outputs(STATUS_INVALID_ARG, 0.0);
        return f64::NAN;
    }
    if lower_bound == upper_bound {
        write_outputs(STATUS_SUCCESS, 0.0);
        return 0.0;
    }

    let (sign, ordered_lower, ordered_upper) = if lower_bound < upper_bound {
        (1.0, lower_bound, upper_bound)
    } else {
        (-1.0, upper_bound, lower_bound)
    };
    let (start, end, transform) = match (ordered_lower.is_finite(), ordered_upper.is_finite()) {
        (true, true) => (ordered_lower, ordered_upper, DomainTransform::Finite),
        (true, false) => (0.0, 1.0, DomainTransform::SemiInfiniteUpper(ordered_lower)),
        (false, true) => (0.0, 1.0, DomainTransform::SemiInfiniteLower(ordered_upper)),
        (false, false) => (0.0, 1.0, DomainTransform::DoublyInfinite),
    };

    let (value, error, status) = match opts.integrator {
        INTEGRATOR_QNG => integrate_qng(
            callback,
            argument,
            start,
            end,
            opts.absolute_tolerance,
            opts.relative_tolerance,
        ),
        INTEGRATOR_QAG => {
            let points = if opts.qag_points_per_interval == 0 {
                DEFAULT_QAG_POINTS
            } else {
                opts.qag_points_per_interval
            };
            let Some(rule) = rule_for_points(points).filter(|_| matches!(points, 15 | 21 | 31 | 41 | 51 | 61)) else {
                write_outputs(STATUS_INVALID_ARG, 0.0);
                return f64::NAN;
            };
            let Some((mut storage, max_intervals)) =
                IntervalStorage::from_workspace(workspace, workspace_size, opts.max_intervals)
            else {
                write_outputs(STATUS_INVALID_ARG, 0.0);
                return f64::NAN;
            };
            integrate_qag(
                callback,
                argument,
                start,
                end,
                rule,
                opts.absolute_tolerance,
                opts.relative_tolerance,
                max_intervals,
                &mut storage,
            )
        }
        INTEGRATOR_QAGS => {
            let Some((mut storage, max_intervals)) =
                IntervalStorage::from_workspace(workspace, workspace_size, opts.max_intervals)
            else {
                write_outputs(STATUS_INVALID_ARG, 0.0);
                return f64::NAN;
            };
            integrate_qags(
                callback,
                argument,
                start,
                end,
                transform,
                opts.absolute_tolerance,
                opts.relative_tolerance,
                max_intervals,
                &mut storage,
            )
        }
        _ => {
            write_outputs(STATUS_INVALID_ARG, 0.0);
            return f64::NAN;
        }
    };
    write_outputs(status, error);
    sign * value
}

/// Evaluates `callback` at `count` points in `ts`, applying the QAGI substitution if needed.
unsafe fn evaluate_transformed(
    callback: IntegrandCallback,
    argument: *mut c_void,
    transform: DomainTransform,
    count: usize,
    ts: &[f64],
    ys: &mut [f64],
) {
    match transform {
        DomainTransform::Finite => callback(argument, count, ts.as_ptr(), ys.as_mut_ptr()),
        DomainTransform::SemiInfiniteUpper(bound) => {
            let mut xs = [0.0; MAX_RULE_POINTS];
            for index in 0..count {
                xs[index] = bound + (1.0 - ts[index]) / ts[index];
            }
            callback(argument, count, xs.as_ptr(), ys.as_mut_ptr());
            for index in 0..count {
                ys[index] /= ts[index] * ts[index];
            }
        }
        DomainTransform::SemiInfiniteLower(bound) => {
            let mut xs = [0.0; MAX_RULE_POINTS];
            for index in 0..count {
                xs[index] = bound - (1.0 - ts[index]) / ts[index];
            }
            callback(argument, count, xs.as_ptr(), ys.as_mut_ptr());
            for index in 0..count {
                ys[index] /= ts[index] * ts[index];
            }
        }
        DomainTransform::DoublyInfinite => {
            let mut positive_xs = [0.0; MAX_RULE_POINTS];
            let mut negative_xs = [0.0; MAX_RULE_POINTS];
            let mut negative_ys = [0.0; MAX_RULE_POINTS];
            for index in 0..count {
                let mapped = (1.0 - ts[index]) / ts[index];
                positive_xs[index] = mapped;
                negative_xs[index] = -mapped;
            }
            callback(argument, count, positive_xs.as_ptr(), ys.as_mut_ptr());
            callback(argument, count, negative_xs.as_ptr(), negative_ys.as_mut_ptr());
            for index in 0..count {
                ys[index] = (ys[index] + negative_ys[index]) / (ts[index] * ts[index]);
            }
        }
    }
}

/// Evaluates one Gauss-Kronrod rule on `[lower, upper]`, returning `(kronrod, abs_error, resabs, resasc)`.
pub(super) unsafe fn evaluate_rule(
    callback: IntegrandCallback,
    argument: *mut c_void,
    transform: DomainTransform,
    lower: f64,
    upper: f64,
    rule: &Rule,
) -> (f64, f64, f64, f64) {
    let center = 0.5 * (lower + upper);
    let half_length = 0.5 * (upper - lower);
    let half_count = rule.abscissae.len();
    let total_points = half_count * 2 - 1;
    let mut ts = [0.0; MAX_RULE_POINTS];
    for i in 0..half_count - 1 {
        let delta = half_length * rule.abscissae[i];
        ts[2 * i] = center - delta;
        ts[2 * i + 1] = center + delta;
    }
    ts[total_points - 1] = center;
    let mut ys = [0.0; MAX_RULE_POINTS];
    evaluate_transformed(callback, argument, transform, total_points, &ts, &mut ys);

    let center_value = ys[total_points - 1];
    let center_kronrod_weight = rule.kronrod_weights[half_count - 1];
    let center_gauss_weight = rule.gauss_weights[half_count - 1];
    let mut result_kronrod = center_value * center_kronrod_weight;
    let mut result_gauss = center_value * center_gauss_weight;
    let mut result_abs = center_value.abs() * center_kronrod_weight;

    for i in 0..half_count - 1 {
        let left_value = ys[2 * i];
        let right_value = ys[2 * i + 1];
        let pair_sum = left_value + right_value;
        result_kronrod += rule.kronrod_weights[i] * pair_sum;
        result_gauss += rule.gauss_weights[i] * pair_sum;
        result_abs += rule.kronrod_weights[i] * (left_value.abs() + right_value.abs());
    }

    let mean = 0.5 * result_kronrod;
    let mut result_asc = center_kronrod_weight * (center_value - mean).abs();
    for i in 0..half_count - 1 {
        let left_value = ys[2 * i];
        let right_value = ys[2 * i + 1];
        result_asc += rule.kronrod_weights[i] * ((left_value - mean).abs() + (right_value - mean).abs());
    }

    let scaled_kronrod = result_kronrod * half_length;
    let scaled_gauss = result_gauss * half_length;
    let scaled_abs = result_abs * half_length.abs();
    let scaled_asc = result_asc * half_length.abs();
    let error = rescale_error((scaled_kronrod - scaled_gauss).abs(), scaled_abs, scaled_asc);
    (scaled_kronrod, error, scaled_abs, scaled_asc)
}

/// QUADPACK rescaled error estimate matching `dqk*`.
fn rescale_error(raw_error: f64, result_abs: f64, result_asc: f64) -> f64 {
    let mut error = raw_error;
    if result_asc != 0.0 && error != 0.0 {
        let scale = (200.0 * error / result_asc).powf(1.5);
        error = if scale < 1.0 { result_asc * scale } else { result_asc };
    }
    if result_abs > f64::MIN_POSITIVE / (50.0 * f64::EPSILON) {
        let floor = 50.0 * f64::EPSILON * result_abs;
        if floor > error {
            error = floor;
        }
    }
    error
}

pub(super) fn tolerance_bound(result: f64, absolute_tolerance: f64, relative_tolerance: f64) -> f64 {
    absolute_tolerance.max(relative_tolerance * result.abs())
}

/// Evaluates symmetric pairs `[center - half*x, center + half*x]` into `left[offset..]` and `right[offset..]`.
#[allow(clippy::too_many_arguments)]
unsafe fn sample_symmetric_pairs(
    callback: IntegrandCallback,
    argument: *mut c_void,
    center: f64,
    half_length: f64,
    abscissae: &[f64],
    left_samples: &mut [f64],
    right_samples: &mut [f64],
    offset: usize,
) {
    let mut xs = [0.0; 44];
    let mut ys = [0.0; 44];
    let count = abscissae.len() * 2;
    for (index, &abscissa) in abscissae.iter().enumerate() {
        let delta = half_length * abscissa;
        xs[2 * index] = center - delta;
        xs[2 * index + 1] = center + delta;
    }
    callback(argument, count, xs.as_ptr(), ys.as_mut_ptr());
    for index in 0..abscissae.len() {
        left_samples[offset + index] = ys[2 * index];
        right_samples[offset + index] = ys[2 * index + 1];
    }
}

/// Summarizes a nested Patterson stage from kept symmetric samples (index 10 is the unpaired center).
fn summarize_patterson(
    weights: &[f64],
    left_samples: &[f64],
    right_samples: &[f64],
    center_value: f64,
    half_length: f64,
    previous_result: f64,
) -> (f64, f64) {
    let mut sum = 0.0;
    let mut abs_sum = 0.0;
    for (index, &weight) in weights.iter().enumerate() {
        if index == 10 {
            sum += weight * center_value;
            abs_sum += weight * center_value.abs();
        } else {
            sum += weight * (left_samples[index] + right_samples[index]);
            abs_sum += weight * (left_samples[index].abs() + right_samples[index].abs());
        }
    }
    let mean = 0.5 * sum;
    let mut asc_sum = 0.0;
    for (index, &weight) in weights.iter().enumerate() {
        if index == 10 {
            asc_sum += weight * (center_value - mean).abs();
        } else {
            asc_sum += weight * ((left_samples[index] - mean).abs() + (right_samples[index] - mean).abs());
        }
    }
    let scaled_result = sum * half_length;
    let scaled_abs = abs_sum * half_length.abs();
    let scaled_asc = asc_sum * half_length.abs();
    let error = rescale_error((scaled_result - previous_result).abs(), scaled_abs, scaled_asc);
    (scaled_result, error)
}

/// Nested 21 -> 43 -> 87-point Patterson-Kronrod QNG, reusing every earlier integrand sample.
unsafe fn integrate_qng(
    callback: IntegrandCallback,
    argument: *mut c_void,
    lower: f64,
    upper: f64,
    absolute_tolerance: f64,
    relative_tolerance: f64,
) -> (f64, f64, i32) {
    let Some(rule_21) = rule_for_points(21) else {
        return (f64::NAN, 0.0, STATUS_INVALID_ARG);
    };
    let center = 0.5 * (lower + upper);
    let half_length = 0.5 * (upper - lower);
    let mut left_samples = [0.0; 44];
    let mut right_samples = [0.0; 44];

    // Stage 1: 21-point Gauss-Kronrod (10 symmetric pairs + center = 21 evaluations).
    let mut xs_21 = [0.0; 21];
    let mut ys_21 = [0.0; 21];
    for index in 0..10 {
        let delta = half_length * rule_21.abscissae[index];
        xs_21[2 * index] = center - delta;
        xs_21[2 * index + 1] = center + delta;
    }
    xs_21[20] = center;
    callback(argument, 21, xs_21.as_ptr(), ys_21.as_mut_ptr());
    for index in 0..10 {
        left_samples[index] = ys_21[2 * index];
        right_samples[index] = ys_21[2 * index + 1];
    }
    let center_value = ys_21[20];
    let mut gauss_10 = center_value * rule_21.gauss_weights[10];
    for index in 0..10 {
        gauss_10 += rule_21.gauss_weights[index] * (left_samples[index] + right_samples[index]);
    }
    let (result_21, error_21) = summarize_patterson(
        rule_21.kronrod_weights,
        &left_samples,
        &right_samples,
        center_value,
        half_length,
        gauss_10 * half_length,
    );
    if !result_21.is_finite() {
        return (result_21, f64::NAN, STATUS_BAD_INTEGRAND);
    }
    if error_21 <= tolerance_bound(result_21, absolute_tolerance, relative_tolerance) {
        return (result_21, error_21, STATUS_SUCCESS);
    }

    // Stage 2: 43-point Patterson extension (reuses all 21 samples + 22 new evaluations).
    sample_symmetric_pairs(
        callback,
        argument,
        center,
        half_length,
        &PATTERSON_43_NEW_ABSCISSAE,
        &mut left_samples,
        &mut right_samples,
        11,
    );
    let (result_43, error_43) = summarize_patterson(
        &PATTERSON_43_WEIGHTS,
        &left_samples,
        &right_samples,
        center_value,
        half_length,
        result_21,
    );
    if !result_43.is_finite() {
        return (result_43, f64::NAN, STATUS_BAD_INTEGRAND);
    }
    if error_43 <= tolerance_bound(result_43, absolute_tolerance, relative_tolerance) {
        return (result_43, error_43, STATUS_SUCCESS);
    }

    // Stage 3: 87-point Patterson extension (reuses all 43 samples + 44 new evaluations).
    sample_symmetric_pairs(
        callback,
        argument,
        center,
        half_length,
        &PATTERSON_87_NEW_ABSCISSAE,
        &mut left_samples,
        &mut right_samples,
        22,
    );
    let (result_87, error_87) = summarize_patterson(
        &PATTERSON_87_WEIGHTS,
        &left_samples,
        &right_samples,
        center_value,
        half_length,
        result_43,
    );
    if !result_87.is_finite() {
        return (result_87, f64::NAN, STATUS_BAD_INTEGRAND);
    }
    let status = if error_87 <= tolerance_bound(result_87, absolute_tolerance, relative_tolerance) {
        STATUS_SUCCESS
    } else {
        STATUS_MAX_EVAL
    };
    (result_87, error_87, status)
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    unsafe extern "C" fn one_over_root(_argument: *mut c_void, count: usize, places: *const f64, values: *mut f64) {
        for index in 0..count {
            *values.add(index) = 1.0 / (*places.add(index)).sqrt();
        }
    }

    unsafe extern "C" fn bell(_argument: *mut c_void, count: usize, places: *const f64, values: *mut f64) {
        for index in 0..count {
            *values.add(index) = (-(*places.add(index)).powi(2)).exp();
        }
    }

    /// Both need the careful method: the first grows without end at 0, the second has no ends.
    #[own_test]
    fn integrals_with_difficult_ends_are_found() {
        let options = IntegrateOptions {
            integrator: INTEGRATOR_QAGS,
            absolute_tolerance: 1e-9,
            relative_tolerance: 1e-9,
            qag_points_per_interval: 0,
            max_intervals: 200,
        };
        let cases: [(IntegrandCallback, f64, f64, f64); 2] = [
            (one_over_root, 0.0, 1.0, 2.0),
            (bell, f64::NEG_INFINITY, f64::INFINITY, std::f64::consts::PI.sqrt()),
        ];
        for (callback, lower, upper, expected) in cases {
            let function = IntegrateFunction {
                callback: Some(callback),
                argument: std::ptr::null_mut(),
            };
            let (mut status, mut error) = (STATUS_INVALID_ARG, f64::NAN);
            let found = unsafe {
                quadrature_integrate(
                    &function,
                    lower,
                    upper,
                    &options,
                    &mut status,
                    &mut error,
                    0,
                    std::ptr::null_mut(),
                )
            };
            assert_eq!(status, STATUS_SUCCESS);
            assert!((found - expected).abs() < 1e-8, "{found} instead of {expected}");
        }
    }
}
