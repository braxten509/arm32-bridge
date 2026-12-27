//! Metal tensors: their extents, descriptor and storage. Dimension 0 is the one that lies contiguous.
//!
//! Used by `super::register` and `super::fourth`. Uses `super::super::buffers`, `shared`, `core_data`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, extents, the descriptor, making tensors, and reading and writing.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::{alloc_tracked, buffers, define_metal_class, write_error};
use crate::apple::core_data::collections;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "MTLTensorDomain";
/// `MTLTensorErrorInvalidDescriptor`.
const ERROR_DESCRIPTOR: isize = 2;
const MOST_RANK: usize = 16;
const MOST_BYTES: usize = 512 * 1024 * 1024;
/// `MTLDataTypeFloat`, the data type a descriptor starts with.
const FLOAT: isize = 3;

static EXTENTS: Mutex<Option<HashMap<Id, Vec<isize>>>> = Mutex::new(None);

fn extents() -> MutexGuard<'static, Option<HashMap<Id, Vec<isize>>>> {
    EXTENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

const DESCRIPTOR: &[Described] = &[Described {
    name: "MTLTensorDescriptor",
    properties: &[
        ("dimensions", Kind::Strong),
        ("strides", Kind::Strong),
        ("dataType", Kind::Whole(FLOAT)),
        ("usage", Kind::Whole(1)),
        ("resourceOptions", Kind::Whole(0)),
        ("cpuCacheMode", Kind::Whole(0)),
        ("storageMode", Kind::Whole(0)),
        ("hazardTrackingMode", Kind::Whole(0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(DESCRIPTOR);
    let extent = define_metal_class("MTLTensorExtents", "NSObject", &[]);
    methods(
        extent,
        &[
            ("initWithRank:values:", extents_init as usize),
            ("rank", rank as usize),
            ("extentAtDimensionIndex:", extent_at as usize),
        ],
    );
    let tensor = define_metal_class("MTLTensor", "NSObject", &["MTLTensor", "MTLResource"]);
    methods(
        tensor,
        &[
            ("device", device_of as usize),
            ("dimensions", dimensions as usize),
            ("strides", strides as usize),
            ("dataType", data_type as usize),
            ("usage", usage as usize),
            ("buffer", buffer_of as usize),
            ("bufferOffset", buffer_offset as usize),
            ("allocatedSize", allocated_size as usize),
            ("storageMode", storage_mode as usize),
            ("gpuResourceID", resource_id as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
            (
                "replaceSliceOrigin:sliceDimensions:withBytes:strides:",
                replace_slice as usize,
            ),
            ("getBytes:strides:fromSliceOrigin:sliceDimensions:", get_bytes as usize),
        ],
    );
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("newTensorWithDescriptor:error:", new_tensor as usize),
            ("tensorSizeAndAlignWithDescriptor:", tensor_size as usize),
        ],
    );
    methods(
        runtime::class_named("MTLBuffer"),
        &[("newTensorWithDescriptor:offset:error:", new_in_buffer as usize)],
    );
}

// ----- Extents -----

fn keep_extents(object: Id, values: Vec<isize>) {
    extents().get_or_insert_with(HashMap::new).insert(object, values);
    counted::track(object, |dead| {
        if let Some(all) = extents().as_mut() {
            all.remove(&dead);
        }
    });
}

fn values_of(object: Id) -> Vec<isize> {
    extents()
        .as_ref()
        .and_then(|all| all.get(&object))
        .cloned()
        .unwrap_or_default()
}

fn make_extents(values: Vec<isize>) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLTensorExtents"));
    keep_extents(object, values);
    object
}

extern "C" fn extents_init(this: Id, _: Sel, rank: usize, values: *const isize) -> Id {
    let values = if values.is_null() || rank > MOST_RANK {
        Vec::new()
    } else {
        // SAFETY: the game gives `rank` extents.
        unsafe { std::slice::from_raw_parts(values, rank) }.to_vec()
    };
    keep_extents(this, values);
    this
}

extern "C" fn rank(this: Id, _: Sel) -> usize {
    values_of(this).len()
}

extern "C" fn extent_at(this: Id, _: Sel, dimension: usize) -> isize {
    values_of(this).get(dimension).copied().unwrap_or(-1)
}

// ----- Tensors -----

/// Bytes one element of a data type takes.
fn element_bytes(data_type: usize) -> usize {
    match data_type {
        45 | 49 => 1,
        16 | 37 | 41 | 121 => 2,
        _ => 4,
    }
}

/// What a tensor is made of: its extents, the element strides between them, and its byte length.
struct Layout {
    dimensions: Vec<usize>,
    strides: Vec<usize>,
    element: usize,
    bytes: usize,
}

fn layout_of(descriptor: Id) -> Option<Layout> {
    let value = |key: &'static str| properties::property_get(descriptor, key);
    let dimensions: Vec<usize> = values_of(value("dimensions").unwrap_or(0) as Id)
        .into_iter()
        .map(|extent| usize::try_from(extent).ok().filter(|&extent| extent > 0))
        .collect::<Option<_>>()?;
    let element = element_bytes(value("dataType").map_or(FLOAT as usize, |kind| kind as usize));
    let given = values_of(value("strides").unwrap_or(0) as Id);
    let mut strides = Vec::new();
    let mut next = 1usize;
    for (place, &extent) in dimensions.iter().enumerate() {
        let stride = given
            .get(place)
            .and_then(|&stride| usize::try_from(stride).ok())
            .unwrap_or(next);
        strides.push(stride);
        next = stride.checked_mul(extent)?;
    }
    let last = dimensions
        .iter()
        .zip(&strides)
        .map(|(&extent, &stride)| (extent - 1).checked_mul(stride))
        .try_fold(1usize, |total, step| total.checked_add(step?))?;
    let bytes = last.checked_mul(element).filter(|&bytes| bytes <= MOST_BYTES)?;
    (!dimensions.is_empty()).then_some(Layout {
        dimensions,
        strides,
        element,
        bytes,
    })
}

fn make_tensor(device: Id, descriptor: Id, buffer: Id, offset: usize, out_error: *mut Id) -> Id {
    let Some(layout) = layout_of(descriptor) else {
        write_error(
            out_error,
            ERROR_DOMAIN,
            ERROR_DESCRIPTOR,
            "The tensor descriptor is not valid",
        );
        return 0;
    };
    let fits = buffers::buffer_memory(buffer).is_some_and(|(_, length)| offset + layout.bytes <= length);
    if !fits {
        write_error(out_error, ERROR_DOMAIN, ERROR_DESCRIPTOR, "The buffer is too small");
        return 0;
    }
    let tensor = alloc_tracked("MTLTensor");
    properties::property_set_object(tensor, "device", device);
    properties::property_set_object(tensor, "buffer", buffer);
    properties::property_set(tensor, "bufferOffset", offset as u64);
    properties::property_set_object(tensor, "descriptor", descriptor);
    tensor
}

extern "C" fn new_tensor(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    let length = layout_of(descriptor).map_or(0, |layout| layout.bytes);
    let buffer = if length == 0 {
        0
    } else {
        buffers::make_buffer_with_length(this, length, 0)
    };
    let tensor = make_tensor(this, descriptor, buffer, 0, out_error);
    counted::release(buffer);
    tensor
}

extern "C" fn new_in_buffer(this: Id, _: Sel, descriptor: Id, offset: usize, out_error: *mut Id) -> Id {
    let device = runtime::send(this, "device", &[]);
    make_tensor(device, descriptor, this, offset, out_error)
}

extern "C" fn tensor_size(_: Id, _: Sel, descriptor: Id) -> super::super::MetalSizeAndAlign {
    let bytes = layout_of(descriptor).map_or(0, |layout| layout.bytes);
    super::super::MetalSizeAndAlign {
        size: bytes.next_multiple_of(256),
        align: 256,
    }
}

fn property(this: Id, key: &'static str) -> u64 {
    properties::property_get(this, key).unwrap_or(0)
}

fn descriptor_of(this: Id) -> Id {
    property(this, "descriptor") as Id
}

fn tensor_layout(this: Id) -> Option<Layout> {
    layout_of(descriptor_of(this))
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    property(this, "device") as Id
}

extern "C" fn dimensions(this: Id, _: Sel) -> Id {
    let layout = tensor_layout(this);
    let values = layout.map_or_else(Vec::new, |layout| {
        layout.dimensions.iter().map(|&extent| extent as isize).collect()
    });
    counted::autorelease(make_extents(values))
}

extern "C" fn strides(this: Id, _: Sel) -> Id {
    let layout = tensor_layout(this);
    let values = layout.map_or_else(Vec::new, |layout| {
        layout.strides.iter().map(|&stride| stride as isize).collect()
    });
    counted::autorelease(make_extents(values))
}

extern "C" fn data_type(this: Id, _: Sel) -> isize {
    properties::property_get(descriptor_of(this), "dataType").map_or(FLOAT, |kind| kind as isize)
}

extern "C" fn usage(this: Id, _: Sel) -> usize {
    properties::property_get(descriptor_of(this), "usage").unwrap_or(1) as usize
}

extern "C" fn storage_mode(this: Id, _: Sel) -> usize {
    properties::property_get(descriptor_of(this), "storageMode").unwrap_or(0) as usize
}

extern "C" fn buffer_of(this: Id, _: Sel) -> Id {
    property(this, "buffer") as Id
}

extern "C" fn buffer_offset(this: Id, _: Sel) -> usize {
    property(this, "bufferOffset") as usize
}

extern "C" fn allocated_size(this: Id, _: Sel) -> usize {
    tensor_layout(this).map_or(0, |layout| layout.bytes)
}

extern "C" fn resource_id(this: Id, _: Sel) -> u64 {
    this as u64
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    property(this, "label") as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

// ----- Reading and writing slices -----

/// Copies every element of a slice between the tensor and the game's bytes.
fn copy_slice(this: Id, origin: Id, size: Id, outside: *mut u8, outside_strides: Id, into_tensor: bool) {
    let Some(layout) = tensor_layout(this) else { return };
    let (origin, size) = (values_of(origin), values_of(size));
    let rank = layout.dimensions.len();
    if outside.is_null() || origin.len() != rank || size.len() != rank {
        return;
    }
    let inside = |place: usize| {
        origin[place] >= 0 && size[place] >= 0 && (origin[place] + size[place]) as usize <= layout.dimensions[place]
    };
    if !(0..rank).all(inside) {
        collections::raise_named("NSInvalidArgumentException", "slice outside the tensor".to_string());
        return;
    }
    let given = values_of(outside_strides);
    let mut steps = Vec::new();
    let mut next = 1isize;
    for (place, &extent) in size.iter().enumerate() {
        let step = given.get(place).copied().unwrap_or(next);
        steps.push(step);
        next = step * extent;
    }
    let buffer = buffer_of(this, 0);
    let Some((address, _)) = buffers::buffer_memory(buffer) else {
        return;
    };
    let base = address + buffer_offset(this, 0);
    let total: usize = size.iter().map(|&extent| extent as usize).product();
    for element in 0..total {
        let (mut rest, mut tensor_place, mut outside_place) = (element, 0usize, 0isize);
        for place in 0..rank {
            let extent = size[place] as usize;
            let index = rest % extent;
            rest /= extent;
            tensor_place += (origin[place] as usize + index) * layout.strides[place];
            outside_place += index as isize * steps[place];
        }
        let inner = (base + tensor_place * layout.element) as *mut u8;
        // SAFETY: the tensor place lies inside the checked slice; the game's strides cover its own bytes.
        unsafe {
            let outer = outside.offset(outside_place * layout.element as isize);
            let (from, to) = if into_tensor { (outer, inner) } else { (inner, outer) };
            std::ptr::copy_nonoverlapping(from, to, layout.element);
        }
    }
    if into_tensor {
        buffers::sync_buffer_to_gpu(buffer);
    }
}

extern "C-unwind" fn replace_slice(this: Id, _: Sel, origin: Id, size: Id, bytes: *mut u8, given: Id) {
    copy_slice(this, origin, size, bytes, given, true);
}

extern "C-unwind" fn get_bytes(this: Id, _: Sel, bytes: *mut u8, given: Id, origin: Id, size: Id) {
    copy_slice(this, origin, size, bytes, given, false);
}
