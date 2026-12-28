//! PencilKit `PKStrokePath` interpolation/enumeration and `PKStroke` objects.
//!
//! Used by `super::{drawing, register}`. Uses `super::points`, `core_data::collections`,
//! `graphics::geometry`, `shared::{counted, object, properties, type_ids}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: path/stroke stores, `register`, `PKStrokePath` handlers, and
//! `PKStroke` handlers and render-bounds calculation.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::points::{make_point_object, read_point, PointRecord};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

#[derive(Clone)]
pub(super) struct PathRecord {
    pub(super) points: Vec<PointRecord>,
    pub(super) creation_date: Id,
    pub(super) path_identifier: Id,
}

pub(super) fn path_store() -> &'static Mutex<HashMap<Id, PathRecord>> {
    static STORE: OnceLock<Mutex<HashMap<Id, PathRecord>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PKStrokePath` and `PKStroke`.
pub(super) fn register() {
    register_stroke_path();
    super::stroke_objects::register_stroke();
}

fn register_stroke_path() {
    let class = define_class("PKStrokePath", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithControlPoints:creationDate:", path_init_points as usize),
            (
                "initWithControlPoints:creationDate:strokePathID:",
                path_init_points_id as usize,
            ),
            (
                "initWithBezierPath:creationDate:pointProvider:",
                path_init_bezier as usize,
            ),
            ("count", path_count as usize),
            ("creationDate", path_creation_date as usize),
            ("strokePathID", path_identifier as usize),
            ("pointAtIndex:", path_point_at_index as usize),
            ("objectAtIndexedSubscript:", path_point_at_index as usize),
            ("interpolatedLocationAt:", path_interpolated_location as usize),
            ("interpolatedPointAt:", path_interpolated_point as usize),
            ("parametricValue:offsetByDistance:", path_offset_distance as usize),
            ("parametricValue:offsetByTime:", path_offset_time as usize),
            (
                "enumerateInterpolatedPointsInRange:strideByDistance:usingBlock:",
                path_enumerate_distance as usize,
            ),
            (
                "enumerateInterpolatedPointsInRange:strideByParametricStep:usingBlock:",
                path_enumerate_parametric as usize,
            ),
            (
                "enumerateInterpolatedPointsInRange:strideByTime:usingBlock:",
                path_enumerate_time as usize,
            ),
            ("bezierRepresentation", path_bezier_representation as usize),
            ("subpathWithRange:", path_subpath as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

// ----- PKStrokePath -----

fn control_point_at(points: &[PointRecord], index: isize) -> Point {
    let count = points.len() as isize;
    if index < 0 {
        let first = points[0].location;
        let second = points[1.min(points.len() - 1)].location;
        Point {
            x: 2.0 * first.x - second.x,
            y: 2.0 * first.y - second.y,
        }
    } else if index >= count {
        let last = points[points.len() - 1].location;
        let before = points[points.len().saturating_sub(2)].location;
        Point {
            x: 2.0 * last.x - before.x,
            y: 2.0 * last.y - before.y,
        }
    } else {
        points[index as usize].location
    }
}

fn bspline_location(points: &[PointRecord], base: usize, fraction: f64) -> Point {
    let center = base as isize;
    let first = control_point_at(points, center - 1);
    let second = control_point_at(points, center);
    let third = control_point_at(points, center + 1);
    let fourth = control_point_at(points, center + 2);
    let parameter = fraction;
    let squared = parameter * parameter;
    let cubed = squared * parameter;
    let inverse = 1.0 - parameter;
    let weight_first = (inverse * inverse * inverse) / 6.0;
    let weight_second = (3.0 * cubed - 6.0 * squared + 4.0) / 6.0;
    let weight_third = (-3.0 * cubed + 3.0 * squared + 3.0 * parameter + 1.0) / 6.0;
    let weight_fourth = cubed / 6.0;
    Point {
        x: weight_first * first.x + weight_second * second.x + weight_third * third.x + weight_fourth * fourth.x,
        y: weight_first * first.y + weight_second * second.y + weight_third * third.y + weight_fourth * fourth.y,
    }
}

pub(super) fn interpolate_points(points: &[PointRecord], parameter: f64) -> PointRecord {
    if points.is_empty() {
        return PointRecord::default();
    }
    if points.len() == 1 || !parameter.is_finite() || parameter <= 0.0 {
        return points[0];
    }
    let last = (points.len() - 1) as f64;
    if parameter >= last {
        return points[points.len() - 1];
    }
    let base = parameter.floor() as usize;
    let fraction = parameter - base as f64;
    let first = points[base];
    let second = points[(base + 1).min(points.len() - 1)];
    let blend = |start: f64, finish: f64| start + (finish - start) * fraction;
    PointRecord {
        location: bspline_location(points, base, fraction),
        time_offset: blend(first.time_offset, second.time_offset),
        size: Size {
            width: blend(first.size.width, second.size.width),
            height: blend(first.size.height, second.size.height),
        },
        opacity: blend(first.opacity, second.opacity),
        force: blend(first.force, second.force),
        azimuth: blend(first.azimuth, second.azimuth),
        altitude: blend(first.altitude, second.altitude),
        secondary_scale: blend(first.secondary_scale, second.secondary_scale),
        threshold: blend(first.threshold, second.threshold),
        lateral_jitter: blend(first.lateral_jitter, second.lateral_jitter),
    }
}

pub(super) fn store_path(this: Id, points: Vec<PointRecord>, creation_date: Id, path_identifier: Id) -> Id {
    let date = if creation_date != 0 {
        counted::retain(creation_date)
    } else {
        counted::retain(runtime::send(runtime::class_named("NSDate") as Id, "date", &[]))
    };
    let identifier = if path_identifier != 0 {
        counted::retain(path_identifier)
    } else {
        counted::retain(runtime::send(runtime::class_named("NSUUID") as Id, "UUID", &[]))
    };
    counted::track(this, |gone| {
        if let Some(record) = path_store().lock().unwrap().remove(&gone) {
            counted::release(record.creation_date);
            counted::release(record.path_identifier);
        }
    });
    path_store().lock().unwrap().insert(
        this,
        PathRecord {
            points,
            creation_date: date,
            path_identifier: identifier,
        },
    );
    this
}

extern "C" fn path_init_points(this: Id, _: Sel, array: Id, creation_date: Id) -> Id {
    let points: Vec<PointRecord> = collections::array_items(array).into_iter().map(read_point).collect();
    store_path(this, points, creation_date, 0)
}

extern "C" fn path_init_points_id(this: Id, _: Sel, array: Id, creation_date: Id, identifier: Id) -> Id {
    let points: Vec<PointRecord> = collections::array_items(array).into_iter().map(read_point).collect();
    store_path(this, points, creation_date, identifier)
}

extern "C" fn path_init_bezier(this: Id, _: Sel, bezier: Id, creation_date: Id, provider: usize) -> Id {
    let mut points = Vec::new();
    if bezier != 0 {
        let cg_path = runtime::send(bezier, "CGPath", &[]);
        let subpaths = if cg_path != 0 {
            drawing::path_points(cg_path)
        } else {
            Vec::new()
        };
        let invoke = if provider != 0 {
            unsafe { (*(provider as *const BlockHeader)).invoke }
        } else {
            0
        };
        let call_provider: Option<extern "C" fn(usize, Point) -> Id> = if invoke != 0 {
            Some(unsafe { std::mem::transmute(invoke) })
        } else {
            None
        };
        let mut step_index = 0usize;
        for figure in subpaths {
            for location in figure {
                let record = if let Some(callback) = call_provider {
                    let provided = callback(provider, location);
                    if provided != 0 {
                        read_point(provided)
                    } else {
                        PointRecord {
                            location,
                            time_offset: step_index as f64 * 0.016,
                            ..PointRecord::default()
                        }
                    }
                } else {
                    PointRecord {
                        location,
                        time_offset: step_index as f64 * 0.016,
                        ..PointRecord::default()
                    }
                };
                points.push(record);
                step_index += 1;
            }
        }
    }
    store_path(this, points, creation_date, 0)
}

pub(super) extern "C" fn path_count(this: Id, _: Sel) -> usize {
    path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.points.len())
}

extern "C" fn path_creation_date(this: Id, _: Sel) -> Id {
    path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.creation_date)
}

extern "C" fn path_identifier(this: Id, _: Sel) -> Id {
    path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.path_identifier)
}

extern "C" fn path_point_at_index(this: Id, _: Sel, index: usize) -> Id {
    let point = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|record| record.points.get(index).copied());
    point.map_or(0, make_point_object)
}

extern "C" fn path_interpolated_location(this: Id, _: Sel, parameter: f64) -> Point {
    let points = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.points.clone())
        .unwrap_or_default();
    interpolate_points(&points, parameter).location
}

extern "C" fn path_interpolated_point(this: Id, _: Sel, parameter: f64) -> Id {
    let points = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.points.clone())
        .unwrap_or_default();
    make_point_object(interpolate_points(&points, parameter))
}

fn segment_gravesen_length(points: &[PointRecord], segment: usize) -> f64 {
    let start = bspline_location(points, segment, 0.0);
    let end = bspline_location(points, segment, 1.0);
    let center = segment as isize;
    let first = control_point_at(points, center);
    let second = control_point_at(points, center + 1);
    let control_first = Point {
        x: (4.0 * first.x + 2.0 * second.x) / 6.0,
        y: (4.0 * first.y + 2.0 * second.y) / 6.0,
    };
    let control_second = Point {
        x: (2.0 * first.x + 4.0 * second.x) / 6.0,
        y: (2.0 * first.y + 4.0 * second.y) / 6.0,
    };
    let chord = (end.x - start.x).hypot(end.y - start.y);
    let polygon = (control_first.x - start.x).hypot(control_first.y - start.y)
        + (control_second.x - control_first.x).hypot(control_second.y - control_first.y)
        + (end.x - control_second.x).hypot(end.y - control_second.y);
    0.5 * (chord + polygon)
}

extern "C" fn path_offset_distance(this: Id, _: Sel, start: f64, distance_step: f64) -> f64 {
    let points = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.points.clone())
        .unwrap_or_default();
    if points.len() < 2 {
        return if start.is_finite() { start.max(0.0) } else { 0.0 };
    }
    let last = (points.len() - 1) as f64;
    let safe_start = if start.is_finite() { start.clamp(0.0, last) } else { 0.0 };
    if !distance_step.is_finite() || distance_step == 0.0 {
        return safe_start;
    }
    let segment_count = points.len() - 1;
    let mut parameter = safe_start;
    let mut remaining = distance_step.abs();
    if distance_step > 0.0 {
        while parameter < last {
            let segment = (parameter.floor() as usize).min(segment_count - 1);
            let fraction = parameter - segment as f64;
            let segment_length = segment_gravesen_length(&points, segment);
            let available = (1.0 - fraction) * segment_length;
            if segment_length > 1.0e-12 && remaining <= available {
                return (parameter + remaining / segment_length).min(last);
            }
            remaining -= available;
            parameter = (segment + 1) as f64;
        }
        last
    } else {
        while parameter > 0.0 {
            let segment = if parameter == parameter.floor() && parameter > 0.0 {
                (parameter as usize) - 1
            } else {
                (parameter.floor() as usize).min(segment_count - 1)
            };
            let fraction = parameter - segment as f64;
            let segment_length = segment_gravesen_length(&points, segment);
            let available = fraction * segment_length;
            if segment_length > 1.0e-12 && remaining <= available {
                return (parameter - remaining / segment_length).max(0.0);
            }
            remaining -= available;
            parameter = segment as f64;
        }
        0.0
    }
}

extern "C" fn path_offset_time(this: Id, _: Sel, start: f64, time_step: f64) -> f64 {
    let points = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.points.clone())
        .unwrap_or_default();
    if points.len() < 2 {
        return if start.is_finite() { start.max(0.0) } else { 0.0 };
    }
    let last = (points.len() - 1) as f64;
    let safe_start = if start.is_finite() { start.clamp(0.0, last) } else { 0.0 };
    if !time_step.is_finite() {
        return safe_start;
    }
    let target_time = interpolate_points(&points, safe_start).time_offset + time_step;
    if target_time <= points[0].time_offset {
        return 0.0;
    }
    if target_time >= points[points.len() - 1].time_offset {
        return last;
    }
    for i in 0..(points.len() - 1) {
        let low = points[i].time_offset;
        let high = points[i + 1].time_offset;
        if target_time >= low && target_time <= high {
            let span = (high - low).max(1e-9);
            return i as f64 + (target_time - low) / span;
        }
    }
    last
}

fn enumerate_path(this: Id, range: Id, mode: u8, stride: f64, block: usize) {
    if block == 0 || stride <= 0.0 {
        return;
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let points = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.points.clone())
        .unwrap_or_default();
    if points.is_empty() {
        return;
    }
    let max_param = (points.len().saturating_sub(1)) as f64;
    let (lower, upper) = if range != 0 {
        (
            property_get(range, "lower")
                .map_or(0.0, f64::from_bits)
                .clamp(0.0, max_param),
            property_get(range, "upper")
                .map_or(max_param, f64::from_bits)
                .clamp(0.0, max_param),
        )
    } else {
        (0.0, max_param)
    };
    let handler: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut parameter = lower;
    let mut stop = 0u8;
    for _ in 0..10_000 {
        let point = make_point_object(interpolate_points(&points, parameter));
        handler(block, point, &mut stop);
        if stop != 0 || parameter >= upper {
            break;
        }
        let next = match mode {
            0 => path_offset_distance(this, 0, parameter, stride),
            1 => parameter + stride,
            _ => path_offset_time(this, 0, parameter, stride),
        };
        if next <= parameter + 1e-6 {
            break;
        }
        parameter = next.min(upper);
    }
}

extern "C" fn path_enumerate_distance(this: Id, _: Sel, range: Id, stride: f64, block: usize) {
    enumerate_path(this, range, 0, stride, block);
}

extern "C" fn path_enumerate_parametric(this: Id, _: Sel, range: Id, stride: f64, block: usize) {
    enumerate_path(this, range, 1, stride, block);
}

extern "C" fn path_enumerate_time(this: Id, _: Sel, range: Id, stride: f64, block: usize) {
    enumerate_path(this, range, 2, stride, block);
}

extern "C" fn path_bezier_representation(this: Id, _: Sel) -> Id {
    let points = path_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.points.clone())
        .unwrap_or_default();
    let cg_path = drawing::new_path();
    if cg_path == 0 {
        return 0;
    }
    if points.len() == 1 {
        drawing::path_move(cg_path, points[0].location);
    } else if points.len() >= 2 {
        drawing::path_move(cg_path, bspline_location(&points, 0, 0.0));
        for segment in 0..(points.len() - 1) {
            let center = segment as isize;
            let first = control_point_at(&points, center);
            let second = control_point_at(&points, center + 1);
            let third = control_point_at(&points, center + 2);
            let control_first = Point {
                x: (4.0 * first.x + 2.0 * second.x) / 6.0,
                y: (4.0 * first.y + 2.0 * second.y) / 6.0,
            };
            let control_second = Point {
                x: (2.0 * first.x + 4.0 * second.x) / 6.0,
                y: (2.0 * first.y + 4.0 * second.y) / 6.0,
            };
            let end = Point {
                x: (first.x + 4.0 * second.x + third.x) / 6.0,
                y: (first.y + 4.0 * second.y + third.y) / 6.0,
            };
            drawing::path_curve(cg_path, control_first, control_second, end);
        }
    }
    let bezier = runtime::send(
        runtime::class_named("UIBezierPath") as Id,
        "bezierPathWithCGPath:",
        &[cg_path],
    );
    counted::release(cg_path);
    bezier
}

pub(super) extern "C" fn path_subpath(this: Id, _: Sel, range: Id) -> Id {
    let record = path_store().lock().unwrap().get(&this).cloned();
    let Some(record) = record else {
        return 0;
    };
    let lower = if range != 0 {
        property_get(range, "lower").map_or(0.0, f64::from_bits)
    } else {
        0.0
    };
    let upper = if range != 0 {
        property_get(range, "upper").map_or((record.points.len().saturating_sub(1)) as f64, f64::from_bits)
    } else {
        (record.points.len().saturating_sub(1)) as f64
    };
    let start = lower.floor().max(0.0) as usize;
    let finish = (upper.ceil().max(0.0) as usize).min(record.points.len().saturating_sub(1));
    let sliced = if start <= finish && !record.points.is_empty() {
        record.points[start..=finish].to_vec()
    } else {
        Vec::new()
    };
    let instance = runtime::alloc_instance(runtime::class_named("PKStrokePath"));
    counted::autorelease(store_path(instance, sliced, record.creation_date, 0))
}
