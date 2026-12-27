//! PencilKit stroke points, float ranges, render state, and bezier conversion points.
//!
//! Used by `super::{strokes, register}`. Uses `shared::{counted, object, properties, type_ids}`,
//! `graphics::geometry`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `PointRecord`, point store, `register`, support types, and
//! `PKStrokePoint` handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

#[derive(Clone, Copy)]
pub(super) struct PointRecord {
    pub(super) location: Point,
    pub(super) time_offset: f64,
    pub(super) size: Size,
    pub(super) opacity: f64,
    pub(super) force: f64,
    pub(super) azimuth: f64,
    pub(super) altitude: f64,
    pub(super) secondary_scale: f64,
    pub(super) threshold: f64,
    pub(super) lateral_jitter: f64,
}

impl Default for PointRecord {
    fn default() -> Self {
        Self {
            location: Point { x: 0.0, y: 0.0 },
            time_offset: 0.0,
            size: Size {
                width: 4.0,
                height: 4.0,
            },
            opacity: 1.0,
            force: 1.0,
            azimuth: 0.0,
            altitude: std::f64::consts::FRAC_PI_2,
            secondary_scale: 1.0,
            threshold: 0.0,
            lateral_jitter: 0.0,
        }
    }
}

fn point_store() -> &'static Mutex<HashMap<Id, PointRecord>> {
    static STORE: OnceLock<Mutex<HashMap<Id, PointRecord>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PKFloatRange`, `PKStrokeRenderState`, `PKConvertedBezierPoint`, and `PKStrokePoint`.
pub(super) fn register() {
    register_support_types();
    register_stroke_point();
}

fn register_support_types() {
    let range_class = define_class("PKFloatRange", "NSObject", 8);
    methods(
        range_class,
        &[
            ("initWithLowerBound:upperBound:", range_init as usize),
            ("lowerBound", range_lower as usize),
            ("upperBound", range_upper as usize),
        ],
    );
    type_ids::bind_counted_class(range_class);

    let render_state = define_class("PKStrokeRenderState", "NSObject", 8);
    methods(render_state, &[("grainOffset", render_state_grain_offset as usize)]);
    type_ids::bind_counted_class(render_state);

    let bezier_point = define_class("PKConvertedBezierPoint", "NSObject", 8);
    methods(
        bezier_point,
        &[
            ("bezierSegmentIndex", bezier_point_segment as usize),
            ("index", bezier_point_index as usize),
            ("pointCount", bezier_point_count as usize),
            ("location", bezier_point_location as usize),
        ],
    );
    type_ids::bind_counted_class(bezier_point);
}

fn register_stroke_point() {
    let class = define_class("PKStrokePoint", "NSObject", 8);
    methods(
        class,
        &[
            (
                "initWithLocation:timeOffset:size:opacity:force:azimuth:altitude:",
                point_init_basic as usize,
            ),
            (
                "initWithLocation:timeOffset:size:opacity:force:azimuth:altitude:secondaryScale:",
                point_init_secondary as usize,
            ),
            (
                "initWithLocation:timeOffset:size:opacity:force:azimuth:altitude:secondaryScale:threshold:",
                point_init_threshold as usize,
            ),
            (
                "initWithLocation:timeOffset:size:opacity:force:azimuth:altitude:secondaryScale:threshold:lateralJitter:",
                point_init_full as usize,
            ),
            ("location", point_location as usize),
            ("timeOffset", point_time_offset as usize),
            ("size", point_size as usize),
            ("opacity", point_opacity as usize),
            ("force", point_force as usize),
            ("azimuth", point_azimuth as usize),
            ("altitude", point_altitude as usize),
            ("secondaryScale", point_secondary_scale as usize),
            ("threshold", point_threshold as usize),
            ("lateralJitter", point_lateral_jitter as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

// ----- Support types -----

extern "C" fn range_init(this: Id, _: Sel, lower: f64, upper: f64) -> Id {
    property_set(this, "lower", lower.to_bits());
    property_set(this, "upper", upper.to_bits());
    this
}

extern "C" fn range_lower(this: Id, _: Sel) -> f64 {
    property_get(this, "lower").map_or(0.0, f64::from_bits)
}

extern "C" fn range_upper(this: Id, _: Sel) -> f64 {
    property_get(this, "upper").map_or(0.0, f64::from_bits)
}

extern "C" fn render_state_grain_offset(this: Id, _: Sel) -> Point {
    Point {
        x: property_get(this, "grainX").map_or(0.0, f64::from_bits),
        y: property_get(this, "grainY").map_or(0.0, f64::from_bits),
    }
}

extern "C" fn bezier_point_segment(this: Id, _: Sel) -> usize {
    property_get(this, "segment").unwrap_or(0) as usize
}

extern "C" fn bezier_point_index(this: Id, _: Sel) -> usize {
    property_get(this, "index").unwrap_or(0) as usize
}

extern "C" fn bezier_point_count(this: Id, _: Sel) -> usize {
    property_get(this, "pointCount").unwrap_or(0) as usize
}

extern "C" fn bezier_point_location(this: Id, _: Sel) -> Point {
    Point {
        x: property_get(this, "locX").map_or(0.0, f64::from_bits),
        y: property_get(this, "locY").map_or(0.0, f64::from_bits),
    }
}

// ----- PKStrokePoint -----

fn store_point(this: Id, record: PointRecord) -> Id {
    counted::track(this, |gone| {
        point_store().lock().unwrap().remove(&gone);
    });
    point_store().lock().unwrap().insert(this, record);
    this
}

pub(super) fn make_point_object(record: PointRecord) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("PKStrokePoint"));
    counted::autorelease(store_point(instance, record))
}

extern "C" fn point_init_basic(
    this: Id,
    _: Sel,
    location: Point,
    time_offset: f64,
    size: Size,
    opacity: f64,
    force: f64,
    azimuth: f64,
    altitude: f64,
) -> Id {
    store_point(
        this,
        PointRecord {
            location,
            time_offset,
            size,
            opacity,
            force,
            azimuth,
            altitude,
            ..PointRecord::default()
        },
    )
}

extern "C" fn point_init_secondary(
    this: Id,
    _: Sel,
    location: Point,
    time_offset: f64,
    size: Size,
    opacity: f64,
    force: f64,
    azimuth: f64,
    altitude: f64,
    secondary_scale: f64,
) -> Id {
    store_point(
        this,
        PointRecord {
            location,
            time_offset,
            size,
            opacity,
            force,
            azimuth,
            altitude,
            secondary_scale,
            ..PointRecord::default()
        },
    )
}

extern "C" fn point_init_threshold(
    this: Id,
    _: Sel,
    location: Point,
    time_offset: f64,
    size: Size,
    opacity: f64,
    force: f64,
    azimuth: f64,
    altitude: f64,
    secondary_scale: f64,
    threshold: f64,
) -> Id {
    store_point(
        this,
        PointRecord {
            location,
            time_offset,
            size,
            opacity,
            force,
            azimuth,
            altitude,
            secondary_scale,
            threshold,
            ..PointRecord::default()
        },
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn point_init_full(
    this: Id,
    _: Sel,
    location: Point,
    time_offset: f64,
    size: Size,
    opacity: f64,
    force: f64,
    azimuth: f64,
    altitude: f64,
    secondary_scale: f64,
    threshold: f64,
    lateral_jitter: f64,
) -> Id {
    store_point(
        this,
        PointRecord {
            location,
            time_offset,
            size,
            opacity,
            force,
            azimuth,
            altitude,
            secondary_scale,
            threshold,
            lateral_jitter,
        },
    )
}

pub(super) fn read_point(this: Id) -> PointRecord {
    point_store().lock().unwrap().get(&this).copied().unwrap_or_default()
}

extern "C" fn point_location(this: Id, _: Sel) -> Point {
    read_point(this).location
}
extern "C" fn point_time_offset(this: Id, _: Sel) -> f64 {
    read_point(this).time_offset
}
extern "C" fn point_size(this: Id, _: Sel) -> Size {
    read_point(this).size
}
extern "C" fn point_opacity(this: Id, _: Sel) -> f64 {
    read_point(this).opacity
}
extern "C" fn point_force(this: Id, _: Sel) -> f64 {
    read_point(this).force
}
extern "C" fn point_azimuth(this: Id, _: Sel) -> f64 {
    read_point(this).azimuth
}
extern "C" fn point_altitude(this: Id, _: Sel) -> f64 {
    read_point(this).altitude
}
extern "C" fn point_secondary_scale(this: Id, _: Sel) -> f64 {
    read_point(this).secondary_scale
}
extern "C" fn point_threshold(this: Id, _: Sel) -> f64 {
    read_point(this).threshold
}
extern "C" fn point_lateral_jitter(this: Id, _: Sel) -> f64 {
    read_point(this).lateral_jitter
}
