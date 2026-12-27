//! `MPSMatrix`, `MPSVector`, their descriptors and temporary kinds: numbers in an `MTLBuffer`.
//!
//! Used by the matrix kernels here. Uses `super::{kernel, texels}` and `graphics::metal` for the buffers.
//!
//! Main parts, in order: data types, `Table` (a matrix or vector in a buffer, as the processor reads and
//! writes it), the classes, descriptors, initializers and temporary objects.

use super::kernel::{kernel_class, whole};
use super::texels::{read_part, write_part, Part};
use crate::apple::graphics::metal;
use crate::apple::graphics::model_io::buffers::{f32_to_half, half_to_f32};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Whole;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `MPSDataType` bits.
const FLOATING: usize = 0x1000_0000;
const SIGNED: usize = 0x2000_0000;
const NORMALIZED: usize = 0x4000_0000;
const OTHER_ENCODING: usize = 0x8000_0000;
pub(super) const FLOAT32: usize = FLOATING | 32;
/// Rows start on a multiple of this many bytes.
const ROW_ALIGNMENT: usize = 16;
const TEMPORARY_OPTIONS: usize = 0;

/// Bytes one number of an `MPSDataType` takes.
pub(super) fn element_size(data_type: usize) -> usize {
    (data_type & 0xFF).div_ceil(8).max(1)
}

fn part_of(data_type: usize) -> Option<Part> {
    let bits = data_type & 0xFF;
    Some(match (data_type & (FLOATING | SIGNED | NORMALIZED), bits) {
        (FLOATING, 32) => Part::Float,
        (FLOATING, 16) if data_type & OTHER_ENCODING == 0 => Part::Half,
        (SIGNED, 8) => Part::Sint8,
        (SIGNED, 16) => Part::Sint16,
        (SIGNED, 32) => Part::Sint32,
        (NORMALIZED, 8) => Part::Unorm8,
        (NORMALIZED, 16) => Part::Unorm16,
        (0, 8) => Part::Uint8,
        (0, 16) => Part::Uint16,
        (0, 32) => Part::Uint32,
        _ => return None,
    })
}

/// Reads one number of a data type from the start of `bytes`.
pub(super) fn read_element(data_type: usize, bytes: &[u8]) -> f32 {
    if let Some(part) = part_of(data_type) {
        return read_part(part, bytes);
    }
    // `MPSDataTypeBFloat16`: the upper half of a float.
    if data_type == FLOATING | OTHER_ENCODING | 16 {
        return f32::from_bits(u32::from(u16::from_le_bytes([bytes[0], bytes[1]])) << 16);
    }
    if element_size(data_type) == 2 {
        return half_to_f32(u16::from_le_bytes([bytes[0], bytes[1]]));
    }
    f32::from(bytes[0])
}

pub(super) fn write_element(data_type: usize, value: f32, bytes: &mut [u8]) {
    if let Some(part) = part_of(data_type) {
        write_part(part, value, bytes);
    } else if data_type == FLOATING | OTHER_ENCODING | 16 {
        let rounded = (value.to_bits().saturating_add(0x7FFF) >> 16) as u16;
        bytes[..2].copy_from_slice(&rounded.to_le_bytes());
    } else if element_size(data_type) == 2 {
        bytes[..2].copy_from_slice(&f32_to_half(value).to_le_bytes());
    } else {
        bytes[0] = value as u8;
    }
}

/// A matrix (or vector, with one row) in a buffer, several of them one after another.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Table {
    pub buffer: Id,
    pub offset: usize,
    pub rows: usize,
    pub columns: usize,
    pub matrices: usize,
    pub row_bytes: usize,
    pub matrix_bytes: usize,
    pub data_type: usize,
}

impl Table {
    /// The `MPSMatrix`'s table.
    pub(super) fn of_matrix(matrix: Id) -> Table {
        let rows = whole(matrix, "rows", 0);
        let row_bytes = whole(matrix, "rowBytes", 0);
        Table {
            buffer: property_get(matrix, "data").unwrap_or(0) as Id,
            offset: whole(matrix, "offset", 0),
            rows,
            columns: whole(matrix, "columns", 0),
            matrices: whole(matrix, "matrices", 1),
            row_bytes,
            matrix_bytes: whole(matrix, "matrixBytes", rows * row_bytes),
            data_type: whole(matrix, "dataType", FLOAT32),
        }
    }

    /// An `MPSVector`'s table: one row of `length` numbers per vector.
    pub(super) fn of_vector(vector: Id) -> Table {
        let length = whole(vector, "length", 0);
        let size = whole(vector, "vectorBytes", 0);
        Table {
            buffer: property_get(vector, "data").unwrap_or(0) as Id,
            offset: whole(vector, "offset", 0),
            rows: 1,
            columns: length,
            matrices: whole(vector, "vectors", 1),
            row_bytes: size,
            matrix_bytes: size,
            data_type: whole(vector, "dataType", FLOAT32),
        }
    }

    fn start(&self, matrix: usize) -> usize {
        self.offset + matrix * self.matrix_bytes
    }

    /// One whole matrix as floats, row by row.
    pub(super) fn read(&self, matrix: usize) -> Vec<f32> {
        let size = element_size(self.data_type);
        let mut values = vec![0.0; self.rows * self.columns];
        if values.is_empty() || matrix >= self.matrices {
            return values;
        }
        let mut row = vec![0u8; self.columns * size];
        for (index, numbers) in values.chunks_exact_mut(self.columns).enumerate() {
            metal::read_buffer_bytes(self.buffer, self.start(matrix) + index * self.row_bytes, &mut row);
            for (value, bytes) in numbers.iter_mut().zip(row.chunks_exact(size)) {
                *value = read_element(self.data_type, bytes);
            }
        }
        values
    }

    /// Writes a `rows` by `columns` block of `values` with its corner at this row and column.
    pub(super) fn write_block(
        &self,
        matrix: usize,
        row: usize,
        column: usize,
        values: &[f32],
        rows: usize,
        columns: usize,
    ) {
        if matrix >= self.matrices || columns == 0 {
            return;
        }
        let size = element_size(self.data_type);
        let width = columns.min(self.columns.saturating_sub(column));
        let mut bytes = vec![0u8; width * size];
        for (index, numbers) in values.chunks_exact(columns).take(rows).enumerate() {
            if row + index >= self.rows || width == 0 {
                break;
            }
            for (value, bytes) in numbers.iter().zip(bytes.chunks_exact_mut(size)) {
                write_element(self.data_type, *value, bytes);
            }
            let at = self.start(matrix) + (row + index) * self.row_bytes + column * size;
            metal::write_buffer_bytes(self.buffer, at, &bytes);
        }
    }

    /// Writes one whole matrix.
    pub(super) fn write(&self, matrix: usize, values: &[f32]) {
        self.write_block(matrix, 0, 0, values, self.rows, self.columns);
    }
}

pub(super) fn register() {
    let matrix_descriptor = kernel_class(
        "MPSMatrixDescriptor",
        "NSObject",
        &[
            ("rows", Whole(0)),
            ("columns", Whole(0)),
            ("matrices", Whole(1)),
            ("rowBytes", Whole(0)),
            ("matrixBytes", Whole(0)),
            ("dataType", Whole(FLOAT32 as isize)),
        ],
    );
    class_methods(
        matrix_descriptor,
        &[
            (
                "matrixDescriptorWithDimensions:columns:rowBytes:dataType:",
                describe_matrix as usize,
            ),
            (
                "matrixDescriptorWithRows:columns:rowBytes:dataType:",
                describe_matrix as usize,
            ),
            (
                "matrixDescriptorWithRows:columns:matrices:rowBytes:matrixBytes:dataType:",
                describe_matrices as usize,
            ),
            ("rowBytesFromColumns:dataType:", row_bytes_for as usize),
            ("rowBytesForColumns:dataType:", row_bytes_for as usize),
        ],
    );
    let vector_descriptor = kernel_class(
        "MPSVectorDescriptor",
        "NSObject",
        &[
            ("length", Whole(0)),
            ("vectors", Whole(1)),
            ("vectorBytes", Whole(0)),
            ("dataType", Whole(FLOAT32 as isize)),
        ],
    );
    class_methods(
        vector_descriptor,
        &[
            ("vectorDescriptorWithLength:dataType:", describe_vector as usize),
            (
                "vectorDescriptorWithLength:vectors:vectorBytes:dataType:",
                describe_vectors as usize,
            ),
            ("vectorBytesForLength:dataType:", row_bytes_for as usize),
        ],
    );

    let matrix = kernel_class("MPSMatrix", "NSObject", &[]);
    methods(
        matrix,
        &[
            ("initWithBuffer:descriptor:", matrix_with_buffer as usize),
            ("initWithBuffer:offset:descriptor:", matrix_at_offset as usize),
            ("initWithDevice:descriptor:", matrix_with_device as usize),
            ("rows", rows as usize),
            ("columns", columns as usize),
            ("matrices", matrices as usize),
            ("rowBytes", row_bytes as usize),
            ("matrixBytes", matrix_bytes as usize),
        ],
    );
    shared_methods(matrix);
    let vector = kernel_class("MPSVector", "NSObject", &[]);
    methods(
        vector,
        &[
            ("initWithBuffer:descriptor:", vector_with_buffer as usize),
            ("initWithBuffer:offset:descriptor:", vector_at_offset as usize),
            ("initWithDevice:descriptor:", vector_with_device as usize),
            ("length", length as usize),
            ("vectors", vectors as usize),
            ("vectorBytes", vector_bytes as usize),
        ],
    );
    shared_methods(vector);

    for (name, parent, make, make_from_texture) in [
        (
            "MPSTemporaryMatrix",
            "MPSMatrix",
            (
                "temporaryMatrixWithCommandBuffer:matrixDescriptor:",
                temporary_matrix as usize,
            ),
            (
                "prefetchStorageWithCommandBuffer:matrixDescriptorList:",
                nothing as usize,
            ),
        ),
        (
            "MPSTemporaryVector",
            "MPSVector",
            (
                "temporaryVectorWithCommandBuffer:descriptor:",
                temporary_vector as usize,
            ),
            ("prefetchStorageWithCommandBuffer:descriptorList:", nothing as usize),
        ),
    ] {
        let class = kernel_class(name, parent, &[]);
        methods(
            class,
            &[
                ("readCount", read_count as usize),
                ("setReadCount:", set_read_count as usize),
            ],
        );
        class_methods(class, &[make, make_from_texture]);
    }
}

fn shared_methods(class: Class) {
    methods(
        class,
        &[
            ("data", data as usize),
            ("offset", offset as usize),
            ("device", device as usize),
            ("dataType", data_type as usize),
            ("resourceSize", resource_size as usize),
            ("synchronizeOnCommandBuffer:", synchronize as usize),
        ],
    );
}

extern "C" fn nothing(_: Class, _: Sel, _command_buffer: Id, _list: Id) {}

fn made(class_name: &str, settings: &[(&'static str, usize)]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track(object, |_| {});
    for &(key, value) in settings {
        property_set(object, key, value as u64);
    }
    counted::autorelease(object)
}

extern "C" fn row_bytes_for(_: Class, _: Sel, columns: usize, data_type: usize) -> usize {
    (columns * element_size(data_type)).next_multiple_of(ROW_ALIGNMENT)
}

extern "C" fn describe_matrix(_: Class, _: Sel, rows: usize, columns: usize, row_bytes: usize, data_type: usize) -> Id {
    made(
        "MPSMatrixDescriptor",
        &[
            ("rows", rows),
            ("columns", columns),
            ("matrices", 1),
            ("rowBytes", row_bytes),
            ("matrixBytes", rows * row_bytes),
            ("dataType", data_type),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn describe_matrices(
    _: Class,
    _: Sel,
    rows: usize,
    columns: usize,
    matrices: usize,
    row_bytes: usize,
    matrix_bytes: usize,
    data_type: usize,
) -> Id {
    made(
        "MPSMatrixDescriptor",
        &[
            ("rows", rows),
            ("columns", columns),
            ("matrices", matrices),
            ("rowBytes", row_bytes),
            ("matrixBytes", matrix_bytes),
            ("dataType", data_type),
        ],
    )
}

extern "C" fn describe_vector(class: Class, selector: Sel, length: usize, data_type: usize) -> Id {
    let size = row_bytes_for(class, selector, length, data_type);
    describe_vectors(class, selector, length, 1, size, data_type)
}

extern "C" fn describe_vectors(
    _: Class,
    _: Sel,
    length: usize,
    vectors: usize,
    vector_bytes: usize,
    data_type: usize,
) -> Id {
    made(
        "MPSVectorDescriptor",
        &[
            ("length", length),
            ("vectors", vectors),
            ("vectorBytes", vector_bytes),
            ("dataType", data_type),
        ],
    )
}

/// Keeps the buffer and the descriptor's settings.
fn fill(this: Id, buffer: Id, offset: usize, descriptor: Id, keys: &[(&'static str, usize)]) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_object(this, "data", buffer);
    property_set(this, "offset", offset as u64);
    for &(key, usual) in keys {
        property_set(this, key, whole(descriptor, key, usual) as u64);
    }
    this
}

const MATRIX_KEYS: [(&str, usize); 6] = [
    ("rows", 0),
    ("columns", 0),
    ("matrices", 1),
    ("rowBytes", 0),
    ("matrixBytes", 0),
    ("dataType", FLOAT32),
];
const VECTOR_KEYS: [(&str, usize); 4] = [("length", 0), ("vectors", 1), ("vectorBytes", 0), ("dataType", FLOAT32)];

extern "C" fn matrix_with_buffer(this: Id, _: Sel, buffer: Id, descriptor: Id) -> Id {
    fill(this, buffer, 0, descriptor, &MATRIX_KEYS)
}

extern "C" fn matrix_at_offset(this: Id, _: Sel, buffer: Id, offset: usize, descriptor: Id) -> Id {
    fill(this, buffer, offset, descriptor, &MATRIX_KEYS)
}

extern "C" fn vector_with_buffer(this: Id, _: Sel, buffer: Id, descriptor: Id) -> Id {
    fill(this, buffer, 0, descriptor, &VECTOR_KEYS)
}

extern "C" fn vector_at_offset(this: Id, _: Sel, buffer: Id, offset: usize, descriptor: Id) -> Id {
    fill(this, buffer, offset, descriptor, &VECTOR_KEYS)
}

/// A new shared buffer of `length` bytes, kept by the caller.
pub(super) fn new_buffer(device: Id, length: usize) -> Id {
    runtime::send(
        device,
        "newBufferWithLength:options:",
        &[length.max(ROW_ALIGNMENT), TEMPORARY_OPTIONS],
    )
}

fn with_new_buffer(this: Id, device: Id, descriptor: Id, keys: &[(&'static str, usize)], size: usize) -> Id {
    let buffer = new_buffer(device, size);
    fill(this, buffer, 0, descriptor, keys);
    counted::release(buffer);
    this
}

extern "C" fn matrix_with_device(this: Id, _: Sel, device: Id, descriptor: Id) -> Id {
    let size = whole(descriptor, "matrixBytes", 0) * whole(descriptor, "matrices", 1);
    with_new_buffer(this, device, descriptor, &MATRIX_KEYS, size)
}

extern "C" fn vector_with_device(this: Id, _: Sel, device: Id, descriptor: Id) -> Id {
    let size = whole(descriptor, "vectorBytes", 0) * whole(descriptor, "vectors", 1);
    with_new_buffer(this, device, descriptor, &VECTOR_KEYS, size)
}

extern "C" fn data(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

extern "C" fn offset(this: Id, _: Sel) -> usize {
    whole(this, "offset", 0)
}

extern "C" fn device(this: Id, _: Sel) -> Id {
    runtime::send(data(this, 0), "device", &[])
}

extern "C" fn data_type(this: Id, _: Sel) -> usize {
    whole(this, "dataType", FLOAT32)
}

extern "C" fn rows(this: Id, _: Sel) -> usize {
    whole(this, "rows", 0)
}

extern "C" fn columns(this: Id, _: Sel) -> usize {
    whole(this, "columns", 0)
}

extern "C" fn matrices(this: Id, _: Sel) -> usize {
    whole(this, "matrices", 1)
}

extern "C" fn row_bytes(this: Id, _: Sel) -> usize {
    whole(this, "rowBytes", 0)
}

extern "C" fn matrix_bytes(this: Id, _: Sel) -> usize {
    whole(this, "matrixBytes", 0)
}

extern "C" fn length(this: Id, _: Sel) -> usize {
    whole(this, "length", 0)
}

extern "C" fn vectors(this: Id, _: Sel) -> usize {
    whole(this, "vectors", 1)
}

extern "C" fn vector_bytes(this: Id, _: Sel) -> usize {
    whole(this, "vectorBytes", 0)
}

extern "C" fn resource_size(this: Id, _: Sel) -> usize {
    let matrices = whole(this, "matrixBytes", 0) * whole(this, "matrices", 1);
    matrices.max(whole(this, "vectorBytes", 0) * whole(this, "vectors", 1))
}

/// Shared buffers are read back after every command buffer that writes them.
extern "C" fn synchronize(_: Id, _: Sel, _command_buffer: Id) {}

fn temporary(class_name: &str, command_buffer: Id, descriptor: Id) -> Id {
    let device = runtime::send(metal::plain_command_buffer(command_buffer), "device", &[]);
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    if class_name.ends_with("Matrix") {
        matrix_with_device(object, 0, device, descriptor);
    } else {
        vector_with_device(object, 0, device, descriptor);
    }
    property_set(object, "readCount", 1);
    counted::autorelease(object)
}

extern "C" fn temporary_matrix(_: Class, _: Sel, command_buffer: Id, descriptor: Id) -> Id {
    temporary("MPSTemporaryMatrix", command_buffer, descriptor)
}

extern "C" fn temporary_vector(_: Class, _: Sel, command_buffer: Id, descriptor: Id) -> Id {
    temporary("MPSTemporaryVector", command_buffer, descriptor)
}

extern "C" fn read_count(this: Id, _: Sel) -> usize {
    whole(this, "readCount", 1)
}

extern "C" fn set_read_count(this: Id, _: Sel, count: usize) {
    property_set(this, "readCount", count as u64);
}

/// Counts one reading of a temporary matrix or vector.
pub(super) fn note_read(object: Id) {
    if property_get(object, "readCount").is_some() {
        let left = whole(object, "readCount", 1).saturating_sub(1);
        property_set(object, "readCount", left as u64);
    }
}
