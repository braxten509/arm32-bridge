//! Rasterization rate maps. This chip draws every pixel at the full rate, so a map changes no coordinate.
//!
//! Used by `super::register`. Uses `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the rate storage of a layer, the layer, the descriptor and the map.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::descriptor_parts::{array_set_object_at_indexed_subscript, ensure_child_array};
use super::super::{alloc_tracked, define_metal_class, MetalSize, MetalSizeAndAlign};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const MOST_LAYERS: usize = 16;
/// The tile the physical size is rounded to.
const GRANULARITY: usize = 32;
const PARAMETER_BYTES: usize = 256;

/// `MTLCoordinate2D`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Coordinate {
    across: f32,
    down: f32,
}

/// A layer's rates across and down.
struct Rates {
    horizontal: Box<[f32]>,
    vertical: Box<[f32]>,
    most: MetalSize,
}

static LAYERS: Mutex<Option<HashMap<Id, Rates>>> = Mutex::new(None);

fn layers() -> MutexGuard<'static, Option<HashMap<Id, Rates>>> {
    LAYERS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register() {
    let layer = define_metal_class("MTLRasterizationRateLayerDescriptor", "NSObject", &[]);
    methods(
        layer,
        &[
            ("initWithSampleCount:", layer_init as usize),
            ("initWithSampleCount:horizontal:vertical:", layer_init_rates as usize),
            ("sampleCount", layer_count as usize),
            ("setSampleCount:", set_layer_count as usize),
            ("maxSampleCount", layer_most as usize),
            ("horizontalSampleStorage", horizontal_storage as usize),
            ("verticalSampleStorage", vertical_storage as usize),
            ("horizontal", horizontal as usize),
            ("vertical", vertical as usize),
        ],
    );
    let samples = define_metal_class("MTLRasterizationRateSampleArray", "NSObject", &[]);
    methods(
        samples,
        &[
            ("objectAtIndexedSubscript:", sample_at as usize),
            ("setObject:atIndexedSubscript:", set_sample as usize),
        ],
    );
    let list = define_metal_class("MTLRasterizationRateLayerArray", "NSObject", &[]);
    methods(
        list,
        &[
            ("objectAtIndexedSubscript:", layer_at_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );
    let descriptor = define_metal_class("MTLRasterizationRateMapDescriptor", "NSObject", &[]);
    class_methods(
        descriptor,
        &[
            ("rasterizationRateMapDescriptorWithScreenSize:", with_screen as usize),
            (
                "rasterizationRateMapDescriptorWithScreenSize:layer:",
                with_screen_layer as usize,
            ),
            (
                "rasterizationRateMapDescriptorWithScreenSize:layerCount:layers:",
                with_screen_layers as usize,
            ),
        ],
    );
    methods(
        descriptor,
        &[
            ("screenSize", screen_size as usize),
            ("setScreenSize:", set_screen_size as usize),
            ("layers", descriptor_layers as usize),
            ("layerAtIndex:", layer_at as usize),
            ("setLayer:atIndex:", set_layer as usize),
            ("layerCount", descriptor_layer_count as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
        ],
    );
    let map = define_metal_class("MTLRasterizationRateMap", "NSObject", &["MTLRasterizationRateMap"]);
    methods(
        map,
        &[
            ("device", device_of as usize),
            ("label", label_of as usize),
            ("screenSize", screen_size as usize),
            ("layerCount", map_layer_count as usize),
            ("physicalGranularity", granularity as usize),
            ("parameterBufferSizeAndAlign", parameter_size as usize),
            ("copyParameterDataToBuffer:offset:", copy_parameters as usize),
            ("physicalSizeForLayer:", physical_size as usize),
            ("mapScreenToPhysicalCoordinates:forLayer:", same_coordinate as usize),
            ("mapPhysicalToScreenCoordinates:forLayer:", same_coordinate as usize),
        ],
    );
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("supportsRasterizationRateMapWithLayerCount:", supports_layers as usize),
            ("newRasterizationRateMapWithDescriptor:", new_map as usize),
        ],
    );
}

// ----- Layers -----

fn make_rates(layer: Id, most: MetalSize, horizontal: &[f32], vertical: &[f32]) {
    let fill = |given: &[f32], count: usize| {
        let mut rates = vec![1.0f32; count];
        let known = given.len().min(count);
        rates[..known].copy_from_slice(&given[..known]);
        rates.into_boxed_slice()
    };
    layers().get_or_insert_with(HashMap::new).insert(
        layer,
        Rates {
            horizontal: fill(horizontal, most.width.min(4096)),
            vertical: fill(vertical, most.height.min(4096)),
            most,
        },
    );
    counted::track(layer, |dead| {
        if let Some(all) = layers().as_mut() {
            all.remove(&dead);
        }
    });
}

extern "C" fn layer_init(this: Id, _: Sel, most: MetalSize) -> Id {
    make_rates(this, most, &[], &[]);
    properties::property_set(this, "width", most.width as u64);
    properties::property_set(this, "height", most.height as u64);
    this
}

extern "C" fn layer_init_rates(this: Id, selector: Sel, most: MetalSize, across: *const f32, down: *const f32) -> Id {
    let read = |pointer: *const f32, count: usize| {
        if pointer.is_null() {
            return Vec::new();
        }
        // SAFETY: the game gives as many rates as the sample count says.
        unsafe { std::slice::from_raw_parts(pointer, count) }.to_vec()
    };
    let (across, down) = (read(across, most.width), read(down, most.height));
    let made = layer_init(this, selector, most);
    if let Some(rates) = layers().as_mut().and_then(|all| all.get_mut(&this)) {
        rates
            .horizontal
            .iter_mut()
            .zip(across)
            .for_each(|(place, rate)| *place = rate);
        rates
            .vertical
            .iter_mut()
            .zip(down)
            .for_each(|(place, rate)| *place = rate);
    }
    made
}

extern "C" fn layer_count(this: Id, _: Sel) -> MetalSize {
    MetalSize {
        width: properties::property_get(this, "width").unwrap_or(0) as usize,
        height: properties::property_get(this, "height").unwrap_or(0) as usize,
        depth: 0,
    }
}

extern "C" fn set_layer_count(this: Id, _: Sel, count: MetalSize) {
    properties::property_set(this, "width", count.width as u64);
    properties::property_set(this, "height", count.height as u64);
}

extern "C" fn layer_most(this: Id, _: Sel) -> MetalSize {
    layers()
        .as_ref()
        .and_then(|all| all.get(&this))
        .map_or_else(MetalSize::default, |rates| rates.most)
}

extern "C" fn horizontal_storage(this: Id, _: Sel) -> *mut f32 {
    let mut all = layers();
    let rates = all.as_mut().and_then(|all| all.get_mut(&this));
    rates.map_or(std::ptr::null_mut(), |rates| rates.horizontal.as_mut_ptr())
}

extern "C" fn vertical_storage(this: Id, _: Sel) -> *mut f32 {
    let mut all = layers();
    let rates = all.as_mut().and_then(|all| all.get_mut(&this));
    rates.map_or(std::ptr::null_mut(), |rates| rates.vertical.as_mut_ptr())
}

fn sample_array(layer: Id, down: bool) -> Id {
    let array = alloc_tracked("MTLRasterizationRateSampleArray");
    properties::property_set_object(array, "layer", layer);
    properties::property_set(array, "down", u64::from(down));
    counted::autorelease(array)
}

extern "C" fn horizontal(this: Id, _: Sel) -> Id {
    sample_array(this, false)
}

extern "C" fn vertical(this: Id, _: Sel) -> Id {
    sample_array(this, true)
}

fn with_sample<T>(array: Id, index: usize, work: impl FnOnce(&mut f32) -> T) -> Option<T> {
    let layer = properties::property_get(array, "layer").unwrap_or(0) as Id;
    let down = properties::property_get(array, "down") == Some(1);
    let mut all = layers();
    let rates = all.as_mut()?.get_mut(&layer)?;
    let list = if down {
        &mut rates.vertical
    } else {
        &mut rates.horizontal
    };
    list.get_mut(index).map(work)
}

extern "C" fn sample_at(this: Id, _: Sel, index: usize) -> Id {
    let rate = with_sample(this, index, |rate| *rate).unwrap_or(0.0);
    counted::autorelease(collections::number_float(f64::from(rate)))
}

extern "C" fn set_sample(this: Id, _: Sel, number: Id, index: usize) {
    let rate = if number == 0 {
        1.0
    } else {
        collections::number_as_f64(number) as f32
    };
    with_sample(this, index, |place| *place = rate);
}

// ----- Descriptors -----

extern "C" fn with_screen(class: Class, _: Sel, size: MetalSize) -> Id {
    let descriptor = runtime::alloc_instance(class);
    counted::track(descriptor, |_| {});
    set_screen_size(descriptor, 0, size);
    counted::autorelease(descriptor)
}

extern "C" fn with_screen_layer(class: Class, selector: Sel, size: MetalSize, layer: Id) -> Id {
    let descriptor = with_screen(class, selector, size);
    set_layer(descriptor, 0, layer, 0);
    descriptor
}

extern "C" fn with_screen_layers(class: Class, selector: Sel, size: MetalSize, count: usize, list: *const Id) -> Id {
    let descriptor = with_screen(class, selector, size);
    for (place, layer) in super::residency::listed(list, count.min(MOST_LAYERS))
        .into_iter()
        .enumerate()
    {
        set_layer(descriptor, 0, layer, place);
    }
    descriptor
}

extern "C" fn screen_size(this: Id, _: Sel) -> MetalSize {
    layer_count(this, 0)
}

extern "C" fn set_screen_size(this: Id, _: Sel, size: MetalSize) {
    set_layer_count(this, 0, size);
}

fn layer_list(this: Id) -> Id {
    ensure_child_array(
        this,
        "layers",
        "MTLRasterizationRateLayerArray",
        "MTLRasterizationRateLayerDescriptor",
        MOST_LAYERS,
    )
}

extern "C" fn descriptor_layers(this: Id, _: Sel) -> Id {
    layer_list(this)
}

extern "C" fn layer_at_subscript(this: Id, _: Sel, index: usize) -> Id {
    super::super::descriptor_parts::array_slot_existing(this, index)
}

extern "C" fn layer_at(this: Id, _: Sel, index: usize) -> Id {
    layer_at_subscript(layer_list(this), 0, index)
}

/// Puts the game's layer itself, not a copy, at a place of the list.
extern "C" fn set_layer(this: Id, _: Sel, layer: Id, index: usize) {
    let list = layer_list(this);
    array_set_object_at_indexed_subscript(list, 0, layer, index);
}

extern "C" fn descriptor_layer_count(this: Id, _: Sel) -> usize {
    let list = layer_list(this);
    (0..MOST_LAYERS)
        .take_while(|&place| layer_at_subscript(list, 0, place) != 0)
        .count()
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    let text = if label == 0 {
        0
    } else {
        string::make(&string::get(label))
    };
    properties::property_set_object(this, "label", text);
    counted::release(text);
}

// ----- Maps -----

extern "C" fn supports_layers(_: Id, _: Sel, _count: usize) -> bool {
    false
}

extern "C" fn new_map(this: Id, _: Sel, descriptor: Id) -> Id {
    let map = alloc_tracked("MTLRasterizationRateMap");
    properties::property_set_object(map, "device", this);
    set_screen_size(map, 0, screen_size(descriptor, 0));
    properties::property_set(map, "count", descriptor_layer_count(descriptor, 0).max(1) as u64);
    properties::property_set_object(map, "label", label_of(descriptor, 0));
    map
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn map_layer_count(this: Id, _: Sel) -> usize {
    properties::property_get(this, "count").unwrap_or(1) as usize
}

extern "C" fn granularity(_: Id, _: Sel) -> MetalSize {
    MetalSize {
        width: GRANULARITY,
        height: GRANULARITY,
        depth: 0,
    }
}

extern "C" fn parameter_size(_: Id, _: Sel) -> MetalSizeAndAlign {
    MetalSizeAndAlign {
        size: PARAMETER_BYTES,
        align: PARAMETER_BYTES,
    }
}

/// The data a shader would read to map coordinates: the screen size, the rest zero.
extern "C" fn copy_parameters(this: Id, _: Sel, buffer: Id, offset: usize) {
    let Some((address, length)) = super::super::buffers::buffer_memory(buffer) else {
        return;
    };
    if offset.saturating_add(PARAMETER_BYTES) > length {
        return;
    }
    let size = screen_size(this, 0);
    let mut bytes = [0u8; PARAMETER_BYTES];
    bytes[..4].copy_from_slice(&(size.width as f32).to_le_bytes());
    bytes[4..8].copy_from_slice(&(size.height as f32).to_le_bytes());
    // SAFETY: the range was checked against the buffer's length.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (address as *mut u8).add(offset), PARAMETER_BYTES) };
    super::super::buffers::sync_buffer_to_gpu(buffer);
}

extern "C" fn physical_size(this: Id, _: Sel, _layer: usize) -> MetalSize {
    MetalSize {
        depth: 1,
        ..screen_size(this, 0)
    }
}

extern "C" fn same_coordinate(_: Id, _: Sel, coordinate: Coordinate, _layer: usize) -> Coordinate {
    coordinate
}
