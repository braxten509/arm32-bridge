//! PencilKit `PKStroke` object storage, bounds calculation, and substroke slicing.
//!
//! Used by `super::{drawing, strokes}`. Uses `super::strokes::{path_count, path_store, path_subpath}`,
//! `core_data::collections`, `graphics::geometry`, `shared::{counted, object, properties, type_ids}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `StrokeRecord` and `stroke_store`, `register_stroke`, and `PKStroke`
//! handlers and render-bounds computation.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::strokes::{path_count, path_store, path_subpath};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{apply, Point, Rect, Transform, IDENTITY, NULL_RECT};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

#[derive(Clone)]
pub(super) struct StrokeRecord {
    pub(super) ink: Id,
    pub(super) path: Id,
    pub(super) transform: Transform,
    pub(super) mask: Id,
    pub(super) random_seed: u32,
    pub(super) stroke_identifier: Id,
    pub(super) render_group_identifier: Id,
    pub(super) render_state: Id,
}

pub(super) fn stroke_store() -> &'static Mutex<HashMap<Id, StrokeRecord>> {
    static STORE: OnceLock<Mutex<HashMap<Id, StrokeRecord>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn register_stroke() {
    let class = define_class("PKStroke", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithInk:strokePath:transform:mask:", stroke_init as usize),
            (
                "initWithInk:strokePath:transform:mask:randomSeed:",
                stroke_init_seed as usize,
            ),
            (
                "initWithInk:strokePath:transform:mask:randomSeed:strokeID:renderGroupID:renderState:",
                stroke_init_full as usize,
            ),
            ("ink", stroke_ink as usize),
            ("path", stroke_path as usize),
            ("transform", stroke_transform as usize),
            ("mask", stroke_mask as usize),
            ("maskedPathRanges", stroke_masked_ranges as usize),
            ("randomSeed", stroke_random_seed as usize),
            ("renderBounds", stroke_render_bounds as usize),
            ("renderGroupID", stroke_render_group as usize),
            ("renderState", stroke_render_state as usize),
            ("requiredContentVersion", stroke_required_version as usize),
            ("strokeID", stroke_identifier as usize),
            ("substrokeWithRange:", stroke_substroke as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

// ----- PKStroke -----

#[allow(clippy::too_many_arguments)]
pub(super) fn store_stroke(
    this: Id,
    ink: Id,
    path: Id,
    transform: Transform,
    mask: Id,
    random_seed: u32,
    stroke_identifier: Id,
    render_group_identifier: Id,
    render_state: Id,
) -> Id {
    let retained_id = if stroke_identifier != 0 {
        counted::retain(stroke_identifier)
    } else {
        counted::retain(runtime::send(runtime::class_named("NSUUID") as Id, "UUID", &[]))
    };
    let retained_state = if render_state != 0 {
        counted::retain(render_state)
    } else {
        runtime::alloc_instance(runtime::class_named("PKStrokeRenderState"))
    };
    counted::track(this, |gone| {
        if let Some(record) = stroke_store().lock().unwrap().remove(&gone) {
            counted::release(record.ink);
            counted::release(record.path);
            counted::release(record.mask);
            counted::release(record.stroke_identifier);
            counted::release(record.render_group_identifier);
            counted::release(record.render_state);
        }
    });
    stroke_store().lock().unwrap().insert(
        this,
        StrokeRecord {
            ink: counted::retain(ink),
            path: counted::retain(path),
            transform,
            mask: counted::retain(mask),
            random_seed,
            stroke_identifier: retained_id,
            render_group_identifier: counted::retain(render_group_identifier),
            render_state: retained_state,
        },
    );
    this
}

extern "C" fn stroke_init(this: Id, _: Sel, ink: Id, path: Id, transform: Transform, mask: Id) -> Id {
    store_stroke(this, ink, path, transform, mask, 0, 0, 0, 0)
}

extern "C" fn stroke_init_seed(this: Id, _: Sel, ink: Id, path: Id, transform: Transform, mask: Id, seed: u32) -> Id {
    store_stroke(this, ink, path, transform, mask, seed, 0, 0, 0)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn stroke_init_full(
    this: Id,
    _: Sel,
    ink: Id,
    path: Id,
    transform: Transform,
    mask: Id,
    seed: u32,
    identifier: Id,
    group_identifier: Id,
    render_state: Id,
) -> Id {
    store_stroke(
        this,
        ink,
        path,
        transform,
        mask,
        seed,
        identifier,
        group_identifier,
        render_state,
    )
}

extern "C" fn stroke_ink(this: Id, _: Sel) -> Id {
    stroke_store().lock().unwrap().get(&this).map_or(0, |record| record.ink)
}
extern "C" fn stroke_path(this: Id, _: Sel) -> Id {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.path)
}
extern "C" fn stroke_transform(this: Id, _: Sel) -> Transform {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(IDENTITY, |record| record.transform)
}
extern "C" fn stroke_mask(this: Id, _: Sel) -> Id {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.mask)
}
extern "C" fn stroke_masked_ranges(this: Id, _: Sel) -> Id {
    let count = path_count(stroke_path(this, 0), 0);
    if count == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let range = counted::autorelease(runtime::alloc_instance(runtime::class_named("PKFloatRange")));
    property_set(range, "lower", 0.0f64.to_bits());
    property_set(range, "upper", (count.saturating_sub(1) as f64).to_bits());
    counted::autorelease(collections::array_from(&[range]))
}
extern "C" fn stroke_random_seed(this: Id, _: Sel) -> u32 {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.random_seed)
}
extern "C" fn stroke_render_group(this: Id, _: Sel) -> Id {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.render_group_identifier)
}
extern "C" fn stroke_render_state(this: Id, _: Sel) -> Id {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.render_state)
}
extern "C" fn stroke_required_version(_: Id, _: Sel) -> isize {
    1
}
extern "C" fn stroke_identifier(this: Id, _: Sel) -> Id {
    stroke_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |record| record.stroke_identifier)
}

pub(super) fn compute_stroke_bounds(stroke: Id) -> Rect {
    let record = stroke_store().lock().unwrap().get(&stroke).cloned();
    let Some(record) = record else {
        return NULL_RECT;
    };
    let points = path_store()
        .lock()
        .unwrap()
        .get(&record.path)
        .map(|item| item.points.clone())
        .unwrap_or_default();
    if points.is_empty() {
        return NULL_RECT;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for item in &points {
        let (tx, ty) = apply(record.transform, item.location.x, item.location.y);
        let transformed = Point { x: tx, y: ty };
        let pad_x = item.size.width * 0.5;
        let pad_y = item.size.height * 0.5;
        min_x = min_x.min(transformed.x - pad_x);
        min_y = min_y.min(transformed.y - pad_y);
        max_x = max_x.max(transformed.x + pad_x);
        max_y = max_y.max(transformed.y + pad_y);
    }
    Rect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
}

extern "C" fn stroke_render_bounds(this: Id, _: Sel) -> Rect {
    compute_stroke_bounds(this)
}

extern "C" fn stroke_substroke(this: Id, _: Sel, range: Id) -> Id {
    let record = stroke_store().lock().unwrap().get(&this).cloned();
    let Some(record) = record else {
        return 0;
    };
    let subpath = path_subpath(record.path, 0, range);
    let instance = runtime::alloc_instance(runtime::class_named("PKStroke"));
    counted::autorelease(store_stroke(
        instance,
        record.ink,
        subpath,
        record.transform,
        record.mask,
        record.random_seed,
        0,
        record.render_group_identifier,
        record.render_state,
    ))
}
