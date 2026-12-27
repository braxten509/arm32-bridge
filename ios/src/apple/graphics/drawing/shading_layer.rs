//! Core Graphics `CGFunction`, `CGShading`, `CGPattern`, and `CGLayer` C APIs.
//!
//! Used by `drawing::register` and `context_extras` to evaluate analytic color functions, render
//! axial and radial shadings onto canvases, manage tiling patterns, and host off-screen `CGLayer`
//! bitmap contexts.
//!
//! Uses `super::{canvas_state, color_extras, color_space, context_calls, pixel_format}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: layout constants, C callback structs and Rust backing state types,
//! `register()`, shading/pattern helpers for `context_extras`, and all 21 `CGFunction*`/
//! `CGShading*`/`CGPattern*`/`CGLayer*` C entry points.

use std::sync::OnceLock;

use super::canvas_state::Blend;
use super::color_extras::{color_space_component_count, convert_space_to_rgba};
use super::color_space::space_create_rgb;
use super::context_calls::{bitmap_context_create, bitmap_context_create_image, context_draw_image, locked};
use super::pixel_format::{premultiply, scaled, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{self, Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;
const SHADING_EPSILON: f64 = 1e-12;
const LAYER_BITS_PER_COMPONENT: usize = 8;
const LAYER_BYTES_PER_PIXEL: usize = 4;

static FUNCTION_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static SHADING_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static LAYER_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

type FunctionEvaluateCallback = extern "C" fn(usize, *const f64, *mut f64);
type ReleaseInfoCallback = extern "C" fn(usize);

#[repr(C)]
struct FunctionCallbacks {
    version: u32,
    evaluate: Option<FunctionEvaluateCallback>,
    release_info: Option<ReleaseInfoCallback>,
}

struct FunctionState {
    info: usize,
    domain_dimension: usize,
    domain: Vec<f64>,
    range_dimension: usize,
    range: Vec<f64>,
    evaluate: Option<FunctionEvaluateCallback>,
    release_info: Option<ReleaseInfoCallback>,
}

impl Drop for FunctionState {
    fn drop(&mut self) {
        if let Some(release) = self.release_info {
            release(self.info);
        }
    }
}

enum ShadingKind {
    Axial {
        start: Point,
        end: Point,
    },
    Radial {
        start: Point,
        start_radius: f64,
        end: Point,
        end_radius: f64,
    },
}

struct ShadingState {
    space: Id,
    function: Id,
    kind: ShadingKind,
    extend_start: bool,
    extend_end: bool,
}

impl Drop for ShadingState {
    fn drop(&mut self) {
        if self.function != 0 {
            counted::release(self.function);
        }
    }
}

struct LayerState {
    context: Id,
    size: Size,
}

impl Drop for LayerState {
    fn drop(&mut self) {
        if self.context != 0 {
            counted::release(self.context);
        }
    }
}

/// Registers all 4 `CGFunction*`, 5 `CGShading*`, and 8 `CGLayer*` functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_function_class();
    ensure_shading_class();
    ensure_layer_class();
    for (name, function) in [
        ("CGFunctionGetTypeID", function_get_type_id as usize),
        ("CGFunctionCreate", function_create as usize),
        ("CGFunctionRetain", function_retain as usize),
        ("CGFunctionRelease", function_release as usize),
        ("CGShadingGetTypeID", shading_get_type_id as usize),
        ("CGShadingCreateAxial", shading_create_axial as usize),
        ("CGShadingCreateRadial", shading_create_radial as usize),
        ("CGShadingRetain", shading_retain as usize),
        ("CGShadingRelease", shading_release as usize),
        ("CGLayerGetTypeID", layer_get_type_id as usize),
        ("CGLayerCreateWithContext", layer_create_with_context as usize),
        ("CGLayerGetContext", layer_get_context as usize),
        ("CGLayerGetSize", layer_get_size as usize),
        ("CGLayerRetain", layer_retain as usize),
        ("CGLayerRelease", layer_release as usize),
        ("CGContextDrawLayerAtPoint", context_draw_layer_at_point as usize),
        ("CGContextDrawLayerInRect", context_draw_layer_in_rect as usize),
    ] {
        registry.function(name, function);
    }
}

/// Renders a `CGShadingRef` onto `context`, evaluating its `CGFunctionRef` outside the canvas lock.
pub(super) fn draw_shading_on_context(context: Id, shading: Id) {
    let Some(state) = object_state::<ShadingState>(shading, ensure_shading_class().0) else {
        return;
    };
    let Some(function) = object_state::<FunctionState>(state.function, ensure_function_class().0) else {
        return;
    };
    let Some((width, height, ctm, alpha)) =
        locked(context).map(|canvas| (canvas.width, canvas.height, canvas.state.ctm, canvas.state.alpha as f32))
    else {
        return;
    };
    let Some(inverse) = geometry::invert(ctm) else {
        return;
    };
    let (domain_min, domain_max) = if function.domain.len() >= 2 {
        (function.domain[0], function.domain[1])
    } else {
        (0.0, 1.0)
    };
    let needed = color_space_component_count(state.space) + 1;
    let mut output_values = vec![0.0f64; needed.max(1)];
    let mut samples: Vec<Option<[f32; 4]>> = vec![None; width * height];

    // Evaluate all pixels without holding the canvas lock so callbacks may safely query `context`.
    for y in 0..height {
        for x in 0..width {
            let (user_x, user_y) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
            let Some(unit_progress) = shading_parameter(&state.kind, user_x, user_y) else {
                continue;
            };
            let clamped = if unit_progress < 0.0 {
                if !state.extend_start {
                    continue;
                }
                0.0
            } else if unit_progress > 1.0 {
                if !state.extend_end {
                    continue;
                }
                1.0
            } else {
                unit_progress
            };
            let input_value = domain_min + clamped * (domain_max - domain_min);
            if !evaluate_function(function, input_value, &mut output_values[..needed]) {
                continue;
            }
            if let Some(rgba) = convert_space_to_rgba(state.space, &output_values[..needed]) {
                samples[y * width + x] = Some(scaled(premultiply(rgba), alpha));
            }
        }
    }

    if let Some(mut canvas) = locked(context) {
        for y in 0..height.min(canvas.height) {
            for x in 0..width.min(canvas.width) {
                if let Some(color) = samples[y * width + x] {
                    canvas.blend(x, y, color, 1.0, &Blend::Over);
                }
            }
        }
    }
}

fn shading_parameter(kind: &ShadingKind, user_x: f64, user_y: f64) -> Option<f64> {
    match *kind {
        ShadingKind::Axial { start, end } => {
            let delta_x = end.x - start.x;
            let delta_y = end.y - start.y;
            let length_squared = delta_x * delta_x + delta_y * delta_y;
            if length_squared < SHADING_EPSILON {
                return None;
            }
            Some(((user_x - start.x) * delta_x + (user_y - start.y) * delta_y) / length_squared)
        }
        ShadingKind::Radial {
            start,
            start_radius,
            end,
            end_radius,
        } => {
            let delta_x = end.x - start.x;
            let delta_y = end.y - start.y;
            let delta_radius = end_radius - start_radius;
            let quadratic = delta_x * delta_x + delta_y * delta_y - delta_radius * delta_radius;
            let offset_x = user_x - start.x;
            let offset_y = user_y - start.y;
            let linear = offset_x * delta_x + offset_y * delta_y + start_radius * delta_radius;
            let constant = offset_x * offset_x + offset_y * offset_y - start_radius * start_radius;
            if quadratic.abs() < SHADING_EPSILON {
                if linear.abs() < SHADING_EPSILON {
                    return None;
                }
                Some(constant / (2.0 * linear))
            } else {
                let discriminant = linear * linear - quadratic * constant;
                if discriminant < 0.0 {
                    return None;
                }
                let root = discriminant.sqrt();
                let first = (linear + root) / quadratic;
                let second = (linear - root) / quadratic;
                let (big, small) = if first >= second {
                    (first, second)
                } else {
                    (second, first)
                };
                if start_radius + big * delta_radius >= 0.0 {
                    Some(big)
                } else if start_radius + small * delta_radius >= 0.0 {
                    Some(small)
                } else {
                    None
                }
            }
        }
    }
}

fn evaluate_function(function: &FunctionState, input_value: f64, out: &mut [f64]) -> bool {
    let Some(evaluate) = function.evaluate else {
        return false;
    };
    if function.domain_dimension != 1 || function.range_dimension == 0 {
        return false;
    }
    let mut raw = vec![0.0f64; function.range_dimension];
    let input = [input_value];
    evaluate(function.info, input.as_ptr(), raw.as_mut_ptr());
    let copied = function.range_dimension.min(out.len());
    for i in 0..copied {
        let mut value = raw[i];
        if function.range.len() >= (i + 1) * 2 {
            value = value.clamp(function.range[i * 2], function.range[i * 2 + 1]);
        }
        out[i] = value;
    }
    if out.len() > copied {
        out[copied] = 1.0;
    }
    true
}

fn define_counted_class(name: &str) -> (Class, usize) {
    let class = define_class(name, "NSObject", INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    (class, type_id)
}

fn make_counted<StateType>(class: Class, state: StateType) -> Id {
    let object = runtime::alloc_instance(class);
    let pointer = Box::into_raw(Box::new(state)) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = pointer };
    counted::track(object, drop_state::<StateType>);
    object
}

fn object_state<StateType>(object: Id, class: Class) -> Option<&'static StateType> {
    if object == 0 || lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const StateType) };
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { &*pointer })
}

fn drop_state<StateType>(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut StateType;
    let pointer = unsafe { *slot };
    if !pointer.is_null() {
        unsafe {
            *slot = std::ptr::null_mut();
            drop(Box::from_raw(pointer));
        }
    }
}

fn ensure_function_class() -> (Class, usize) {
    *FUNCTION_CLASS.get_or_init(|| define_counted_class("CGFunction"))
}

fn ensure_shading_class() -> (Class, usize) {
    *SHADING_CLASS.get_or_init(|| define_counted_class("CGShading"))
}

fn ensure_layer_class() -> (Class, usize) {
    *LAYER_CLASS.get_or_init(|| define_counted_class("CGLayer"))
}

extern "C" fn function_get_type_id() -> usize {
    ensure_function_class().1
}

extern "C" fn function_create(
    info: usize,
    domain_dimension: usize,
    domain: *const f64,
    range_dimension: usize,
    range: *const f64,
    callbacks: *const FunctionCallbacks,
) -> Id {
    if callbacks.is_null() || domain_dimension == 0 || range_dimension == 0 {
        return 0;
    }
    let table = unsafe { &*callbacks };
    let domain_values = if domain.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(domain, domain_dimension * 2) }.to_vec()
    };
    let range_values = if range.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(range, range_dimension * 2) }.to_vec()
    };
    let (class, _) = ensure_function_class();
    make_counted(
        class,
        FunctionState {
            info,
            domain_dimension,
            domain: domain_values,
            range_dimension,
            range: range_values,
            evaluate: table.evaluate,
            release_info: table.release_info,
        },
    )
}

extern "C" fn function_retain(function: Id) -> Id {
    counted::retain(function)
}

extern "C" fn function_release(function: Id) {
    counted::release(function);
}

extern "C" fn shading_get_type_id() -> usize {
    ensure_shading_class().1
}

fn valid_shading_function(space: Id, function: Id) -> bool {
    let required = color_space_component_count(space);
    if required == 0 {
        return false;
    }
    object_state::<FunctionState>(function, ensure_function_class().0)
        .is_some_and(|state| state.domain_dimension == 1 && state.range_dimension >= required)
}

pub(super) extern "C" fn shading_create_axial(
    space: Id,
    start: Point,
    end: Point,
    function: Id,
    extend_start: bool,
    extend_end: bool,
) -> Id {
    if space == 0 || function == 0 || !valid_shading_function(space, function) {
        return 0;
    }
    counted::retain(function);
    let (class, _) = ensure_shading_class();
    make_counted(
        class,
        ShadingState {
            space,
            function,
            kind: ShadingKind::Axial { start, end },
            extend_start,
            extend_end,
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn shading_create_radial(
    space: Id,
    start: Point,
    start_radius: f64,
    end: Point,
    end_radius: f64,
    function: Id,
    extend_start: bool,
    extend_end: bool,
) -> Id {
    if space == 0 || function == 0 || !valid_shading_function(space, function) {
        return 0;
    }
    counted::retain(function);
    let (class, _) = ensure_shading_class();
    make_counted(
        class,
        ShadingState {
            space,
            function,
            kind: ShadingKind::Radial {
                start,
                start_radius,
                end,
                end_radius,
            },
            extend_start,
            extend_end,
        },
    )
}

extern "C" fn shading_retain(shading: Id) -> Id {
    counted::retain(shading)
}

extern "C" fn shading_release(shading: Id) {
    counted::release(shading);
}

extern "C" fn layer_get_type_id() -> usize {
    ensure_layer_class().1
}

extern "C" fn layer_create_with_context(_context: Id, size: Size, _auxiliary_info: Id) -> Id {
    if size.width <= 0.0 || size.height <= 0.0 || !size.width.is_finite() || !size.height.is_finite() {
        return 0;
    }
    let width = size.width.ceil() as usize;
    let height = size.height.ceil() as usize;
    let space = space_create_rgb();
    let layer_context = bitmap_context_create(
        std::ptr::null_mut(),
        width,
        height,
        LAYER_BITS_PER_COMPONENT,
        width * LAYER_BYTES_PER_PIXEL,
        space,
        PREMULTIPLIED_LAST,
    );
    if layer_context == 0 {
        return 0;
    }
    let (class, _) = ensure_layer_class();
    make_counted(
        class,
        LayerState {
            context: layer_context,
            size,
        },
    )
}

extern "C" fn layer_get_context(layer: Id) -> Id {
    object_state::<LayerState>(layer, ensure_layer_class().0).map_or(0, |state| state.context)
}

extern "C" fn layer_get_size(layer: Id) -> Size {
    object_state::<LayerState>(layer, ensure_layer_class().0).map_or(Size::default(), |state| state.size)
}

extern "C" fn layer_retain(layer: Id) -> Id {
    counted::retain(layer)
}

extern "C" fn layer_release(layer: Id) {
    counted::release(layer);
}

extern "C" fn context_draw_layer_at_point(context: Id, point: Point, layer: Id) {
    let Some(state) = object_state::<LayerState>(layer, ensure_layer_class().0) else {
        return;
    };
    let rect = Rect::new(point.x, point.y, state.size.width, state.size.height);
    context_draw_layer_in_rect(context, rect, layer);
}

extern "C" fn context_draw_layer_in_rect(context: Id, rect: Rect, layer: Id) {
    let Some(state) = object_state::<LayerState>(layer, ensure_layer_class().0) else {
        return;
    };
    let snapshot = bitmap_context_create_image(state.context);
    if snapshot != 0 {
        context_draw_image(context, rect, snapshot);
        counted::release(snapshot);
    }
}
