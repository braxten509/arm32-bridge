//! Plain-data animation programs (`Program`) evaluated on any thread without touching Objective-C objects.
//!
//! Used by `super::{query, running}`, `graphics::pictures` (including phone-side animation playback),
//! and tests. Uses `super::{curves, objects, timing, values}`, `super::super::{drawing, geometry,
//! layers}`, `crate::apple::core_data::{collections, string}`, and `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: `Program`, `ProgramKind`, and `Property` types, `Program` and `Property`
//! evaluation methods, public `program_of`, `runs_on_phone`, and `present` functions, and private
//! path sampling plus test evaluation helpers.

use std::sync::Arc;

use super::super::drawing;
use super::super::geometry::Point;
use super::super::layers;
use super::curves::{curve_of, Curve};
use super::objects::{anim_calculation_mode, is_group, number, object};
use super::spring::{spring_of, Spring};
use super::timing::{timing_of, Timing};
use super::values::{read_value, Animated, Shown, Value};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;

/// A running animation compiled to plain data when added and updated at transaction commit.
///
/// Holds no Objective-C object pointers so the render thread (`pictures`) can evaluate it at any
/// timestamp via [`present`].
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub timing: Timing,
    /// Mirrors `removedOnCompletion`: the screen drops it at its exact end when `true`.
    pub removed: bool,
    /// Animation-level easing curve (`None` means linear).
    pub curve: Option<Curve>,
    pub kind: ProgramKind,
    /// Parent-layer time of the commit that started an implicit-begin animation (`None` for explicit `beginTime`).
    pub committed: Option<f64>,
}

/// Whether a [`Program`] animates one property or nests child animations in a group.
// `Property` is the common variant; boxing it would add an extra heap allocation to every animation.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum ProgramKind {
    Property(Property),
    /// A `CAAnimationGroup`'s child programs running in the group's local time.
    Group(Vec<Program>),
}

/// A property animation's key path and interpolation settings (basic, keyframe, or `CGPath`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Property {
    pub key: String,
    pub additive: bool,
    pub cumulative: bool,
    pub from: Option<Value>,
    pub to: Option<Value>,
    pub by: Option<Value>,
    /// Keyframe values (`None` for an unreadable entry causes the animation to show nothing).
    pub values: Option<Vec<Option<Value>>>,
    pub key_times: Vec<f64>,
    /// Per-segment keyframe timing curves.
    pub curves: Option<Vec<Option<Curve>>>,
    /// `calculationMode` (`"linear"`, `"discrete"`, `"paced"`, `"cubic"`, `"cubicPaced"`).
    pub mode: String,
    /// Keyframe `CGPath` flattened into polyline figures.
    pub path: Option<Vec<Vec<Point>>>,
    /// `rotationMode` (`"auto"` or `"autoReverse"`).
    pub rotation: Option<String>,
    /// A `CASpringAnimation`'s spring, which shapes the progress in place of a fixed curve.
    pub spring: Option<Spring>,
}

impl Program {
    pub(super) fn eased(&self, progress: f64) -> f64 {
        self.curve.map_or(progress, |curve| curve.at(progress))
    }

    /// How far along its values `property` is at `progress`: curved, then sprung if it has a spring.
    pub(super) fn eased_property(&self, progress: f64, property: &Property) -> f64 {
        let eased = self.eased(progress);
        property
            .spring
            .map_or(eased, |spring| spring.value(eased * self.timing.duration))
    }

    /// Applies this program at parent-layer `time` onto `shown`.
    ///
    /// When `screen` is `true`, animations with `removedOnCompletion` disappear at their exact end
    /// (matching Core Animation's render server) and never sample before their commit timestamp.
    pub fn apply(&self, time: f64, shown: &mut impl Animated, screen: bool) {
        // The render server never draws a frame from before the commit that began an animation.
        let time = match self.committed {
            Some(commit_time) if screen => time.max(commit_time),
            _ => time,
        };
        let state = self.timing.state(time);
        if screen && state.ended && self.removed {
            return;
        }
        let Some(progress) = state.progress else {
            return;
        };
        match &self.kind {
            // Child animations are not attached directly to a layer, so `removedOnCompletion` has no
            // screen-level removal effect inside a group; only their fill mode governs visibility.
            ProgramKind::Group(children) => {
                let eased = self.eased(progress);
                for child in children {
                    child.apply(eased * self.timing.duration, shown, false);
                }
            }
            ProgramKind::Property(property) => {
                let eased = self.eased_property(progress, property);
                if let Some(value) = shown
                    .value(&property.key)
                    .and_then(|model| property.value_over(eased, self.timing.lap(time), model))
                {
                    shown.set_value(&property.key, value);
                    if let Some(turn) = property.turn(eased) {
                        shown.set_value("transform.rotation", Value::Number(turn));
                    }
                }
            }
        }
    }
}

impl Property {
    /// Evaluates the property at eased progress `eased` after `lap` completed cycles over `model`.
    ///
    /// A `CGPath` (for point properties) takes precedence over keyframes; cumulative repeats add
    /// `lap` copies of the end value, and additive animations add onto `model`.
    pub(super) fn value_over(&self, eased: f64, lap: f64, model: Value) -> Option<Value> {
        let (value, last) = match (&self.path, &self.values) {
            (Some(path), _) if matches!(model, Value::Point(_)) => (
                Value::Point(path_sample(path, eased)?.0),
                Value::Point(path_sample(path, 1.0)?.0),
            ),
            (_, Some(values)) => self.keyframe_value(values, eased)?,
            _ => {
                let (start, end) = match (self.from, self.to, self.by) {
                    (Some(from), Some(to), _) => (from, to),
                    (Some(from), None, Some(by)) => (from, Value::add(from, by)?),
                    (None, Some(to), Some(by)) => (Value::subtract(to, by)?, to),
                    (Some(from), None, None) => (from, model),
                    (None, Some(to), None) => (model, to),
                    (None, None, Some(by)) => (model, Value::add(model, by)?),
                    (None, None, None) => (model, model),
                };
                (Value::lerp(start, end, eased)?, end)
            }
        };
        let value = if lap > 0.0 && self.cumulative {
            Value::add(Value::times(last, lap), value)?
        } else {
            value
        };
        if self.additive {
            Value::add(model, value)
        } else {
            Some(value)
        }
    }

    /// Computes heading rotation for path animations with `rotationMode` `"auto"` or `"autoReverse"`.
    fn turn(&self, eased: f64) -> Option<f64> {
        let heading = path_sample(self.path.as_ref()?, eased)?.1;
        match self.rotation.as_deref()? {
            "auto" => Some(heading),
            "autoReverse" => Some(heading + std::f64::consts::PI),
            _ => None,
        }
    }

    /// Evaluates a keyframe list at `progress`, returning `(value_at_progress, final_value)`.
    fn keyframe_value(&self, values: &[Option<Value>], progress: f64) -> Option<(Value, Value)> {
        let values: Vec<Value> = values.iter().copied().collect::<Option<_>>()?;
        let count = values.len();
        match count {
            0 => return None,
            1 => return Some((values[0], values[0])),
            _ => {}
        }
        let last = values[count - 1];
        let given = &self.key_times;
        if self.mode == "discrete" {
            let times: Vec<f64> = if given.len() >= count {
                given.clone()
            } else {
                (0..count).map(|i| i as f64 / count as f64).collect()
            };
            let index = times
                .iter()
                .take(count)
                .rposition(|&time| time <= progress)
                .unwrap_or(0);
            return Some((values[index], last));
        }
        // Paced modes derive key times from value distances and ignore `keyTimes` and `timingFunctions`.
        let paced = self.mode == "paced" || self.mode == "cubicPaced";
        let times: Vec<f64> = if paced {
            let steps: Vec<f64> = values
                .windows(2)
                .map(|pair| Value::distance(pair[0], pair[1]))
                .collect();
            let total: f64 = steps.iter().sum();
            let mut sum = 0.0;
            std::iter::once(0.0)
                .chain(steps.iter().map(|step| {
                    sum += step;
                    if total > 0.0 {
                        sum / total
                    } else {
                        0.0
                    }
                }))
                .collect()
        } else if given.len() == count {
            given.clone()
        } else {
            (0..count).map(|i| i as f64 / (count - 1) as f64).collect()
        };
        let segment = (0..count - 1).rfind(|&i| times[i] <= progress).unwrap_or(0);
        let span = times[segment + 1] - times[segment];
        let mut fraction = if span > 0.0 {
            ((progress - times[segment]) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if let Some(curve) = self
            .curves
            .as_ref()
            .filter(|_| !paced)
            .and_then(|curves| curves.get(segment).copied().flatten())
        {
            fraction = curve.at(fraction);
        }
        Some((Value::lerp(values[segment], values[segment + 1], fraction)?, last))
    }
}

/// Compiles a copied Objective-C `CAAnimation` into a plain-data [`Program`].
///
/// `fallback` supplies the duration when the animation's own duration is zero (for instance, a
/// group's duration for its children).
pub fn program_of(animation: Id, fallback: f64) -> Program {
    let timing = timing_of(animation, fallback);
    let removed = number(animation, "removedOnCompletion", 1.0) != 0.0;
    let curve = curve_of(object(animation, "timingFunction"));
    if is_group(animation) {
        let children = object(animation, "animations");
        let children = if children == 0 {
            Vec::new()
        } else {
            collections::array_items(children)
        };
        let kind = ProgramKind::Group(
            children
                .into_iter()
                .map(|child| program_of(child, timing.duration))
                .collect(),
        );
        return Program {
            timing,
            removed,
            curve,
            kind,
            committed: None,
        };
    }
    let items = |key: &'static str| match object(animation, key) {
        0 => None,
        list => Some(collections::array_items(list)),
    };
    let text = |key: &'static str| match object(animation, key) {
        0 => None,
        value => Some(string::get(value)),
    };
    let property = Property {
        key: string::get(object(animation, "keyPath")),
        additive: number(animation, "additive", 0.0) != 0.0,
        cumulative: number(animation, "cumulative", 0.0) != 0.0,
        from: read_value(object(animation, "fromValue")),
        to: read_value(object(animation, "toValue")),
        by: read_value(object(animation, "byValue")),
        values: items("values").map(|values| values.into_iter().map(read_value).collect()),
        key_times: items("keyTimes")
            .map(|times| times.into_iter().map(layers::number_value).collect())
            .unwrap_or_default(),
        curves: items("timingFunctions").map(|curves| curves.into_iter().map(curve_of).collect()),
        mode: string::get(anim_calculation_mode(animation, 0)),
        path: match object(animation, "path") {
            0 => None,
            path => Some(drawing::path_points(path)),
        },
        rotation: text("rotationMode"),
        spring: spring_of(animation),
    };
    Program {
        timing,
        removed,
        curve,
        kind: ProgramKind::Property(property),
        committed: None,
    }
}

/// Reports whether `program` only animates phone-composited properties (opacity, position, transform).
pub fn runs_on_phone(program: &Program) -> bool {
    match &program.kind {
        ProgramKind::Group(children) => children.iter().all(runs_on_phone),
        ProgramKind::Property(property) => {
            matches!(
                property.key.as_str(),
                "opacity" | "position" | "position.x" | "position.y" | "transform"
            ) || property.key.starts_with("transform.")
        }
    }
}

/// Applies `programs` (in `beginTime` order) over `model` at layer-local time `local`.
pub fn present(programs: &[Arc<Program>], model: Shown, local: f64, screen: bool) -> Shown {
    let mut shown = model;
    for program in programs {
        program.apply(local, &mut shown, screen);
    }
    shown
}

/// Evaluates an Objective-C property animation at `progress` and `lap` for unit tests.
#[cfg(feature = "own_tests")]
pub(super) fn value_at(animation: Id, progress: f64, lap: f64, under: &Shown) -> Option<(String, Value)> {
    let program = program_of(animation, super::DEFAULT_DURATION);
    let ProgramKind::Property(property) = &program.kind else {
        return None;
    };
    let model = under.get(&property.key)?;
    Some((
        property.key.clone(),
        property.value_over(program.eased(progress), lap, model)?,
    ))
}

/// Samples a point and tangent heading (radians) at uniform arc-length `fraction` along `figures`.
fn path_sample(figures: &[Vec<Point>], fraction: f64) -> Option<(Point, f64)> {
    let first = *figures.iter().flatten().next()?;
    let steps: Vec<(Point, Point)> = figures
        .iter()
        .flat_map(|points| points.windows(2).map(|pair| (pair[0], pair[1])))
        .collect();
    let length = |(start, end): &(Point, Point)| (end.x - start.x).hypot(end.y - start.y);
    let total: f64 = steps.iter().map(length).sum();
    let mut remaining = fraction.clamp(0.0, 1.0) * total;
    let mut found = (first, 0.0);
    for step in steps.iter().filter(|segment| length(segment) > 0.0) {
        let (start, end) = *step;
        let (segment_length, heading) = (length(step), (end.y - start.y).atan2(end.x - start.x));
        let factor = (remaining / segment_length).min(1.0);
        found = (
            Point {
                x: start.x + (end.x - start.x) * factor,
                y: start.y + (end.y - start.y) * factor,
            },
            heading,
        );
        if remaining <= segment_length {
            break;
        }
        remaining -= segment_length;
    }
    Some(found)
}
