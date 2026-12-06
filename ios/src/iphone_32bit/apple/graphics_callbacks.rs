//! Core Graphics 32-bit callback bridges (`CGBitmapContextCreateWithData`, `CGFunction`, `CGPattern`, `CGPathApply`).
//!
//! Used by `apple::register`. Translates guest ARMv7 callback tables and invokes guest callbacks
//! safely under `runtime::hold_gil()` with 32-bit `CGFloat`/`CGPoint` layout conversion.
//!
//! Uses `crate::apple::graphics::geometry`, `arm32_bridge::engine::runtime`, and
//! `super::{host_fn, object_to_guest, object_to_host, GuestStruct}`.
//!
//! Main parts, in order: guest layout constants, host C callback structs and trampoline tables,
//! public `register`, and private callback trampoline functions.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::graphics::geometry::{Point, Rect, Transform};

use super::{host_fn, object_to_guest, object_to_host, GuestStruct};

const GUEST_WORD_STRIDE: u32 = 4;
const GUEST_PATH_ELEMENT_BYTES: u32 = 8;
const GUEST_POINT_BYTES: u32 = 8;
const ELEMENT_ADD_QUAD_CURVE_TO: i32 = 2;
const ELEMENT_ADD_CURVE_TO: i32 = 3;
const ELEMENT_CLOSE_SUBPATH: i32 = 4;
const MAX_PATH_ELEMENT_POINTS: u32 = 3;
const MAX_FUNCTION_DIMENSION: usize = 64;

#[repr(C)]
struct HostFunctionCallbacks {
    version: u32,
    evaluate: Option<extern "C" fn(usize, *const f64, *mut f64)>,
    release_info: Option<extern "C" fn(usize)>,
}

#[repr(C)]
struct HostPatternCallbacks {
    version: u32,
    draw_pattern: Option<extern "C" fn(usize, usize)>,
    release_info: Option<extern "C" fn(usize)>,
}

#[repr(C)]
struct HostPathElement {
    element_type: i32,
    points: *mut Point,
}

#[derive(Clone, Copy)]
struct BitmapReleaseEntry {
    callback: u32,
    guest_info: u32,
    guest_data: u32,
}

#[derive(Clone, Copy)]
struct FunctionEntry {
    guest_info: u32,
    domain_dimension: usize,
    range_dimension: usize,
    evaluate: u32,
    release_info: u32,
}

#[derive(Clone, Copy)]
struct PatternEntry {
    guest_info: u32,
    draw_pattern: u32,
    release_info: u32,
}

#[derive(Clone, Copy)]
struct PathApplyEntry {
    callback: u32,
    guest_info: u32,
}

static NEXT_CALLBACK_KEY: AtomicUsize = AtomicUsize::new(1);
static BITMAP_RELEASES: Mutex<Option<HashMap<usize, BitmapReleaseEntry>>> = Mutex::new(None);
static FUNCTIONS: Mutex<Option<HashMap<usize, FunctionEntry>>> = Mutex::new(None);
static PATTERNS: Mutex<Option<HashMap<usize, PatternEntry>>> = Mutex::new(None);
static PATH_APPLIERS: Mutex<Option<HashMap<usize, PathApplyEntry>>> = Mutex::new(None);

/// Registers the 4 bitmap-release, function, pattern, and path-apply 32-bit CoreGraphics bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "CGBitmapContextCreateWithData",
        handler!(|uc, args| {
            let (data, width, height, bits_per_component, bytes_per_row, space, info, release_callback, release_info) = (
                args.u32(),
                args.u32() as usize,
                args.u32() as usize,
                args.u32() as usize,
                args.u32() as usize,
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            type CreateFn = unsafe extern "C" fn(
                *mut u8,
                usize,
                usize,
                usize,
                usize,
                usize,
                u32,
                Option<extern "C" fn(usize, *mut u8)>,
                usize,
            ) -> usize;
            let Some(create) = host_fn!("CGBitmapContextCreateWithData": CreateFn) else {
                return super::no_host_function(uc, "CGBitmapContextCreateWithData");
            };
            let host_data = if data != 0 {
                mem().host(data)
            } else {
                std::ptr::null_mut()
            };
            let (host_callback, host_info) = if release_callback != 0 {
                let key = NEXT_CALLBACK_KEY.fetch_add(1, Ordering::Relaxed);
                BITMAP_RELEASES
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(
                        key,
                        BitmapReleaseEntry {
                            callback: release_callback,
                            guest_info: release_info,
                            guest_data: data,
                        },
                    );
                (Some(bitmap_release_trampoline as extern "C" fn(usize, *mut u8)), key)
            } else {
                (None, release_info as usize)
            };
            let context = unsafe {
                create(
                    host_data,
                    width,
                    height,
                    bits_per_component,
                    bytes_per_row,
                    space,
                    info,
                    host_callback,
                    host_info,
                )
            };
            if context == 0 && release_callback != 0 {
                BITMAP_RELEASES
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&host_info));
            }
            Ret::U32(object_to_guest(context))
        }),
    );

    function(
        "CGFunctionCreate",
        handler!(|uc, args| {
            let (guest_info, domain_dim, domain_addr, range_dim, range_addr, callbacks_addr) = (
                args.u32(),
                args.u32() as usize,
                args.u32(),
                args.u32() as usize,
                args.u32(),
                args.u32(),
            );
            type CreateFn = unsafe extern "C" fn(
                usize,
                usize,
                *const f64,
                usize,
                *const f64,
                *const HostFunctionCallbacks,
            ) -> usize;
            let Some(create) = host_fn!("CGFunctionCreate": CreateFn) else {
                return super::no_host_function(uc, "CGFunctionCreate");
            };
            if callbacks_addr == 0
                || domain_dim == 0
                || range_dim == 0
                || domain_dim > MAX_FUNCTION_DIMENSION
                || range_dim > MAX_FUNCTION_DIMENSION
            {
                return Ret::U32(0);
            }
            let version = mem().read_u32(callbacks_addr);
            let evaluate = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE);
            let release_info = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE * 2);
            let domain = read_guest_floats(domain_addr, domain_dim * 2);
            let range = read_guest_floats(range_addr, range_dim * 2);
            let key = NEXT_CALLBACK_KEY.fetch_add(1, Ordering::Relaxed);
            FUNCTIONS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    FunctionEntry {
                        guest_info,
                        domain_dimension: domain_dim,
                        range_dimension: range_dim,
                        evaluate,
                        release_info,
                    },
                );
            let host_callbacks = HostFunctionCallbacks {
                version,
                evaluate: (evaluate != 0)
                    .then_some(function_evaluate_trampoline as extern "C" fn(usize, *const f64, *mut f64)),
                release_info: Some(function_release_trampoline),
            };
            let result = unsafe {
                create(
                    key,
                    domain_dim,
                    domain.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    range_dim,
                    range.as_ref().map_or(std::ptr::null(), |values| values.as_ptr()),
                    &host_callbacks,
                )
            };
            if result == 0 {
                FUNCTIONS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
            }
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CGPatternCreate",
        handler!(|uc, args| {
            let guest_info = args.u32();
            let bounds = Rect::read_args(args);
            let matrix = Transform::read_args(args);
            let (x_step, y_step, tiling, is_colored, callbacks_addr) = (
                f64::from(args.f32()),
                f64::from(args.f32()),
                args.i32(),
                args.u32() & 0xFF != 0,
                args.u32(),
            );
            type CreateFn =
                unsafe extern "C" fn(usize, Rect, Transform, f64, f64, i32, bool, *const HostPatternCallbacks) -> usize;
            let Some(create) = host_fn!("CGPatternCreate": CreateFn) else {
                return super::no_host_function(uc, "CGPatternCreate");
            };
            if callbacks_addr == 0 {
                return Ret::U32(0);
            }
            let version = mem().read_u32(callbacks_addr);
            let draw_pattern = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE);
            let release_info = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE * 2);
            let key = NEXT_CALLBACK_KEY.fetch_add(1, Ordering::Relaxed);
            PATTERNS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    PatternEntry {
                        guest_info,
                        draw_pattern,
                        release_info,
                    },
                );
            let host_callbacks = HostPatternCallbacks {
                version,
                draw_pattern: (draw_pattern != 0).then_some(pattern_draw_trampoline as extern "C" fn(usize, usize)),
                release_info: Some(pattern_release_trampoline),
            };
            let result = unsafe { create(key, bounds, matrix, x_step, y_step, tiling, is_colored, &host_callbacks) };
            if result == 0 {
                PATTERNS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
            }
            Ret::U32(object_to_guest(result))
        }),
    );

    function(
        "CGPathApply",
        handler!(|uc, args| {
            let (path, guest_info, callback) = (object_to_host(args.u32()), args.u32(), args.u32());
            type ApplyFn = unsafe extern "C" fn(usize, usize, Option<extern "C" fn(usize, *const HostPathElement)>);
            let Some(apply_function) = host_fn!("CGPathApply": ApplyFn) else {
                return super::no_host_function(uc, "CGPathApply");
            };
            if callback == 0 {
                return Ret::Void;
            }
            let key = NEXT_CALLBACK_KEY.fetch_add(1, Ordering::Relaxed);
            PATH_APPLIERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(key, PathApplyEntry { callback, guest_info });
            unsafe { apply_function(path, key, Some(path_apply_trampoline)) };
            PATH_APPLIERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&key));
            Ret::Void
        }),
    );
}

fn read_guest_floats(address: u32, count: usize) -> Option<Vec<f64>> {
    if address == 0 || count == 0 {
        return None;
    }
    Some(
        (0..count)
            .map(|i| f64::from(f32::from_bits(mem().read_u32(address + i as u32 * GUEST_WORD_STRIDE))))
            .collect(),
    )
}

extern "C" fn bitmap_release_trampoline(key: usize, _data: *mut u8) {
    let entry = BITMAP_RELEASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(state) = entry else { return };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let _ = super::super::call(uc, state.callback, &[state.guest_info, state.guest_data]);
}

extern "C" fn function_evaluate_trampoline(key: usize, input: *const f64, output: *mut f64) {
    let entry = FUNCTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else { return };
    let _gil = runtime::hold_gil();
    let total_words = (state.domain_dimension + state.range_dimension) as u32;
    let scratch = runtime::heap().malloc(total_words * GUEST_WORD_STRIDE);
    if scratch == 0 {
        return;
    }
    let out_addr = scratch + state.domain_dimension as u32 * GUEST_WORD_STRIDE;
    for i in 0..state.domain_dimension {
        let value = unsafe { *input.add(i) } as f32;
        mem().write_u32(scratch + i as u32 * GUEST_WORD_STRIDE, value.to_bits());
    }
    let uc = runtime::engine();
    let _ = super::super::call(uc, state.evaluate, &[state.guest_info, scratch, out_addr]);
    for i in 0..state.range_dimension {
        let bits = mem().read_u32(out_addr + i as u32 * GUEST_WORD_STRIDE);
        unsafe { *output.add(i) = f64::from(f32::from_bits(bits)) };
    }
    runtime::heap().free(scratch);
}

extern "C" fn function_release_trampoline(key: usize) {
    let entry = FUNCTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(state) = entry else { return };
    if state.release_info != 0 {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        let _ = super::super::call(uc, state.release_info, &[state.guest_info]);
    }
}

extern "C" fn pattern_draw_trampoline(key: usize, context: usize) {
    let entry = PATTERNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else { return };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let _ = super::super::call(uc, state.draw_pattern, &[state.guest_info, object_to_guest(context)]);
}

extern "C" fn pattern_release_trampoline(key: usize) {
    let entry = PATTERNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(state) = entry else { return };
    if state.release_info != 0 {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        let _ = super::super::call(uc, state.release_info, &[state.guest_info]);
    }
}

extern "C" fn path_apply_trampoline(key: usize, element: *const HostPathElement) {
    if element.is_null() {
        return;
    }
    let entry = PATH_APPLIERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else { return };
    let host_element = unsafe { &*element };
    let _gil = runtime::hold_gil();
    let block = runtime::heap().malloc(GUEST_PATH_ELEMENT_BYTES + MAX_PATH_ELEMENT_POINTS * GUEST_POINT_BYTES);
    if block == 0 {
        return;
    }
    let point_count = match host_element.element_type {
        ELEMENT_CLOSE_SUBPATH => 0,
        ELEMENT_ADD_QUAD_CURVE_TO => 2,
        ELEMENT_ADD_CURVE_TO => 3,
        _ => 1,
    };
    let point_addr = if point_count == 0 || host_element.points.is_null() {
        0
    } else {
        let addr = block + GUEST_PATH_ELEMENT_BYTES;
        for index in 0..point_count {
            unsafe { *host_element.points.add(index) }.write_guest(addr + index as u32 * GUEST_POINT_BYTES);
        }
        addr
    };
    mem().write_u32(block, host_element.element_type as u32);
    mem().write_u32(block + GUEST_WORD_STRIDE, point_addr);
    let uc = runtime::engine();
    let _ = super::super::call(uc, state.callback, &[state.guest_info, block]);
    runtime::heap().free(block);
}
