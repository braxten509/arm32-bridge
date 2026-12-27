//! CoreML `MLMultiArray` typed tensor buffer, validated subscripting, pixel-buffer backing, and concatenation.
//!
//! Used by `super::values`. Uses `super::ML_ERROR_DOMAIN`, `core_data::collections`,
//! `media::core_video`, `services::extras`, `shared::{counted, object, type_ids}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: `MultiArrayData` and float16 conversion, checked layout/index helpers,
//! `register_multi_array`, `read_multi_array_f32`/`make_multi_array_f32`, and Objective-C handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::ML_ERROR_DOMAIN;
use crate::apple::core_data::collections;
use crate::apple::media::core_video;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

pub(super) use super::multi_array_ops::{
    allocate_zeroed_bytes, checked_required_elements, checked_shape_count, checked_strides, concatenate_records,
    element_size_for, MultiArrayData, DATA_TYPE_FLOAT16, DATA_TYPE_FLOAT32, FEATURE_TYPE_DICTIONARY,
    FEATURE_TYPE_DOUBLE, FEATURE_TYPE_IMAGE, FEATURE_TYPE_INT64, FEATURE_TYPE_INVALID, FEATURE_TYPE_MULTI_ARRAY,
    FEATURE_TYPE_SEQUENCE, FEATURE_TYPE_STRING, MAX_RANK,
};

const FORMAT_ONE_COMPONENT_16_HALF: u32 = u32::from_be_bytes(*b"L00h");
const FORMAT_ONE_COMPONENT_32_FLOAT: u32 = u32::from_be_bytes(*b"L00f");

fn array_store() -> &'static Mutex<HashMap<Id, MultiArrayData>> {
    static STORE: OnceLock<Mutex<HashMap<Id, MultiArrayData>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ns_array_to_nonnegative_usize(array: Id) -> Option<Vec<usize>> {
    let items = collections::array_items(array);
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let signed = if collections::is_number(item) {
            collections::number_as_i64(item)
        } else {
            runtime::send(item, "longLongValue", &[]) as i64
        };
        if signed < 0 {
            return None;
        }
        out.push(usize::try_from(signed).ok()?);
    }
    Some(out)
}

fn usize_to_ns_array(items: &[usize]) -> Id {
    let objects: Vec<Id> = items
        .iter()
        .map(|&entry| counted::autorelease(collections::number_int(entry as i64)))
        .collect();
    counted::autorelease(collections::array_from(&objects))
}

pub(super) fn read_ns_number(number: Id) -> f64 {
    if number == 0 {
        return 0.0;
    }
    collections::number_as_f64(number)
}

fn set_ml_error(error_out: *mut Id, code: isize, message: &str) {
    if !error_out.is_null() {
        let error = counted::autorelease(extras::error(ML_ERROR_DOMAIN, code, message));
        unsafe { *error_out = error };
    }
}

/// Registers `MLMultiArray` and all its initializers, accessors, and concatenation.
pub(super) fn register_multi_array() {
    let class = define_class("MLMultiArray", "NSObject", 8);
    class_methods(
        class,
        &[(
            "multiArrayByConcatenatingMultiArrays:alongAxis:dataType:",
            multi_array_concatenate as usize,
        )],
    );
    methods(
        class,
        &[
            ("initWithShape:dataType:error:", multi_array_init_shape as usize),
            ("initWithShape:dataType:strides:", multi_array_init_strides as usize),
            (
                "initWithDataPointer:shape:dataType:strides:deallocator:error:",
                multi_array_init_pointer as usize,
            ),
            ("initWithPixelBuffer:shape:", multi_array_init_pixel_buffer as usize),
            ("shape", multi_array_shape as usize),
            ("strides", multi_array_strides as usize),
            ("count", multi_array_count as usize),
            ("dataType", multi_array_data_type as usize),
            ("dataPointer", multi_array_data_pointer as usize),
            ("pixelBuffer", multi_array_pixel_buffer as usize),
            ("objectAtIndexedSubscript:", multi_array_get_indexed as usize),
            ("setObject:atIndexedSubscript:", multi_array_set_indexed as usize),
            ("objectForKeyedSubscript:", multi_array_get_keyed as usize),
            ("setObject:forKeyedSubscript:", multi_array_set_keyed as usize),
            ("getBytesWithHandler:", multi_array_get_bytes as usize),
            ("getMutableBytesWithHandler:", multi_array_get_mutable_bytes as usize),
            ("transferToMultiArray:", multi_array_transfer as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

// ----- Public helpers for engine.rs -----

pub(super) fn read_multi_array_f32(multi_array: Id) -> Option<(Vec<usize>, Vec<f32>)> {
    let guard = array_store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let record = guard.get(&multi_array)?;
    Some((record.shape.clone(), record.to_f32_vec()))
}

pub(super) fn make_multi_array_f32(shape: &[usize], values: &[f32]) -> Id {
    let Some(strides) = checked_strides(shape) else {
        return 0;
    };
    let instance = runtime::alloc_instance(runtime::class_named("MLMultiArray"));
    let mut bytes = Vec::with_capacity(values.len().saturating_mul(4));
    for &number in values {
        bytes.extend_from_slice(&number.to_le_bytes());
    }
    let byte_capacity = bytes.len();
    store_multi_array(
        instance,
        MultiArrayData {
            shape: shape.to_vec(),
            strides,
            data_type: DATA_TYPE_FLOAT32,
            bytes,
            external_pointer: std::ptr::null_mut(),
            byte_capacity,
            deallocator: 0,
            pixel_buffer: 0,
        },
    );
    counted::autorelease(instance)
}

// ----- MLMultiArray handlers -----

fn store_multi_array(this: Id, record: MultiArrayData) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, free_multi_array);
    }
    array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, record);
    this
}

fn free_multi_array(gone: Id) {
    let removed = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&gone);
    let Some(record) = removed else { return };
    if record.deallocator != 0 {
        let invoke = unsafe { (*(record.deallocator as *const BlockHeader)).invoke };
        if invoke != 0 {
            let block: extern "C" fn(usize, *mut u8) = unsafe { std::mem::transmute(invoke) };
            block(record.deallocator, record.external_pointer);
        }
        block_release(record.deallocator as *mut BlockHeader);
    }
    if record.pixel_buffer != 0 {
        counted::release(record.pixel_buffer);
    }
}

extern "C" fn multi_array_init_shape(this: Id, _: Sel, shape_array: Id, data_type: isize, error_out: *mut Id) -> Id {
    let Some(element_bytes) = element_size_for(data_type) else {
        set_ml_error(error_out, 0, "Unsupported MLMultiArray dataType");
        counted::release(this);
        return 0;
    };
    let Some(shape) = ns_array_to_nonnegative_usize(shape_array) else {
        set_ml_error(error_out, 0, "MLMultiArray shape contains negative dimension");
        counted::release(this);
        return 0;
    };
    let Some(count) = checked_shape_count(&shape) else {
        set_ml_error(error_out, 0, "MLMultiArray shape is empty or overflows");
        counted::release(this);
        return 0;
    };
    let Some(strides) = checked_strides(&shape) else {
        set_ml_error(error_out, 0, "MLMultiArray strides overflow");
        counted::release(this);
        return 0;
    };
    let Some(bytes) = allocate_zeroed_bytes(count, element_bytes) else {
        set_ml_error(error_out, 0, "MLMultiArray allocation exceeds limit");
        counted::release(this);
        return 0;
    };
    let byte_capacity = bytes.len();
    store_multi_array(
        this,
        MultiArrayData {
            shape,
            strides,
            data_type,
            bytes,
            external_pointer: std::ptr::null_mut(),
            byte_capacity,
            deallocator: 0,
            pixel_buffer: 0,
        },
    )
}

extern "C" fn multi_array_init_strides(this: Id, _: Sel, shape_array: Id, data_type: isize, strides_array: Id) -> Id {
    let Some(element_bytes) = element_size_for(data_type) else {
        counted::release(this);
        return 0;
    };
    let (Some(shape), Some(strides)) = (
        ns_array_to_nonnegative_usize(shape_array),
        ns_array_to_nonnegative_usize(strides_array),
    ) else {
        counted::release(this);
        return 0;
    };
    let Some(required) = checked_required_elements(&shape, &strides) else {
        counted::release(this);
        return 0;
    };
    let Some(bytes) = allocate_zeroed_bytes(required, element_bytes) else {
        counted::release(this);
        return 0;
    };
    let byte_capacity = bytes.len();
    store_multi_array(
        this,
        MultiArrayData {
            shape,
            strides,
            data_type,
            bytes,
            external_pointer: std::ptr::null_mut(),
            byte_capacity,
            deallocator: 0,
            pixel_buffer: 0,
        },
    )
}

extern "C" fn multi_array_init_pointer(
    this: Id,
    _: Sel,
    pointer: *mut u8,
    shape_array: Id,
    data_type: isize,
    strides_array: Id,
    deallocator: usize,
    error_out: *mut Id,
) -> Id {
    let Some(element_bytes) = element_size_for(data_type) else {
        set_ml_error(error_out, 0, "Unsupported MLMultiArray dataType");
        counted::release(this);
        return 0;
    };
    if pointer.is_null() {
        set_ml_error(error_out, 0, "MLMultiArray dataPointer cannot be null");
        counted::release(this);
        return 0;
    }
    let (Some(shape), Some(strides)) = (
        ns_array_to_nonnegative_usize(shape_array),
        ns_array_to_nonnegative_usize(strides_array),
    ) else {
        set_ml_error(error_out, 0, "MLMultiArray shape or strides invalid");
        counted::release(this);
        return 0;
    };
    let Some(required) = checked_required_elements(&shape, &strides) else {
        set_ml_error(error_out, 0, "MLMultiArray shape and strides mismatch or overflow");
        counted::release(this);
        return 0;
    };
    let Some(byte_capacity) = required.checked_mul(element_bytes) else {
        set_ml_error(error_out, 0, "MLMultiArray byte capacity overflow");
        counted::release(this);
        return 0;
    };
    let copied_deallocator = if deallocator != 0 {
        block_copy(deallocator as *mut BlockHeader) as usize
    } else {
        0
    };
    store_multi_array(
        this,
        MultiArrayData {
            shape,
            strides,
            data_type,
            bytes: Vec::new(),
            external_pointer: pointer,
            byte_capacity,
            deallocator: copied_deallocator,
            pixel_buffer: 0,
        },
    )
}

extern "C" fn multi_array_init_pixel_buffer(this: Id, _: Sel, pixel_buffer: Id, shape_array: Id) -> Id {
    let Some(shape) = ns_array_to_nonnegative_usize(shape_array) else {
        counted::release(this);
        return 0;
    };
    if shape.len() < 2 || shape.len() > MAX_RANK || shape.contains(&0) {
        counted::release(this);
        return 0;
    }
    let Some(buffer_arc) = core_video::buffer_of(pixel_buffer) else {
        counted::release(this);
        return 0;
    };
    let (data_type, element_bytes, base_pointer, byte_capacity, row_elements, expected_rows, width) = {
        let locked = buffer_arc.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (data_type, element_bytes) = match locked.format {
            FORMAT_ONE_COMPONENT_16_HALF => (DATA_TYPE_FLOAT16, 2usize),
            FORMAT_ONE_COMPONENT_32_FLOAT => (DATA_TYPE_FLOAT32, 4usize),
            _ => {
                counted::release(this);
                return 0;
            }
        };
        let Some(&plane) = locked.planes.first() else {
            counted::release(this);
            return 0;
        };
        if plane.stride % element_bytes != 0 || plane.stride < locked.width.saturating_mul(element_bytes) {
            counted::release(this);
            return 0;
        }
        let Some(plane_bytes) = plane.stride.checked_mul(locked.height) else {
            counted::release(this);
            return 0;
        };
        let Some(plane_end) = plane.offset.checked_add(plane_bytes) else {
            counted::release(this);
            return 0;
        };
        if plane_end > locked.bytes().len() {
            counted::release(this);
            return 0;
        }
        let pointer = unsafe { locked.base().add(plane.offset) };
        (
            data_type,
            element_bytes,
            pointer,
            plane_bytes,
            plane.stride / element_bytes,
            locked.height,
            locked.width,
        )
    };
    let last_dim = shape[shape.len() - 1];
    let Some(leading_rows) = shape[..shape.len() - 1]
        .iter()
        .try_fold(1usize, |acc, &dimension| acc.checked_mul(dimension))
    else {
        counted::release(this);
        return 0;
    };
    if last_dim != width || leading_rows != expected_rows {
        counted::release(this);
        return 0;
    }
    let mut strides = vec![1usize; shape.len()];
    strides[shape.len() - 1] = 1;
    strides[shape.len() - 2] = row_elements;
    for index in (0..shape.len() - 2).rev() {
        let Some(next) = strides[index + 1].checked_mul(shape[index + 1]) else {
            counted::release(this);
            return 0;
        };
        strides[index] = next;
    }
    let _ = element_bytes;
    store_multi_array(
        this,
        MultiArrayData {
            shape,
            strides,
            data_type,
            bytes: Vec::new(),
            external_pointer: base_pointer,
            byte_capacity,
            deallocator: 0,
            pixel_buffer: counted::retain(pixel_buffer),
        },
    )
}

extern "C" fn multi_array_shape(this: Id, _: Sel) -> Id {
    let shape = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.shape.clone())
        .unwrap_or_default();
    usize_to_ns_array(&shape)
}

extern "C" fn multi_array_strides(this: Id, _: Sel) -> Id {
    let strides = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.strides.clone())
        .unwrap_or_default();
    usize_to_ns_array(&strides)
}

extern "C" fn multi_array_count(this: Id, _: Sel) -> isize {
    array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.count() as isize)
}

extern "C" fn multi_array_data_type(this: Id, _: Sel) -> isize {
    array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(DATA_TYPE_FLOAT32, |record| record.data_type)
}

extern "C" fn multi_array_data_pointer(this: Id, _: Sel) -> *mut u8 {
    array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .map_or(std::ptr::null_mut(), |record| record.pointer())
}

extern "C" fn multi_array_pixel_buffer(this: Id, _: Sel) -> Id {
    array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.pixel_buffer)
}

extern "C" fn multi_array_get_indexed(this: Id, _: Sel, index: isize) -> Id {
    if index < 0 {
        return counted::autorelease(collections::number_float(0.0));
    }
    let value = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| record.read_linear_f64(index as usize))
        .unwrap_or(0.0);
    counted::autorelease(collections::number_float(value))
}

extern "C" fn multi_array_set_indexed(this: Id, _: Sel, value: Id, index: isize) {
    if index < 0 {
        return;
    }
    let number = read_ns_number(value);
    if let Some(record) = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.write_linear_f64(index as usize, number);
    }
}

extern "C" fn multi_array_get_keyed(this: Id, _: Sel, key: Id) -> Id {
    let Some(coords) = ns_array_to_nonnegative_usize(key) else {
        return counted::autorelease(collections::number_float(0.0));
    };
    let value = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| {
            let offset = record.strided_offset_for_coords(&coords)?;
            record.read_at_element(offset)
        })
        .unwrap_or(0.0);
    counted::autorelease(collections::number_float(value))
}

extern "C" fn multi_array_set_keyed(this: Id, _: Sel, value: Id, key: Id) {
    let Some(coords) = ns_array_to_nonnegative_usize(key) else {
        return;
    };
    let number = read_ns_number(value);
    if let Some(record) = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        if let Some(offset) = record.strided_offset_for_coords(&coords) {
            record.write_at_element(offset, number);
        }
    }
}

extern "C" fn multi_array_get_bytes(this: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let (pointer, size) = {
        let mut guard = array_store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = guard.get_mut(&this) else {
            return;
        };
        (record.pointer() as *const u8, record.byte_len())
    };
    let block: extern "C" fn(usize, *const u8, isize) = unsafe { std::mem::transmute(invoke) };
    block(handler, pointer, size as isize);
}

extern "C" fn multi_array_get_mutable_bytes(this: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let (pointer, size, strides) = {
        let mut guard = array_store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = guard.get_mut(&this) else {
            return;
        };
        (record.pointer(), record.byte_len(), usize_to_ns_array(&record.strides))
    };
    let block: extern "C" fn(usize, *mut u8, isize, Id) = unsafe { std::mem::transmute(invoke) };
    block(handler, pointer, size as isize, strides);
}

extern "C" fn multi_array_transfer(this: Id, _: Sel, target: Id) {
    let values = read_multi_array_f32(this).map(|(_, list)| list).unwrap_or_default();
    if let Some(destination) = array_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&target)
    {
        let limit = destination.count().min(values.len());
        for (i, &val) in values.iter().take(limit).enumerate() {
            destination.write_linear_f64(i, val as f64);
        }
    }
}

extern "C" fn multi_array_concatenate(_: Class, _: Sel, arrays: Id, axis: isize, data_type: isize) -> Id {
    let items = collections::array_items(arrays);
    if items.is_empty() {
        return 0;
    }
    let mut sources: Vec<(Vec<usize>, Vec<f32>)> = Vec::with_capacity(items.len());
    for item in items {
        let Some(loaded) = read_multi_array_f32(item) else {
            return 0;
        };
        sources.push(loaded);
    }
    let Some(record) = concatenate_records(&sources, axis, data_type) else {
        return 0;
    };
    let instance = runtime::alloc_instance(runtime::class_named("MLMultiArray"));
    counted::autorelease(store_multi_array(instance, record))
}
