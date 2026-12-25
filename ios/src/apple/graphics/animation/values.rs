//! Animatable values (`Value`), layer presentation snapshots (`Shown`), and `NSValue` conversion.
//!
//! Used by `super::{program, layer_bridge, running}`, `crate::apple::screens::views`, `graphics::layers`, and
//! `graphics::pictures`. Uses `super::super::{drawing, geometry, layers}`,
//! `crate::apple::core_data::collections`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Value` enum and math operations, `Shown` struct and key-path accessors,
//! and public `read_value` / `boxed_value` Objective-C boxing converters.

use std::ffi::{c_char, CStr};

use super::super::drawing;
use super::super::geometry::{concat_3d, decompose, recompose, Point, Rect, Size, Transform, Transform3D};
use super::super::layers::{self, unboxed};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::{self, Id, Sel};

/// A typed value interpolated by Core Animation property animations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Point(Point),
    Transform(Transform3D),
    /// Straight RGBA colour components.
    Color([f64; 4]),
    Rect(Rect),
}

/// The animatable properties currently shown for a layer (opacity, position, transform, background, bounds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub opacity: f64,
    pub position: Point,
    pub transform: Transform3D,
    /// Background colour, or `None` when clear/unset.
    pub background: Option<[f64; 4]>,
    /// Bounds rectangle when animatable (standalone layers); `None` for view-backed layers.
    pub bounds: Option<Rect>,
}

impl Value {
    pub(super) fn lerp(first: Value, second: Value, fraction: f64) -> Option<Value> {
        let mix = |start: f64, end: f64| start + (end - start) * fraction;
        Some(match (first, second) {
            (Value::Number(start), Value::Number(end)) => Value::Number(mix(start, end)),
            (Value::Point(start), Value::Point(end)) => Value::Point(Point {
                x: mix(start.x, end.x),
                y: mix(start.y, end.y),
            }),
            (Value::Transform(start), Value::Transform(end)) => {
                // Decompose and recompose so 3D turns interpolate along the shortest arc; singular matrices jump halfway.
                match (decompose(start), decompose(end)) {
                    (Some(first_parts), Some(second_parts)) => {
                        Value::Transform(recompose(&first_parts.lerp(&second_parts, fraction)))
                    }
                    _ => Value::Transform(if fraction < 0.5 { start } else { end }),
                }
            }
            (Value::Color(start), Value::Color(end)) => Value::Color(std::array::from_fn(|i| mix(start[i], end[i]))),
            (Value::Rect(start), Value::Rect(end)) => {
                let (start_numbers, end_numbers) = (rect_numbers(start), rect_numbers(end));
                Value::Rect(numbers_rect(std::array::from_fn(|i| {
                    mix(start_numbers[i], end_numbers[i])
                })))
            }
            _ => return None,
        })
    }

    pub(super) fn add(first: Value, second: Value) -> Option<Value> {
        Some(match (first, second) {
            (Value::Number(left), Value::Number(right)) => Value::Number(left + right),
            (Value::Point(left), Value::Point(right)) => Value::Point(Point {
                x: left.x + right.x,
                y: left.y + right.y,
            }),
            (Value::Transform(left), Value::Transform(right)) => Value::Transform(concat_3d(right, left)),
            (Value::Color(left), Value::Color(right)) => Value::Color(std::array::from_fn(|i| left[i] + right[i])),
            (Value::Rect(left), Value::Rect(right)) => {
                let (left_numbers, right_numbers) = (rect_numbers(left), rect_numbers(right));
                Value::Rect(numbers_rect(std::array::from_fn(|i| {
                    left_numbers[i] + right_numbers[i]
                })))
            }
            _ => return None,
        })
    }

    pub(super) fn subtract(first: Value, second: Value) -> Option<Value> {
        Some(match (first, second) {
            (Value::Number(left), Value::Number(right)) => Value::Number(left - right),
            (Value::Point(left), Value::Point(right)) => Value::Point(Point {
                x: left.x - right.x,
                y: left.y - right.y,
            }),
            (Value::Color(left), Value::Color(right)) => Value::Color(std::array::from_fn(|i| left[i] - right[i])),
            (Value::Rect(left), Value::Rect(right)) => {
                let (left_numbers, right_numbers) = (rect_numbers(left), rect_numbers(right));
                Value::Rect(numbers_rect(std::array::from_fn(|i| {
                    left_numbers[i] - right_numbers[i]
                })))
            }
            _ => return None,
        })
    }

    /// Repeats `value` `count` times for cumulative animation laps.
    pub(super) fn times(value: Value, count: f64) -> Value {
        match value {
            Value::Number(scalar) => Value::Number(scalar * count),
            Value::Point(point) => Value::Point(Point {
                x: point.x * count,
                y: point.y * count,
            }),
            Value::Transform(matrix) => {
                Value::Transform(decompose(matrix).map_or(matrix, |parts| recompose(&parts.times(count))))
            }
            Value::Color(color) => Value::Color(color.map(|channel| channel * count)),
            Value::Rect(rect) => Value::Rect(numbers_rect(rect_numbers(rect).map(|edge| edge * count))),
        }
    }

    /// Computes Euclidean distance between two values (used for paced keyframe timing).
    pub(super) fn distance(first: Value, second: Value) -> f64 {
        match (first, second) {
            (Value::Number(start), Value::Number(end)) => (end - start).abs(),
            (Value::Point(start), Value::Point(end)) => (end.x - start.x).hypot(end.y - start.y),
            (Value::Color(start), Value::Color(end)) => (0..4).map(|i| (end[i] - start[i]).powi(2)).sum::<f64>().sqrt(),
            (Value::Rect(start), Value::Rect(end)) => (0..4)
                .map(|i| (rect_numbers(end)[i] - rect_numbers(start)[i]).powi(2))
                .sum::<f64>()
                .sqrt(),
            _ => 1.0,
        }
    }
}

impl Shown {
    /// Builds a base snapshot from a layer's own model properties.
    pub fn new(opacity: f64, position: Point, transform: Transform3D, background: Option<[f64; 4]>) -> Shown {
        Shown {
            opacity,
            position,
            transform,
            background,
            bounds: None,
        }
    }

    pub(super) fn get(&self, path: &str) -> Option<Value> {
        if let Some(part) = path.strip_prefix("transform.") {
            let parts = decompose(self.transform)?;
            let [angle_x, angle_y, angle_z] = parts.angles();
            let [scale_x, scale_y, scale_z] = parts.scale;
            let [translate_x, translate_y, translate_z] = parts.translate;
            return Some(match part {
                "scale" => Value::Number((scale_x + scale_y + scale_z) / 3.0),
                "scale.x" => Value::Number(scale_x),
                "scale.y" => Value::Number(scale_y),
                "scale.z" => Value::Number(scale_z),
                "rotation" | "rotation.z" => Value::Number(flat_turn(&self.transform).unwrap_or(angle_z)),
                "rotation.x" => Value::Number(angle_x),
                "rotation.y" => Value::Number(angle_y),
                "translation" => Value::Point(Point {
                    x: translate_x,
                    y: translate_y,
                }),
                "translation.x" => Value::Number(translate_x),
                "translation.y" => Value::Number(translate_y),
                "translation.z" => Value::Number(translate_z),
                _ => return None,
            });
        }
        Some(match path {
            "opacity" => Value::Number(self.opacity),
            "position" => Value::Point(self.position),
            "position.x" => Value::Number(self.position.x),
            "position.y" => Value::Number(self.position.y),
            "transform" => Value::Transform(self.transform),
            "backgroundColor" => Value::Color(self.background.unwrap_or([0.0; 4])),
            "bounds" => Value::Rect(self.bounds?),
            _ => return None,
        })
    }

    pub(super) fn set(&mut self, path: &str, value: Value) {
        if let (Some(part), Value::Number(scalar)) | (Some(part), Value::Point(Point { x: scalar, .. })) =
            (path.strip_prefix("transform."), value)
        {
            let Some(mut parts) = decompose(self.transform) else {
                return;
            };
            let mut angles = parts.angles();
            match (part, value) {
                ("scale", _) => parts.scale = [scalar; 3],
                ("scale.x", _) => parts.scale[0] = scalar,
                ("scale.y", _) => parts.scale[1] = scalar,
                ("scale.z", _) => parts.scale[2] = scalar,
                ("rotation" | "rotation.z", _) => angles[2] = scalar,
                ("rotation.x", _) => angles[0] = scalar,
                ("rotation.y", _) => angles[1] = scalar,
                ("translation", Value::Point(point)) => (parts.translate[0], parts.translate[1]) = (point.x, point.y),
                ("translation.x", _) => parts.translate[0] = scalar,
                ("translation.y", _) => parts.translate[1] = scalar,
                ("translation.z", _) => parts.translate[2] = scalar,
                _ => return,
            }
            if part.starts_with("rotation") {
                parts.set_angles(angles);
            }
            self.transform = recompose(&parts);
            return;
        }
        match (path, value) {
            ("opacity", Value::Number(opacity)) => self.opacity = opacity.clamp(0.0, 1.0),
            ("position", Value::Point(point)) => self.position = point,
            ("position.x", Value::Number(x)) => self.position.x = x,
            ("position.y", Value::Number(y)) => self.position.y = y,
            ("transform", Value::Transform(matrix)) => self.transform = matrix,
            ("backgroundColor", Value::Color(color)) => {
                self.background = Some(color.map(|channel| channel.clamp(0.0, 1.0)))
            }
            ("bounds", Value::Rect(rect)) if self.bounds.is_some() => self.bounds = Some(rect),
            _ => {}
        }
    }
}

/// The turn of a matrix that only turns within the screen, exactly as it was put in.
fn flat_turn(transform: &Transform3D) -> Option<f64> {
    let matrix = &transform.0;
    let leans = [2, 6, 8, 9].iter().any(|&place| matrix[place] != 0.0);
    let flips = matrix[0] * matrix[5] - matrix[1] * matrix[4] < 0.0 || matrix[10] < 0.0;
    (!leans && !flips).then(|| matrix[1].atan2(matrix[0]))
}

/// Decodes an Objective-C `NSNumber`, `UIColor`, or `NSValue` into a typed animation `Value`.
pub fn read_value(object: Id) -> Option<Value> {
    if object == 0 {
        return None;
    }
    if collections::is_number(object) {
        return Some(Value::Number(collections::number_as_f64(object)));
    }
    if layers::is_kind(object, "UIColor") {
        return drawing::color_rgba(object).map(Value::Color);
    }
    let selector = runtime::sel("objCType");
    let implementation = runtime::imp_for(object, selector)?;
    let method: extern "C" fn(Id, Sel) -> *const c_char = unsafe { std::mem::transmute(implementation) };
    let pointer = method(object, selector);
    if pointer.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned();
    if text.starts_with("{CGPoint") {
        unboxed::<Point>(object, "CGPointValue").map(Value::Point)
    } else if text.starts_with("{CGRect") {
        unboxed::<Rect>(object, "CGRectValue").map(Value::Rect)
    } else if text.starts_with("{CGSize") {
        unboxed::<Size>(object, "CGSizeValue").map(|size| {
            Value::Point(Point {
                x: size.width,
                y: size.height,
            })
        })
    } else if text.starts_with("{CATransform3D") {
        unboxed::<Transform3D>(object, "CATransform3DValue").map(Value::Transform)
    } else if text.starts_with("{CGAffineTransform") {
        unboxed::<Transform>(object, "CGAffineTransformValue")
            .map(|transform| Value::Transform(layers::affine_to_3d(transform)))
    } else if matches!(
        text.as_str(),
        "f" | "d" | "i" | "I" | "l" | "L" | "q" | "Q" | "c" | "C" | "s" | "S"
    ) {
        Some(Value::Number(layers::number_value(object)))
    } else {
        None
    }
}

/// Boxes a `Value` back into an Objective-C `NSNumber`, `UIColor`, or `NSValue`.
pub fn boxed_value(value: Value) -> Id {
    match value {
        Value::Number(scalar) => collections::number_float(scalar),
        Value::Point(point) => layers::boxed("valueWithCGPoint:", point),
        Value::Transform(matrix) => layers::boxed("valueWithCATransform3D:", matrix),
        Value::Color(color) => drawing::make_color(color),
        Value::Rect(rect) => layers::boxed("valueWithCGRect:", rect),
    }
}

fn rect_numbers(rect: Rect) -> [f64; 4] {
    [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]
}

fn numbers_rect([x, y, width, height]: [f64; 4]) -> Rect {
    Rect::new(x, y, width, height)
}
