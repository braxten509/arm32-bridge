//! `MPSNDArrayDescriptor`, `MPSNDArray` and `MPSTemporaryNDArray`: numbers with any count of dimensions.
//!
//! Used by programs that keep their data this way. Uses `super::{arrays, kernel}`, `graphics::metal` for
//! the buffers and `apple::shared` for the classes.
//!
//! A layout says, for each dimension, its length and how many numbers lie between neighbors, so slicing,
//! transposing and permuting change the layout and not the data. Dimension 0 is the fastest.
//!
//! Main parts, in order: `Layout`, the classes, the descriptor's methods, and the array's.

use super::arrays::{element_size, new_buffer, read_element, write_element, FLOAT32};
use super::kernel::{kernel_class, whole};
use super::states;
use crate::apple::core_data::collections;
use crate::apple::graphics::metal::{self, MetalRange};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::libc::variadic;

const MOST_DIMENSIONS: usize = 16;

variadic!(ios_mps_descriptor_sizes, 4, ios_mps_descriptor_sizes_impl);

/// Length and spacing (in numbers) of each dimension, and where the first number lies.
#[derive(Clone, Default)]
struct Layout {
    data_type: usize,
    start: usize,
    axes: Vec<(usize, usize)>,
}

impl Layout {
    fn packed(data_type: usize, sizes: &[usize]) -> Layout {
        let mut stride = 1;
        let axes = sizes
            .iter()
            .map(|&length| {
                let axis = (length.max(1), stride);
                stride *= length.max(1);
                axis
            })
            .collect();
        Layout {
            data_type,
            start: 0,
            axes,
        }
    }

    fn count(&self) -> usize {
        self.axes.iter().map(|&(length, _)| length).product()
    }

    fn length(&self, dimension: usize) -> usize {
        self.axes.get(dimension).map_or(1, |&(length, _)| length)
    }

    /// Where each number lies, going through the dimensions with 0 fastest.
    fn places(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.count()).map(move |mut index| {
            let mut place = self.start;
            for &(length, stride) in &self.axes {
                place += (index % length) * stride;
                index /= length;
            }
            place
        })
    }
}

static LAYOUTS: PerObject<Layout> = PerObject::new();

fn layout(object: Id) -> Layout {
    LAYOUTS.read(object, Clone::clone).unwrap_or_default()
}

pub(super) fn register() {
    let descriptor = kernel_class("MPSNDArrayDescriptor", "NSObject", &[]);
    class_methods(
        descriptor,
        &[
            ("descriptorWithDataType:shape:", with_shape as usize),
            (
                "descriptorWithDataType:dimensionCount:dimensionSizes:",
                with_count as usize,
            ),
            (
                "descriptorWithDataType:dimensionSizes:",
                ios_mps_descriptor_sizes as usize,
            ),
        ],
    );
    methods(
        descriptor,
        &[
            ("dataType", data_type as usize),
            ("setDataType:", set_data_type as usize),
            ("numberOfDimensions", dimensions as usize),
            ("setNumberOfDimensions:", set_dimensions as usize),
            ("lengthOfDimension:", length as usize),
            ("getShape", shape as usize),
            ("reshapeWithShape:", reshape_with_shape as usize),
            ("reshapeWithDimensionCount:dimensionSizes:", reshape_with_count as usize),
            ("sliceDimension:withSubrange:", slice as usize),
            ("transposeDimension:withDimension:", transpose as usize),
            ("permuteWithDimensionOrder:", permute as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    let array = kernel_class("MPSNDArray", "NSObject", &[]);
    methods(
        array,
        &[
            ("initWithDevice:descriptor:", init_with_device as usize),
            ("initWithBuffer:offset:descriptor:", init_with_buffer as usize),
            ("initWithDevice:scalar:", init_with_scalar as usize),
            ("device", device as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("dataType", data_type as usize),
            ("dataTypeSize", data_type_size as usize),
            ("numberOfDimensions", dimensions as usize),
            ("lengthOfDimension:", length as usize),
            ("shape", shape as usize),
            ("descriptor", descriptor_of as usize),
            ("resourceSize", resource_size as usize),
            ("userBuffer", buffer as usize),
            ("parent", parent as usize),
            ("readBytes:strideBytes:", read_bytes as usize),
            ("writeBytes:strideBytes:", write_bytes as usize),
            (
                "exportDataWithCommandBuffer:toBuffer:destinationDataType:offsetInBytes:rowStrides:",
                export_data as usize,
            ),
            (
                "importDataWithCommandBuffer:fromBuffer:sourceDataType:offsetInBytes:rowStrides:",
                import_data as usize,
            ),
            (
                "arrayViewWithCommandBuffer:descriptor:aliasing:",
                view_in_buffer as usize,
            ),
            ("arrayViewWithDescriptor:", view as usize),
            ("synchronizeOnCommandBuffer:", synchronize as usize),
        ],
    );
    class_methods(array, &[("defaultAllocator", default_allocator as usize)]);
    let temporary = kernel_class("MPSTemporaryNDArray", "MPSNDArray", &[]);
    methods(
        temporary,
        &[
            ("readCount", read_count as usize),
            ("setReadCount:", set_read_count as usize),
        ],
    );
    class_methods(
        temporary,
        &[
            (
                "temporaryNDArrayWithCommandBuffer:descriptor:",
                temporary_array as usize,
            ),
            ("defaultAllocator", default_allocator as usize),
        ],
    );
    let allocator = kernel_class("MPSTemporaryNDArrayAllocator", "NSObject", &[]);
    methods(
        allocator,
        &[("arrayForCommandBuffer:arrayDescriptor:kernel:", allocate as usize)],
    );
    runtime::on_object_finished(|object| {
        LAYOUTS.forget(object);
    });
}

fn new_descriptor(layout: Layout) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MPSNDArrayDescriptor"));
    counted::track(object, |_| {});
    LAYOUTS.set(object, layout);
    counted::autorelease(object)
}

/// The sizes of a `shape`, which lists the slowest dimension first.
fn sizes_of_shape(shape: Id) -> Vec<usize> {
    collections::array_items(shape)
        .into_iter()
        .rev()
        .map(|number| collections::number_as_i64(number).max(1) as usize)
        .collect()
}

fn sizes_at(sizes: *const usize, count: usize) -> Vec<usize> {
    if sizes.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller gives `count` sizes.
    (0..count.min(MOST_DIMENSIONS))
        .map(|index| unsafe { *sizes.add(index) })
        .collect()
}

extern "C" fn with_shape(_: Class, _: Sel, data_type: usize, shape: Id) -> Id {
    new_descriptor(Layout::packed(data_type, &sizes_of_shape(shape)))
}

extern "C" fn with_count(_: Class, _: Sel, data_type: usize, count: usize, sizes: *const usize) -> Id {
    new_descriptor(Layout::packed(data_type, &sizes_at(sizes, count)))
}

/// `descriptorWithDataType:dimensionSizes:`, whose further sizes end with 0.
#[no_mangle]
extern "C" fn ios_mps_descriptor_sizes_impl(
    _: Class,
    _: Sel,
    data_type: usize,
    first: usize,
    arguments: *const u64,
) -> Id {
    let mut sizes = vec![first];
    for index in 0..MOST_DIMENSIONS - 1 {
        // SAFETY: the list goes on until its 0.
        let size = unsafe { *arguments.add(index) } as usize;
        if size == 0 {
            break;
        }
        sizes.push(size);
    }
    new_descriptor(Layout::packed(data_type, &sizes))
}

extern "C" fn data_type(this: Id, _: Sel) -> usize {
    layout(this).data_type
}

extern "C" fn data_type_size(this: Id, _: Sel) -> usize {
    element_size(layout(this).data_type)
}

extern "C" fn set_data_type(this: Id, _: Sel, data_type: usize) {
    LAYOUTS.with(this, |layout| layout.data_type = data_type);
}

extern "C" fn dimensions(this: Id, _: Sel) -> usize {
    layout(this).axes.len()
}

fn sizes(layout: &Layout) -> Vec<usize> {
    layout.axes.iter().map(|&(length, _)| length).collect()
}

extern "C" fn set_dimensions(this: Id, _: Sel, count: usize) {
    LAYOUTS.with(this, |layout| {
        let mut all = sizes(layout);
        all.resize(count.min(MOST_DIMENSIONS), 1);
        *layout = Layout::packed(layout.data_type, &all);
    });
}

extern "C" fn length(this: Id, _: Sel, dimension: usize) -> usize {
    layout(this).length(dimension)
}

extern "C" fn shape(this: Id, _: Sel) -> Id {
    let numbers: Vec<Id> = sizes(&layout(this))
        .into_iter()
        .rev()
        .map(|size| collections::number_unsigned(size as u64))
        .collect();
    counted::autorelease(collections::array_from(&numbers))
}

fn reshape(this: Id, sizes: &[usize]) {
    LAYOUTS.with(this, |layout| {
        if sizes.iter().product::<usize>() == layout.count() {
            let start = layout.start;
            *layout = Layout::packed(layout.data_type, sizes);
            layout.start = start;
        }
    });
}

extern "C" fn reshape_with_shape(this: Id, _: Sel, shape: Id) {
    reshape(this, &sizes_of_shape(shape));
}

extern "C" fn reshape_with_count(this: Id, _: Sel, count: usize, sizes: *const usize) {
    reshape(this, &sizes_at(sizes, count));
}

extern "C" fn slice(this: Id, _: Sel, dimension: usize, range: MetalRange) {
    LAYOUTS.with(this, |layout| {
        while layout.axes.len() <= dimension.min(MOST_DIMENSIONS - 1) {
            let stride = layout.count();
            layout.axes.push((1, stride));
        }
        let Some(axis) = layout.axes.get_mut(dimension) else {
            return;
        };
        let first = range.location.min(axis.0.saturating_sub(1));
        layout.start += first * axis.1;
        axis.0 = range.length.clamp(1, axis.0 - first);
    });
}

extern "C" fn transpose(this: Id, _: Sel, first: usize, second: usize) {
    LAYOUTS.with(this, |layout| {
        while layout.axes.len() <= first.max(second).min(MOST_DIMENSIONS - 1) {
            let stride = layout.count();
            layout.axes.push((1, stride));
        }
        if first < layout.axes.len() && second < layout.axes.len() {
            layout.axes.swap(first, second);
        }
    });
}

/// `order[i]` names the old dimension that becomes dimension `i`.
extern "C" fn permute(this: Id, _: Sel, order: *const usize) {
    LAYOUTS.with(this, |layout| {
        let order = sizes_at(order, layout.axes.len());
        let old = layout.axes.clone();
        for (axis, &from) in layout.axes.iter_mut().zip(&order) {
            *axis = old.get(from).copied().unwrap_or(*axis);
        }
    });
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("MPSNDArrayDescriptor"));
    counted::track(made, |_| {});
    LAYOUTS.set(made, layout(this));
    made
}

fn fill(this: Id, buffer: Id, offset: usize, layout: Layout) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_object(this, "data", buffer);
    property_set(this, "offset", offset as u64);
    LAYOUTS.set(this, layout);
    this
}

/// A new array of this layout with its own buffer.
fn init_packed(this: Id, device: Id, wanted: &Layout) -> Id {
    let packed = Layout::packed(wanted.data_type, &sizes(wanted));
    let buffer = new_buffer(device, packed.count() * element_size(packed.data_type));
    fill(this, buffer, 0, packed);
    counted::release(buffer);
    this
}

extern "C" fn init_with_device(this: Id, _: Sel, device: Id, descriptor: Id) -> Id {
    init_packed(this, device, &layout(descriptor))
}

extern "C" fn init_with_buffer(this: Id, _: Sel, buffer: Id, offset: usize, descriptor: Id) -> Id {
    let wanted = layout(descriptor);
    let length = if buffer != 0 {
        runtime::send(buffer, "length", &[])
    } else {
        0
    };
    if buffer == 0 || !fits_in_buffer(&wanted, offset, length) {
        if counted::is_tracked(this) {
            counted::release(this);
        }
        return 0;
    }
    fill(this, buffer, offset, wanted)
}

extern "C" fn init_with_scalar(this: Id, _: Sel, device: Id, value: f64) -> Id {
    init_packed(this, device, &Layout::packed(FLOAT32, &[1]));
    let bytes = (value as f32).to_le_bytes();
    let buffer = buffer(this, 0);
    let contents = runtime::send(buffer, "contents", &[]) as *mut u8;
    if !contents.is_null() {
        // SAFETY: the new buffer holds at least one float.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), contents, bytes.len()) };
    }
    this
}

extern "C" fn buffer(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

extern "C" fn device(this: Id, _: Sel) -> Id {
    runtime::send(buffer(this, 0), "device", &[])
}

extern "C" fn label(this: Id, _: Sel) -> Id {
    property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, text: Id) {
    property_set_object(this, "label", text);
}

extern "C" fn descriptor_of(this: Id, _: Sel) -> Id {
    new_descriptor(layout(this))
}

extern "C" fn resource_size(this: Id, _: Sel) -> usize {
    let layout = layout(this);
    layout.count() * element_size(layout.data_type)
}

extern "C" fn parent(this: Id, _: Sel) -> Id {
    property_get(this, "parent").unwrap_or(0) as Id
}

/// Checks with checked arithmetic that every element of `layout` fits in a buffer of `buffer_length`.
fn fits_in_buffer(layout: &Layout, byte_offset: usize, buffer_length: usize) -> bool {
    if layout.axes.is_empty() || layout.count() == 0 {
        return byte_offset <= buffer_length;
    }
    let size = element_size(layout.data_type);
    if size == 0 {
        return false;
    }
    let mut max_place = layout.start;
    for &(length, stride) in &layout.axes {
        let Some(span) = length.saturating_sub(1).checked_mul(stride) else {
            return false;
        };
        let Some(next) = max_place.checked_add(span) else {
            return false;
        };
        max_place = next;
    }
    max_place
        .checked_add(1)
        .and_then(|count| count.checked_mul(size))
        .and_then(|bytes| byte_offset.checked_add(bytes))
        .is_some_and(|end| end <= buffer_length)
}

/// Checks that every element addressed by `base_offset` and `strides` fits in `buffer_length`.
fn fits_outer_buffer(
    layout: &Layout,
    base_offset: usize,
    strides: &[isize],
    element_bytes: usize,
    buffer_length: usize,
) -> bool {
    if layout.axes.is_empty() || layout.count() == 0 {
        return base_offset <= buffer_length;
    }
    if element_bytes == 0 || strides.len() < layout.axes.len() {
        return false;
    }
    let Ok(base) = i128::try_from(base_offset) else {
        return false;
    };
    let (mut lowest, mut highest) = (base, base);
    for (&(length, _), &stride) in layout.axes.iter().zip(strides) {
        let Some(delta) = (length.saturating_sub(1) as i128).checked_mul(stride as i128) else {
            return false;
        };
        if delta < 0 {
            let Some(next) = lowest.checked_add(delta) else {
                return false;
            };
            lowest = next;
        } else {
            let Some(next) = highest.checked_add(delta) else {
                return false;
            };
            highest = next;
        }
    }
    highest
        .checked_add(element_bytes as i128)
        .is_some_and(|end| lowest >= 0 && end <= buffer_length as i128)
}

/// Byte distances for `readBytes:strideBytes:` / `writeBytes:strideBytes:` (one entry per dimension).
fn outer_strides(layout: &Layout, given: *const isize, size: usize) -> Vec<isize> {
    let mut packed = size as isize;
    (0..layout.axes.len())
        .map(|dimension| {
            if given.is_null() {
                let stride = packed;
                packed *= layout.length(dimension) as isize;
                stride
            } else {
                // SAFETY: the caller gives one stride for each dimension.
                unsafe { *given.add(dimension) }
            }
        })
        .collect()
}

/// Byte distances for import/export `rowStrides`: axis 0 is `size`, followed by `dimensionCount - 1` entries.
fn row_strides(layout: &Layout, given: *const isize, size: usize) -> Vec<isize> {
    let mut packed = size as isize;
    (0..layout.axes.len())
        .map(|dimension| {
            if dimension == 0 {
                packed *= layout.length(0) as isize;
                size as isize
            } else if given.is_null() {
                let stride = packed;
                packed *= layout.length(dimension) as isize;
                stride
            } else {
                // SAFETY: import/export `rowStrides` holds `dimensionCount - 1` entries for axes 1..N.
                unsafe { *given.add(dimension - 1) }
            }
        })
        .collect()
}

fn outer_places<'layout>(layout: &'layout Layout, strides: &'layout [isize]) -> impl Iterator<Item = isize> + 'layout {
    (0..layout.count()).map(move |mut index| {
        let mut place = 0;
        for (&(length, _), &stride) in layout.axes.iter().zip(strides) {
            place += (index % length) as isize * stride;
            index /= length;
        }
        place
    })
}

/// Copies between the array's buffer as the processor sees it and the game's memory.
fn transfer(this: Id, outer: *mut u8, given: *const isize, out: bool) {
    let layout = layout(this);
    let size = element_size(layout.data_type);
    let inner_buffer = buffer(this, 0);
    if outer.is_null() || inner_buffer == 0 {
        return;
    }
    let inner_offset = whole(this, "offset", 0);
    let inner_length = runtime::send(inner_buffer, "length", &[]);
    if !fits_in_buffer(&layout, inner_offset, inner_length) {
        return;
    }
    let contents = runtime::send(inner_buffer, "contents", &[]) as *mut u8;
    if contents.is_null() {
        return;
    }
    // SAFETY: `fits_in_buffer` verified every accessed byte lies inside the backing buffer.
    let inner = unsafe { contents.add(inner_offset) };
    let strides = outer_strides(&layout, given, size);
    for (place, outside) in layout.places().zip(outer_places(&layout, &strides)) {
        // SAFETY: both places are within what their strides describe.
        unsafe {
            let (here, there) = (inner.add(place * size), outer.offset(outside));
            if out {
                std::ptr::copy_nonoverlapping(here, there, size);
            } else {
                std::ptr::copy_nonoverlapping(there, here, size);
            }
        }
    }
}

extern "C" fn read_bytes(this: Id, _: Sel, outer: *mut u8, strides: *const isize) {
    transfer(this, outer, strides, true);
}

extern "C" fn write_bytes(this: Id, _: Sel, outer: *mut u8, strides: *const isize) {
    transfer(this, outer, strides, false);
}

/// Records a copy between an array and a plain buffer, converting data types.
#[allow(clippy::too_many_arguments)]
fn record_copy(
    this: Id,
    command_buffer: Id,
    other: Id,
    other_type: usize,
    other_offset: usize,
    strides: *const isize,
    out: bool,
) {
    let layout = layout(this);
    let inner = buffer(this, 0);
    if inner == 0 || other == 0 {
        return;
    }
    let inner_offset = whole(this, "offset", 0);
    let inner_length = runtime::send(inner, "length", &[]);
    let other_length = runtime::send(other, "length", &[]);
    let other_size = element_size(other_type);
    let strides = row_strides(&layout, strides, other_size);
    if !fits_in_buffer(&layout, inner_offset, inner_length)
        || !fits_outer_buffer(&layout, other_offset, &strides, other_size, other_length)
    {
        return;
    }
    let (reads, writes) = if out { ([inner], [other]) } else { ([other], [inner]) };
    states::record(command_buffer, &reads, &writes, &[], move || {
        let size = element_size(layout.data_type);
        for (place, outside) in layout.places().zip(outer_places(&layout, &strides)) {
            let here = inner_offset + place * size;
            let there = (other_offset as isize + outside) as usize;
            let mut bytes = [0u8; 8];
            if out {
                metal::read_buffer_bytes(inner, here, &mut bytes[..size]);
                let value = read_element(layout.data_type, &bytes);
                write_element(other_type, value, &mut bytes);
                metal::write_buffer_bytes(other, there, &bytes[..other_size]);
            } else {
                metal::read_buffer_bytes(other, there, &mut bytes[..other_size]);
                let value = read_element(other_type, &bytes);
                write_element(layout.data_type, value, &mut bytes);
                metal::write_buffer_bytes(inner, here, &bytes[..size]);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
extern "C" fn export_data(
    this: Id,
    _: Sel,
    command_buffer: Id,
    other: Id,
    other_type: usize,
    offset: usize,
    strides: *const isize,
) {
    record_copy(this, command_buffer, other, other_type, offset, strides, true);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn import_data(
    this: Id,
    _: Sel,
    command_buffer: Id,
    other: Id,
    other_type: usize,
    offset: usize,
    strides: *const isize,
) {
    record_copy(this, command_buffer, other, other_type, offset, strides, false);
}

/// The same numbers seen in another layout.
extern "C" fn view(this: Id, _: Sel, descriptor: Id) -> Id {
    let wanted = layout(descriptor);
    let mine = layout(this);
    if wanted.count() > mine.count() {
        return 0;
    }
    let made = runtime::alloc_instance(runtime::class_named("MPSNDArray"));
    let mut seen = Layout::packed(mine.data_type, &sizes(&wanted));
    seen.start = mine.start;
    fill(made, buffer(this, 0), whole(this, "offset", 0), seen);
    property_set_object(made, "parent", this);
    counted::autorelease(made)
}

extern "C" fn view_in_buffer(this: Id, _: Sel, _command_buffer: Id, descriptor: Id, _aliasing: usize) -> Id {
    view(this, 0, descriptor)
}

extern "C" fn synchronize(_: Id, _: Sel, _command_buffer: Id) {}

extern "C" fn read_count(this: Id, _: Sel) -> usize {
    whole(this, "readCount", 1)
}

extern "C" fn set_read_count(this: Id, _: Sel, count: usize) {
    property_set(this, "readCount", count as u64);
}

extern "C" fn temporary_array(_: Class, _: Sel, command_buffer: Id, descriptor: Id) -> Id {
    let device = runtime::send(metal::plain_command_buffer(command_buffer), "device", &[]);
    let object = runtime::alloc_instance(runtime::class_named("MPSTemporaryNDArray"));
    init_packed(object, device, &layout(descriptor));
    property_set(object, "readCount", 1);
    counted::autorelease(object)
}

extern "C" fn default_allocator(_: Class, _: Sel) -> Id {
    crate::apple::shared::described::shared(runtime::class_named("MPSTemporaryNDArrayAllocator"))
}

extern "C" fn allocate(_: Id, _: Sel, command_buffer: Id, descriptor: Id, _kernel: Id) -> Id {
    temporary_array(0, 0, command_buffer, descriptor)
}
