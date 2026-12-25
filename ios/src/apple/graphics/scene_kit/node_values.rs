//! What animations may change on an `SCNNode`, found by the key paths Apple uses (`position.x`, `eulerAngles`).
//!
//! Used by `super::node_animations`. Uses `super::math`, `super::node` and
//! `crate::apple::graphics::animation` (its values, and how it takes a transform apart).
//!
//! Main parts, in order: the parts of vectors, `Animated` for `NodeState`, and matrix helpers.

use super::math::{
    matrix4_compose, matrix4_decompose, quaternion_from_axis_angle, quaternion_from_euler, quaternion_normalize,
    quaternion_to_axis_angle, quaternion_to_euler, ScnMatrix4, ScnVector3, ScnVector4,
};
use super::node::NodeState;
use crate::apple::graphics::animation::{Animated, Shown, Value};
use crate::apple::graphics::geometry::{Point, Transform3D};

const PARTS: [&str; 4] = ["x", "y", "z", "w"];

fn three(vector: ScnVector3) -> [f64; 3] {
    [vector.x, vector.y, vector.z].map(f64::from)
}

fn four(vector: ScnVector4) -> [f64; 4] {
    [vector.x, vector.y, vector.z, vector.w].map(f64::from)
}

fn vector3([x, y, z]: [f64; 3]) -> ScnVector3 {
    ScnVector3 {
        x: x as f32,
        y: y as f32,
        z: z as f32,
    }
}

fn vector4([x, y, z, w]: [f64; 4]) -> ScnVector4 {
    ScnVector4 {
        x: x as f32,
        y: y as f32,
        z: z as f32,
        w: w as f32,
    }
}

/// A vector whole, or its part named after the dot.
fn whole_or_part<const COUNT: usize>(numbers: [f64; COUNT], part: Option<&str>, whole: Value) -> Option<Value> {
    let Some(part) = part else {
        return Some(whole);
    };
    let place = PARTS.iter().position(|name| *name == part)?;
    numbers.get(place).copied().map(Value::Number)
}

/// Puts a new value into the vector's numbers: all of them, or the part named after the dot.
fn changed<const COUNT: usize>(
    mut numbers: [f64; COUNT],
    part: Option<&str>,
    value: Value,
    whole: impl FnOnce(Value) -> Option<[f64; COUNT]>,
) -> Option<[f64; COUNT]> {
    let Some(part) = part else {
        return whole(value);
    };
    let (place, Value::Number(number)) = (PARTS.iter().position(|name| *name == part)?, value) else {
        return None;
    };
    *numbers.get_mut(place)? = number;
    Some(numbers)
}

fn only_three(value: Value) -> Option<[f64; 3]> {
    match value {
        Value::Vector3(numbers) => Some(numbers),
        _ => None,
    }
}

fn only_four(value: Value) -> Option<[f64; 4]> {
    match value {
        Value::Vector4(numbers) => Some(numbers),
        _ => None,
    }
}

impl NodeState {
    fn euler_angles(&self) -> ScnVector3 {
        self.euler.unwrap_or_else(|| quaternion_to_euler(self.orientation))
    }

    fn axis_and_angle(&self) -> ScnVector4 {
        self.rotation
            .unwrap_or_else(|| quaternion_to_axis_angle(self.orientation))
    }

    fn whole_transform(&self) -> Shown {
        let matrix = self
            .custom_transform
            .unwrap_or_else(|| matrix4_compose(self.position, self.orientation, self.scale));
        let origin = Point { x: 0.0, y: 0.0 };
        Shown::new(1.0, origin, Transform3D(matrix.values.map(f64::from)), None)
    }

    fn set_whole_transform(&mut self, transform: Transform3D) {
        let matrix = ScnMatrix4 {
            values: transform.0.map(|number| number as f32),
        };
        (self.position, self.orientation, self.scale) = matrix4_decompose(matrix);
        (self.euler, self.rotation) = (None, None);
        self.custom_transform = Some(matrix);
    }
}

impl Animated for NodeState {
    fn value(&self, path: &str) -> Option<Value> {
        let (name, part) = match path.split_once('.') {
            Some((name, part)) => (name, Some(part)),
            None => (path, None),
        };
        match name {
            "position" => whole_or_part(three(self.position), part, Value::Vector3(three(self.position))),
            "scale" => whole_or_part(three(self.scale), part, Value::Vector3(three(self.scale))),
            "eulerAngles" => {
                let angles = three(self.euler_angles());
                whole_or_part(angles, part, Value::Vector3(angles))
            }
            "rotation" => {
                let turn = four(self.axis_and_angle());
                whole_or_part(turn, part, Value::Vector4(turn))
            }
            "orientation" => whole_or_part(four(self.orientation), part, Value::Vector4(four(self.orientation))),
            "opacity" => Some(Value::Number(self.opacity)),
            "hidden" => Some(Value::Number(f64::from(u8::from(self.hidden)))),
            "transform" => self.whole_transform().value(path),
            _ => None,
        }
    }

    fn set_value(&mut self, path: &str, value: Value) {
        let (name, part) = match path.split_once('.') {
            Some((name, part)) => (name, Some(part)),
            None => (path, None),
        };
        match (name, value) {
            ("position", _) => {
                if let Some(numbers) = changed(three(self.position), part, value, only_three) {
                    (self.position, self.custom_transform) = (vector3(numbers), None);
                }
            }
            ("scale", _) => {
                if let Some(numbers) = changed(three(self.scale), part, value, only_three) {
                    (self.scale, self.custom_transform) = (vector3(numbers), None);
                }
            }
            ("eulerAngles", _) => {
                if let Some(numbers) = changed(three(self.euler_angles()), part, value, only_three) {
                    let angles = vector3(numbers);
                    (self.euler, self.rotation, self.custom_transform) = (Some(angles), None, None);
                    self.orientation = quaternion_from_euler(angles);
                }
            }
            ("rotation", _) => {
                if let Some(numbers) = changed(four(self.axis_and_angle()), part, value, only_four) {
                    let turn = vector4(numbers);
                    (self.euler, self.rotation, self.custom_transform) = (None, Some(turn), None);
                    self.orientation = quaternion_from_axis_angle(turn);
                }
            }
            ("orientation", _) => {
                if let Some(numbers) = changed(four(self.orientation), part, value, only_four) {
                    (self.euler, self.rotation, self.custom_transform) = (None, None, None);
                    self.orientation = quaternion_normalize(vector4(numbers));
                }
            }
            ("opacity", Value::Number(opacity)) => self.opacity = opacity.clamp(0.0, 1.0),
            ("hidden", Value::Number(hidden)) => self.hidden = hidden >= 0.5,
            ("transform", _) => {
                let mut shown = self.whole_transform();
                shown.set_value(path, value);
                self.set_whole_transform(shown.transform);
            }
            _ => {}
        }
    }
}
