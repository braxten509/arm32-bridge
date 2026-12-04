//! Cubic Bezier easing curves (`Curve`) and the `CAMediaTimingFunction` Objective-C class.
//!
//! Used by `super::{program, query, running, register}`, `crate::apple::screens::views`, and unit tests. Uses
//! `crate::apple::core_data::string`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Layout of `CAMediaTimingFunction` instances: `{ isa, [x1, y1, x2, y2] }` (40 bytes total).
//!
//! Main parts, in order: instance-layout constants, `Curve` struct and evaluator, public
//! `timing_function` and `curve_of` helpers, `register`, and `CAMediaTimingFunction` Objective-C methods.

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const CURVE_INSTANCE_SIZE: usize = 40;
const CURVE_POINTS_OFFSET: usize = 8;
const BISECTION_STEPS: usize = 40;

/// A cubic Bezier easing curve from `(0, 0)` to `(1, 1)` with two interior control points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve(pub [f64; 4]);

impl Curve {
    pub const LINEAR: Curve = Curve([0.0, 0.0, 1.0, 1.0]);

    /// Looks up one of Apple's standard named timing curves.
    pub fn named(name: &str) -> Option<Curve> {
        Some(Curve(match name {
            "linear" => [0.0, 0.0, 1.0, 1.0],
            "easeIn" => [0.42, 0.0, 1.0, 1.0],
            "easeOut" => [0.0, 0.0, 0.58, 1.0],
            "easeInEaseOut" => [0.42, 0.0, 0.58, 1.0],
            "default" => [0.25, 0.1, 0.25, 1.0],
            _ => return None,
        }))
    }

    /// Evaluates the curve's output height at horizontal progress `x` (both clamped to `0.0..=1.0`).
    pub fn at(&self, x: f64) -> f64 {
        let [x1, y1, x2, y2] = self.0;
        let bezier = |parameter: f64, first: f64, second: f64| {
            let inverse = 1.0 - parameter;
            3.0 * inverse * inverse * parameter * first
                + 3.0 * inverse * parameter * parameter * second
                + parameter * parameter * parameter
        };
        let x = x.clamp(0.0, 1.0);
        // x(parameter) grows monotonically on [0, 1], so bisection finds parameter directly.
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..BISECTION_STEPS {
            let middle = (low + high) / 2.0;
            if bezier(middle, x1, x2) < x {
                low = middle;
            } else {
                high = middle;
            }
        }
        bezier((low + high) / 2.0, y1, y2)
    }
}

/// Allocates a new `CAMediaTimingFunction` holding `curve`'s control points.
pub fn timing_function(curve: Curve) -> Id {
    make_curve(runtime::class_named("CAMediaTimingFunction"), curve)
}

/// Reads the `Curve` stored inside a `CAMediaTimingFunction`, or returns `None` for other objects.
pub fn curve_of(function: Id) -> Option<Curve> {
    let class = runtime::class_named("CAMediaTimingFunction");
    let matches_class = {
        let runtime_table = lock();
        function != 0 && runtime_table.is_subclass(runtime_table.class_of(function), class)
    };
    matches_class.then(|| Curve(unsafe { *((function + CURVE_POINTS_OFFSET) as *const [f64; 4]) }))
}

/// Defines `CAMediaTimingFunction` and registers its class and instance methods.
pub(super) fn register() {
    let function = define_class("CAMediaTimingFunction", "NSObject", CURVE_INSTANCE_SIZE);
    class_methods(
        function,
        &[
            ("functionWithName:", function_with_name as usize),
            ("functionWithControlPoints::::", function_with_points as usize),
        ],
    );
    methods(
        function,
        &[
            ("initWithControlPoints::::", function_init_with_points as usize),
            ("getControlPointAtIndex:values:", function_get_point as usize),
        ],
    );
}

pub(super) fn make_curve(class: Class, curve: Curve) -> Id {
    let object = runtime::alloc_instance(class);
    unsafe { *((object + CURVE_POINTS_OFFSET) as *mut [f64; 4]) = curve.0 };
    object
}

pub(super) extern "C" fn function_with_name(class: Class, _: Sel, name: Id) -> Id {
    let name = string::get(name);
    match Curve::named(&name) {
        Some(curve) => make_curve(class, curve),
        None => {
            crate::log!("+[CAMediaTimingFunction functionWithName:] unknown name {name}; linear");
            make_curve(class, Curve::LINEAR)
        }
    }
}

extern "C" fn function_with_points(class: Class, _: Sel, x1: f32, y1: f32, x2: f32, y2: f32) -> Id {
    make_curve(class, Curve([x1 as f64, y1 as f64, x2 as f64, y2 as f64]))
}

extern "C" fn function_init_with_points(this: Id, _: Sel, x1: f32, y1: f32, x2: f32, y2: f32) -> Id {
    unsafe { *((this + CURVE_POINTS_OFFSET) as *mut [f64; 4]) = [x1 as f64, y1 as f64, x2 as f64, y2 as f64] };
    this
}

/// Control point `0` is `(0, 0)`, `1` and `2` are the curve's own, and `3` is `(1, 1)`.
extern "C" fn function_get_point(this: Id, _: Sel, index: usize, values: *mut f32) {
    let [x1, y1, x2, y2] = curve_of(this).unwrap_or(Curve::LINEAR).0;
    let point = match index {
        1 => (x1, y1),
        2 => (x2, y2),
        3 => (1.0, 1.0),
        _ => (0.0, 0.0),
    };
    if !values.is_null() {
        unsafe { *values = point.0 as f32 };
        unsafe { *values.add(1) = point.1 as f32 };
    }
}
