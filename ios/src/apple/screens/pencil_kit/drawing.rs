//! PencilKit `PKDrawing` persistence, transform/erase operations, and raster rendering.
//!
//! Used by `super::register`. Uses `super::{points, strokes}`, `core_data::{collections, data,
//! plist, string}`, `graphics::{drawing, geometry}`, `shared::{counted, object, properties,
//! type_ids}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: drawing store, `register`, serialization, append/transform/erase
//! operations, and bitmap rasterization.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::points::PointRecord;
use super::stroke_objects::{compute_stroke_bounds, store_stroke, stroke_store};
use super::strokes::{interpolate_points, path_store, store_path};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{color_rgba, make_image, uikit_image_from_cg, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{apply, concat, Point, Rect, Size, Transform, IDENTITY, NULL_RECT};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

#[derive(Clone, Default)]
struct DrawingRecord {
    strokes: Vec<Id>,
}

fn drawing_store() -> &'static Mutex<HashMap<Id, DrawingRecord>> {
    static STORE: OnceLock<Mutex<HashMap<Id, DrawingRecord>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PKDrawing`.
pub(super) fn register() {
    register_drawing();
}

fn register_drawing() {
    let class = define_class("PKDrawing", "NSObject", 8);
    methods(
        class,
        &[
            ("init", drawing_init as usize),
            ("initWithStrokes:", drawing_init_strokes as usize),
            ("initWithData:error:", drawing_init_data as usize),
            ("strokes", drawing_strokes as usize),
            ("bounds", drawing_bounds as usize),
            ("dataRepresentation", drawing_data_representation as usize),
            ("drawingByAppendingDrawing:", drawing_appending_drawing as usize),
            ("drawingByAppendingStrokes:", drawing_appending_strokes as usize),
            ("drawingByApplyingTransform:", drawing_applying_transform as usize),
            (
                "drawingByErasingStrokePath:mask:transform:",
                drawing_erasing_stroke_path as usize,
            ),
            ("imageFromRect:scale:", drawing_image_from_rect as usize),
            ("requiredContentVersion", drawing_required_version as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

// ----- PKDrawing -----

fn store_drawing(this: Id, strokes: Vec<Id>) -> Id {
    let retained: Vec<Id> = strokes.into_iter().map(counted::retain).collect();
    counted::track(this, |gone| {
        if let Some(record) = drawing_store().lock().unwrap().remove(&gone) {
            for item in record.strokes {
                counted::release(item);
            }
        }
    });
    drawing_store()
        .lock()
        .unwrap()
        .insert(this, DrawingRecord { strokes: retained });
    this
}

extern "C" fn drawing_init(this: Id, _: Sel) -> Id {
    store_drawing(this, Vec::new())
}

extern "C" fn drawing_init_strokes(this: Id, _: Sel, strokes_array: Id) -> Id {
    store_drawing(this, collections::array_items(strokes_array))
}

extern "C" fn drawing_strokes(this: Id, _: Sel) -> Id {
    let strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    counted::autorelease(collections::array_from(&strokes))
}

extern "C" fn drawing_bounds(this: Id, _: Sel) -> Rect {
    let strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    let mut union = NULL_RECT;
    for stroke in strokes {
        let box_rect = compute_stroke_bounds(stroke);
        if box_rect.origin.x.is_infinite() || box_rect.origin.y.is_infinite() {
            continue;
        }
        union = if union.origin.x.is_infinite() || union.origin.y.is_infinite() {
            box_rect
        } else {
            let min_x = union.origin.x.min(box_rect.origin.x);
            let min_y = union.origin.y.min(box_rect.origin.y);
            let max_x = (union.origin.x + union.size.width).max(box_rect.origin.x + box_rect.size.width);
            let max_y = (union.origin.y + union.size.height).max(box_rect.origin.y + box_rect.size.height);
            Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
        };
    }
    union
}

const MAX_DRAWING_DATA_BYTES: usize = 32 * 1024 * 1024;
const MAX_DRAWING_STROKES: usize = 100_000;
const MAX_DRAWING_POINTS: usize = 1_000_000;

extern "C" fn drawing_data_representation(this: Id, _: Sel) -> Id {
    let strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    let mut stroke_values = Vec::new();
    for stroke in strokes {
        let Some(record) = stroke_store().lock().unwrap().get(&stroke).cloned() else {
            continue;
        };
        let points = path_store()
            .lock()
            .unwrap()
            .get(&record.path)
            .map(|item| item.points.clone())
            .unwrap_or_default();
        let point_values: Vec<Value> = points
            .iter()
            .map(|point| {
                Value::Array(vec![
                    Value::Real(point.location.x),
                    Value::Real(point.location.y),
                    Value::Real(point.time_offset),
                    Value::Real(point.size.width),
                    Value::Real(point.size.height),
                    Value::Real(point.opacity),
                    Value::Real(point.force),
                    Value::Real(point.azimuth),
                    Value::Real(point.altitude),
                ])
            })
            .collect();
        let ink_type = if record.ink != 0 {
            let text_id = property_get(record.ink, "inkType").unwrap_or(0) as Id;
            if text_id != 0 {
                string::get(text_id)
            } else {
                "com.apple.ink.pen".to_string()
            }
        } else {
            "com.apple.ink.pen".to_string()
        };
        let rgba = stroke_rgba(record.ink);
        let transform = record.transform;
        stroke_values.push(Value::Dict(vec![
            ("inkType".to_string(), Value::String(ink_type)),
            (
                "color".to_string(),
                Value::Array(vec![
                    Value::Real(rgba[0] as f64),
                    Value::Real(rgba[1] as f64),
                    Value::Real(rgba[2] as f64),
                    Value::Real(rgba[3] as f64),
                ]),
            ),
            (
                "transform".to_string(),
                Value::Array(vec![
                    Value::Real(transform.a),
                    Value::Real(transform.b),
                    Value::Real(transform.c),
                    Value::Real(transform.d),
                    Value::Real(transform.tx),
                    Value::Real(transform.ty),
                ]),
            ),
            ("randomSeed".to_string(), Value::Integer(record.random_seed as i64)),
            ("points".to_string(), Value::Array(point_values)),
        ]));
    }
    let bytes = plist::to_binary(&Value::Dict(vec![
        ("format".to_string(), Value::String("PKDrawing".to_string())),
        ("version".to_string(), Value::Integer(1)),
        ("strokes".to_string(), Value::Array(stroke_values)),
    ]));
    counted::autorelease(data::make(&bytes))
}

fn write_drawing_decode_error(error_out: *mut Id) {
    if !error_out.is_null() {
        let domain = counted::autorelease(string::make("NSCocoaErrorDomain"));
        let error = runtime::send(
            runtime::class_named("NSError") as Id,
            "errorWithDomain:code:userInfo:",
            &[domain, 3, 0],
        );
        unsafe { *error_out = error };
    }
}

fn make_uicolor_rgba(rgba: [f64; 4]) -> Id {
    let class = runtime::class_named("UIColor");
    let selector = runtime::sel("colorWithRed:green:blue:alpha:");
    if let Some(implementation) = runtime::imp_for(class, selector) {
        let call: extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
        call(class, selector, rgba[0], rgba[1], rgba[2], rgba[3])
    } else {
        0
    }
}

extern "C" fn drawing_init_data(this: Id, _: Sel, raw_data: Id, error_out: *mut Id) -> Id {
    let bytes = data::bytes(raw_data);
    if bytes.is_empty() {
        return store_drawing(this, Vec::new());
    }
    if bytes.len() > MAX_DRAWING_DATA_BYTES {
        write_drawing_decode_error(error_out);
        counted::release(this);
        return 0;
    }
    let Some(Value::Dict(root)) = plist::parse(&bytes) else {
        write_drawing_decode_error(error_out);
        counted::release(this);
        return 0;
    };
    let mut has_magic = false;
    let mut stroke_entries: Option<Vec<Value>> = None;
    for (key, entry) in root {
        match (key.as_str(), entry) {
            ("format", Value::String(tag)) if tag == "PKDrawing" => has_magic = true,
            ("strokes", Value::Array(items)) => stroke_entries = Some(items),
            _ => {}
        }
    }
    let Some(items) = stroke_entries.filter(|_| has_magic) else {
        write_drawing_decode_error(error_out);
        counted::release(this);
        return 0;
    };
    if items.len() > MAX_DRAWING_STROKES {
        write_drawing_decode_error(error_out);
        counted::release(this);
        return 0;
    }
    let mut strokes = Vec::with_capacity(items.len());
    let mut total_points = 0usize;
    let read_number = |numbers: &[Value], slot: usize, fallback: f64| match numbers.get(slot) {
        Some(Value::Real(number)) if number.is_finite() => *number,
        Some(Value::Integer(number)) => *number as f64,
        _ => fallback,
    };
    for item in items {
        let Value::Dict(fields) = item else {
            write_drawing_decode_error(error_out);
            counted::release(this);
            return 0;
        };
        let mut ink_name = "com.apple.ink.pen".to_string();
        let mut rgba = [0.0, 0.0, 0.0, 1.0];
        let mut transform = IDENTITY;
        let mut random_seed = 0u32;
        let mut points = Vec::new();
        for (field_name, field_value) in fields {
            match (field_name.as_str(), field_value) {
                ("inkType", Value::String(name)) => ink_name = name,
                ("color", Value::Array(channels)) if channels.len() >= 4 => {
                    for (lane, channel) in rgba.iter_mut().enumerate() {
                        *channel = read_number(&channels, lane, *channel).clamp(0.0, 1.0);
                    }
                }
                ("transform", Value::Array(parts)) if parts.len() >= 6 => {
                    transform = Transform {
                        a: read_number(&parts, 0, 1.0),
                        b: read_number(&parts, 1, 0.0),
                        c: read_number(&parts, 2, 0.0),
                        d: read_number(&parts, 3, 1.0),
                        tx: read_number(&parts, 4, 0.0),
                        ty: read_number(&parts, 5, 0.0),
                    };
                }
                ("randomSeed", Value::Integer(seed)) => random_seed = seed as u32,
                ("points", Value::Array(rows)) => {
                    total_points = total_points.saturating_add(rows.len());
                    if total_points > MAX_DRAWING_POINTS {
                        write_drawing_decode_error(error_out);
                        counted::release(this);
                        return 0;
                    }
                    for row in rows {
                        let Value::Array(numbers) = row else {
                            write_drawing_decode_error(error_out);
                            counted::release(this);
                            return 0;
                        };
                        points.push(PointRecord {
                            location: Point {
                                x: read_number(&numbers, 0, 0.0),
                                y: read_number(&numbers, 1, 0.0),
                            },
                            time_offset: read_number(&numbers, 2, 0.0),
                            size: Size {
                                width: read_number(&numbers, 3, 4.0),
                                height: read_number(&numbers, 4, 4.0),
                            },
                            opacity: read_number(&numbers, 5, 1.0),
                            force: read_number(&numbers, 6, 1.0),
                            azimuth: read_number(&numbers, 7, 0.0),
                            altitude: read_number(&numbers, 8, std::f64::consts::FRAC_PI_2),
                            ..PointRecord::default()
                        });
                    }
                }
                _ => {}
            }
        }
        let ink = counted::autorelease(runtime::alloc_instance(runtime::class_named("PKInk")));
        property_set_object(ink, "inkType", counted::autorelease(string::make(&ink_name)));
        let color = make_uicolor_rgba(rgba);
        if color != 0 {
            property_set_object(ink, "color", color);
        }
        let path = counted::autorelease(store_path(
            runtime::alloc_instance(runtime::class_named("PKStrokePath")),
            points,
            0,
            0,
        ));
        let stroke = counted::autorelease(store_stroke(
            runtime::alloc_instance(runtime::class_named("PKStroke")),
            ink,
            path,
            transform,
            0,
            random_seed,
            0,
            0,
            0,
        ));
        strokes.push(stroke);
    }
    store_drawing(this, strokes)
}

extern "C" fn drawing_appending_drawing(this: Id, _: Sel, other: Id) -> Id {
    let mut strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    if let Some(extra) = drawing_store().lock().unwrap().get(&other) {
        strokes.extend(extra.strokes.iter().copied());
    }
    let instance = runtime::alloc_instance(runtime::class_named("PKDrawing"));
    counted::autorelease(store_drawing(instance, strokes))
}

extern "C" fn drawing_appending_strokes(this: Id, _: Sel, extra_array: Id) -> Id {
    let mut strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    strokes.extend(collections::array_items(extra_array));
    let instance = runtime::alloc_instance(runtime::class_named("PKDrawing"));
    counted::autorelease(store_drawing(instance, strokes))
}

extern "C" fn drawing_applying_transform(this: Id, _: Sel, transform: Transform) -> Id {
    let strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    let mut transformed = Vec::with_capacity(strokes.len());
    for stroke in strokes {
        let Some(record) = stroke_store().lock().unwrap().get(&stroke).cloned() else {
            continue;
        };
        let combined = concat(record.transform, transform);
        let copy = counted::autorelease(store_stroke(
            runtime::alloc_instance(runtime::class_named("PKStroke")),
            record.ink,
            record.path,
            combined,
            record.mask,
            record.random_seed,
            0,
            record.render_group_identifier,
            record.render_state,
        ));
        transformed.push(copy);
    }
    let instance = runtime::alloc_instance(runtime::class_named("PKDrawing"));
    counted::autorelease(store_drawing(instance, transformed))
}

extern "C" fn drawing_erasing_stroke_path(this: Id, _: Sel, eraser_path: Id, _mask: Id, transform: Transform) -> Id {
    let eraser_points: Vec<Point> = path_store()
        .lock()
        .unwrap()
        .get(&eraser_path)
        .map(|record| {
            record
                .points
                .iter()
                .map(|point| {
                    let (tx, ty) = apply(transform, point.location.x, point.location.y);
                    Point { x: tx, y: ty }
                })
                .collect()
        })
        .unwrap_or_default();
    let strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    let mut kept = Vec::new();
    for stroke in strokes {
        let bounds = compute_stroke_bounds(stroke);
        let hits = eraser_points.iter().any(|point| {
            point.x >= bounds.origin.x - 8.0
                && point.x <= bounds.origin.x + bounds.size.width + 8.0
                && point.y >= bounds.origin.y - 8.0
                && point.y <= bounds.origin.y + bounds.size.height + 8.0
        });
        if !hits {
            kept.push(stroke);
        }
    }
    let instance = runtime::alloc_instance(runtime::class_named("PKDrawing"));
    counted::autorelease(store_drawing(instance, kept))
}

extern "C" fn drawing_image_from_rect(this: Id, _: Sel, rect: Rect, scale: f64) -> Id {
    let effective_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    if !rect.origin.x.is_finite()
        || !rect.origin.y.is_finite()
        || !rect.size.width.is_finite()
        || !rect.size.height.is_finite()
    {
        return 0;
    }
    let width = ((rect.size.width * effective_scale).round() as usize).clamp(1, 4096);
    let height = ((rect.size.height * effective_scale).round() as usize).clamp(1, 4096);
    let mut pixels = vec![0u8; width * height * 4];
    let strokes = drawing_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|record| record.strokes.clone())
        .unwrap_or_default();
    for stroke in strokes {
        let Some(record) = stroke_store().lock().unwrap().get(&stroke).cloned() else {
            continue;
        };
        let rgba = stroke_rgba(record.ink);
        let points = path_store()
            .lock()
            .unwrap()
            .get(&record.path)
            .map(|item| item.points.clone())
            .unwrap_or_default();
        if points.is_empty() {
            continue;
        }
        let samples = (points.len().saturating_sub(1) * 8).max(1);
        for step in 0..=samples {
            let parameter = (step as f64 / samples as f64) * (points.len().saturating_sub(1) as f64);
            let point = interpolate_points(&points, parameter);
            let (tx, ty) = apply(record.transform, point.location.x, point.location.y);
            let mapped = Point { x: tx, y: ty };
            let center_x = (mapped.x - rect.origin.x) * effective_scale;
            let center_y = (mapped.y - rect.origin.y) * effective_scale;
            let radius = ((point.size.width.max(point.size.height) * 0.5) * effective_scale).max(1.0);
            let alpha = (rgba[3] * point.opacity as f32).clamp(0.0, 1.0);
            stamp_disc(
                &mut pixels,
                width,
                height,
                center_x,
                center_y,
                radius,
                [rgba[0], rgba[1], rgba[2], alpha],
            );
        }
    }
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: pixels,
    };
    let cg_image = make_image(bitmap);
    if cg_image == 0 {
        return 0;
    }
    let ui_image = uikit_image_from_cg(cg_image, effective_scale, 0);
    counted::release(cg_image);
    counted::autorelease(ui_image)
}

fn stroke_rgba(ink: Id) -> [f32; 4] {
    if ink == 0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let color = property_get(ink, "color").unwrap_or(0) as Id;
    if color == 0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let cg_color = runtime::send(color, "CGColor", &[]);
    if cg_color != 0 {
        return color_rgba(cg_color)
            .map(|parts| parts.map(|channel| channel as f32))
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    }
    [0.0, 0.0, 0.0, 1.0]
}

fn stamp_disc(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    center_x: f64,
    center_y: f64,
    radius: f64,
    rgba: [f32; 4],
) {
    let min_x = (center_x - radius).floor().max(0.0) as usize;
    let max_x = (center_x + radius).ceil().min((width - 1) as f64) as usize;
    let min_y = (center_y - radius).floor().max(0.0) as usize;
    let max_y = (center_y + radius).ceil().min((height - 1) as f64) as usize;
    let radius_sq = radius * radius;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let delta_x = x as f64 - center_x;
            let delta_y = y as f64 - center_y;
            if delta_x * delta_x + delta_y * delta_y > radius_sq {
                continue;
            }
            let offset = (y * width + x) * 4;
            let source_alpha = rgba[3];
            let inverse = 1.0 - source_alpha;
            let dest_red = pixels[offset] as f32 / 255.0;
            let dest_green = pixels[offset + 1] as f32 / 255.0;
            let dest_blue = pixels[offset + 2] as f32 / 255.0;
            let dest_alpha = pixels[offset + 3] as f32 / 255.0;
            pixels[offset] = ((rgba[0] * source_alpha + dest_red * inverse).clamp(0.0, 1.0) * 255.0) as u8;
            pixels[offset + 1] = ((rgba[1] * source_alpha + dest_green * inverse).clamp(0.0, 1.0) * 255.0) as u8;
            pixels[offset + 2] = ((rgba[2] * source_alpha + dest_blue * inverse).clamp(0.0, 1.0) * 255.0) as u8;
            pixels[offset + 3] = ((source_alpha + dest_alpha * inverse).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
}

extern "C" fn drawing_required_version(_: Id, _: Sel) -> isize {
    1
}
