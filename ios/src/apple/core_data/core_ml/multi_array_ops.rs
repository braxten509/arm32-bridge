//! `MLMultiArray` storage layout, IEEE 754 half-float conversion, and bounds-checked element access.
//!
//! Used by `super::multi_array`. Uses `apple_objects::runtime::Id`.
//!
//! Main parts, in order: data-type/feature-type constants, checked layout helpers, `MultiArrayData`
//! read/write methods, and float16 conversion.

use crate::apple_objects::runtime::Id;

pub(super) const DATA_TYPE_FLOAT16: isize = 0x10010;
pub(super) const DATA_TYPE_FLOAT32: isize = 0x10020;
pub(super) const DATA_TYPE_FLOAT64: isize = 0x10040;
pub(super) const DATA_TYPE_INT32: isize = 0x20020;

pub(super) const FEATURE_TYPE_INVALID: isize = 0;
pub(super) const FEATURE_TYPE_INT64: isize = 1;
pub(super) const FEATURE_TYPE_DOUBLE: isize = 2;
pub(super) const FEATURE_TYPE_STRING: isize = 3;
pub(super) const FEATURE_TYPE_IMAGE: isize = 4;
pub(super) const FEATURE_TYPE_MULTI_ARRAY: isize = 5;
pub(super) const FEATURE_TYPE_DICTIONARY: isize = 6;
pub(super) const FEATURE_TYPE_SEQUENCE: isize = 7;

pub(super) const MAX_RANK: usize = 16;
pub(super) const MAX_MULTI_ARRAY_BYTES: usize = 256 * 1024 * 1024;

pub(super) struct MultiArrayData {
    pub(super) shape: Vec<usize>,
    pub(super) strides: Vec<usize>,
    pub(super) data_type: isize,
    pub(super) bytes: Vec<u8>,
    pub(super) external_pointer: *mut u8,
    pub(super) byte_capacity: usize,
    pub(super) deallocator: usize,
    pub(super) pixel_buffer: Id,
}

unsafe impl Send for MultiArrayData {}
unsafe impl Sync for MultiArrayData {}

pub(super) fn element_size_for(data_type: isize) -> Option<usize> {
    match data_type {
        DATA_TYPE_FLOAT16 => Some(2),
        DATA_TYPE_FLOAT32 | DATA_TYPE_INT32 => Some(4),
        DATA_TYPE_FLOAT64 => Some(8),
        _ => None,
    }
}

pub(super) fn checked_shape_count(shape: &[usize]) -> Option<usize> {
    if shape.is_empty() || shape.len() > MAX_RANK {
        return None;
    }
    shape.iter().try_fold(1usize, |acc, &dim| acc.checked_mul(dim))
}

pub(super) fn checked_strides(shape: &[usize]) -> Option<Vec<usize>> {
    if shape.is_empty() || shape.len() > MAX_RANK {
        return None;
    }
    let mut strides = vec![1usize; shape.len()];
    for i in (0..shape.len().saturating_sub(1)).rev() {
        strides[i] = strides[i + 1].checked_mul(shape[i + 1].max(1))?;
    }
    Some(strides)
}

/// Computes the number of elements spanned by `(shape, strides)` with checked arithmetic.
pub(super) fn checked_required_elements(shape: &[usize], strides: &[usize]) -> Option<usize> {
    if shape.is_empty() || shape.len() != strides.len() || shape.len() > MAX_RANK {
        return None;
    }
    if shape.contains(&0) {
        return Some(0);
    }
    let mut max_offset = 0usize;
    for (&dim, &stride) in shape.iter().zip(strides.iter()) {
        let span = (dim - 1).checked_mul(stride)?;
        max_offset = max_offset.checked_add(span)?;
    }
    max_offset.checked_add(1)
}

pub(super) fn allocate_zeroed_bytes(elements: usize, element_bytes: usize) -> Option<Vec<u8>> {
    let total = elements.checked_mul(element_bytes)?;
    if total > MAX_MULTI_ARRAY_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(total).ok()?;
    bytes.resize(total, 0u8);
    Some(bytes)
}

impl MultiArrayData {
    pub(super) fn count(&self) -> usize {
        checked_shape_count(&self.shape).unwrap_or(0)
    }

    pub(super) fn element_size(&self) -> usize {
        element_size_for(self.data_type).unwrap_or(4)
    }

    pub(super) fn pointer(&mut self) -> *mut u8 {
        if !self.external_pointer.is_null() {
            self.external_pointer
        } else {
            self.bytes.as_mut_ptr()
        }
    }

    fn base_const(&self) -> *const u8 {
        if !self.external_pointer.is_null() {
            self.external_pointer as *const u8
        } else {
            self.bytes.as_ptr()
        }
    }

    pub(super) fn byte_len(&self) -> usize {
        if !self.external_pointer.is_null() {
            self.byte_capacity
        } else {
            self.bytes.len()
        }
    }

    /// Maps a logical linear index (`0..self.count()`) through `shape` and `strides`.
    pub(super) fn strided_offset_for_linear(&self, linear_index: usize) -> Option<usize> {
        let total = self.count();
        if linear_index >= total || self.shape.len() != self.strides.len() {
            return None;
        }
        let mut remainder = linear_index;
        let mut offset = 0usize;
        for i in (0..self.shape.len()).rev() {
            let dim = self.shape[i];
            if dim == 0 {
                return None;
            }
            let coord = remainder % dim;
            remainder /= dim;
            offset = offset.checked_add(coord.checked_mul(self.strides[i])?)?;
        }
        Some(offset)
    }

    /// Validates multi-dimensional coordinates and returns the strided element offset.
    pub(super) fn strided_offset_for_coords(&self, coords: &[usize]) -> Option<usize> {
        if coords.len() != self.shape.len() || coords.len() != self.strides.len() {
            return None;
        }
        let mut offset = 0usize;
        for ((&coord, &dim), &stride) in coords.iter().zip(self.shape.iter()).zip(self.strides.iter()) {
            if coord >= dim {
                return None;
            }
            offset = offset.checked_add(coord.checked_mul(stride)?)?;
        }
        Some(offset)
    }

    fn checked_byte_offset(&self, element_offset: usize) -> Option<usize> {
        let size = self.element_size();
        let byte_offset = element_offset.checked_mul(size)?;
        let end = byte_offset.checked_add(size)?;
        if end > self.byte_len() {
            return None;
        }
        Some(byte_offset)
    }

    pub(super) fn read_at_element(&self, element_offset: usize) -> Option<f64> {
        let byte_offset = self.checked_byte_offset(element_offset)?;
        let pointer = self.base_const();
        if pointer.is_null() {
            return None;
        }
        let value = unsafe {
            match self.data_type {
                DATA_TYPE_FLOAT16 => {
                    let bits = u16::from_le_bytes([*pointer.add(byte_offset), *pointer.add(byte_offset + 1)]);
                    half_to_float(bits) as f64
                }
                DATA_TYPE_FLOAT64 => {
                    let mut raw = [0u8; 8];
                    std::ptr::copy_nonoverlapping(pointer.add(byte_offset), raw.as_mut_ptr(), 8);
                    f64::from_le_bytes(raw)
                }
                DATA_TYPE_INT32 => {
                    let mut raw = [0u8; 4];
                    std::ptr::copy_nonoverlapping(pointer.add(byte_offset), raw.as_mut_ptr(), 4);
                    i32::from_le_bytes(raw) as f64
                }
                _ => {
                    let mut raw = [0u8; 4];
                    std::ptr::copy_nonoverlapping(pointer.add(byte_offset), raw.as_mut_ptr(), 4);
                    f32::from_le_bytes(raw) as f64
                }
            }
        };
        Some(value)
    }

    pub(super) fn write_at_element(&mut self, element_offset: usize, number: f64) -> bool {
        let Some(byte_offset) = self.checked_byte_offset(element_offset) else {
            return false;
        };
        let pointer = self.pointer();
        if pointer.is_null() {
            return false;
        }
        unsafe {
            match self.data_type {
                DATA_TYPE_FLOAT16 => {
                    let raw = float_to_half(number as f32).to_le_bytes();
                    std::ptr::copy_nonoverlapping(raw.as_ptr(), pointer.add(byte_offset), 2);
                }
                DATA_TYPE_FLOAT64 => {
                    let raw = number.to_le_bytes();
                    std::ptr::copy_nonoverlapping(raw.as_ptr(), pointer.add(byte_offset), 8);
                }
                DATA_TYPE_INT32 => {
                    let raw = (number as i32).to_le_bytes();
                    std::ptr::copy_nonoverlapping(raw.as_ptr(), pointer.add(byte_offset), 4);
                }
                _ => {
                    let raw = (number as f32).to_le_bytes();
                    std::ptr::copy_nonoverlapping(raw.as_ptr(), pointer.add(byte_offset), 4);
                }
            }
        }
        true
    }

    pub(super) fn read_linear_f64(&self, linear_index: usize) -> Option<f64> {
        let element_offset = self.strided_offset_for_linear(linear_index)?;
        self.read_at_element(element_offset)
    }

    pub(super) fn write_linear_f64(&mut self, linear_index: usize, number: f64) -> bool {
        let Some(element_offset) = self.strided_offset_for_linear(linear_index) else {
            return false;
        };
        self.write_at_element(element_offset, number)
    }

    pub(super) fn to_f32_vec(&self) -> Vec<f32> {
        let total = self.count();
        (0..total)
            .map(|index| self.read_linear_f64(index).unwrap_or(0.0) as f32)
            .collect()
    }
}

fn half_to_float(bits: u16) -> f32 {
    let sign = ((bits >> 15) & 1) as u32;
    let exponent = ((bits >> 10) & 0x1F) as u32;
    let fraction = (bits & 0x3FF) as u32;
    if exponent == 0 {
        if fraction == 0 {
            return f32::from_bits(sign << 31);
        }
        return (if sign != 0 { -1.0 } else { 1.0 }) * (fraction as f32) * 2.0f32.powi(-24);
    }
    if exponent == 31 {
        return if fraction == 0 {
            if sign != 0 {
                f32::NEG_INFINITY
            } else {
                f32::INFINITY
            }
        } else {
            f32::NAN
        };
    }
    let out_bits = (sign << 31) | ((exponent + 112) << 23) | (fraction << 13);
    f32::from_bits(out_bits)
}

fn float_to_half(number: f32) -> u16 {
    let bits = number.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = (((bits >> 23) & 0xFF) as i32) - 127 + 15;
    let fraction = (bits & 0x7FFFFF) >> 13;
    if exponent <= 0 {
        sign
    } else if exponent >= 31 {
        sign | 0x7C00
    } else {
        sign | ((exponent as u16) << 10) | (fraction as u16)
    }
}

/// Concatenates typed `(shape, values)` tensors along an arbitrary signed `axis`.
pub(super) fn concatenate_records(
    sources: &[(Vec<usize>, Vec<f32>)],
    axis: isize,
    data_type: isize,
) -> Option<MultiArrayData> {
    let element_bytes = element_size_for(data_type)?;
    let rank = sources.first()?.0.len();
    if rank == 0 || rank > MAX_RANK {
        return None;
    }
    let resolved_axis = if axis < 0 {
        let shifted = rank as isize + axis;
        if shifted < 0 || shifted >= rank as isize {
            return None;
        }
        shifted as usize
    } else if (axis as usize) < rank {
        axis as usize
    } else {
        return None;
    };
    let mut out_shape = sources[0].0.clone();
    let mut axis_sum = 0usize;
    for (shape, _) in sources {
        if shape.len() != rank {
            return None;
        }
        for dimension in 0..rank {
            if dimension != resolved_axis && shape[dimension] != out_shape[dimension] {
                return None;
            }
        }
        axis_sum = axis_sum.checked_add(shape[resolved_axis])?;
    }
    out_shape[resolved_axis] = axis_sum;
    let total_elements = checked_shape_count(&out_shape)?;
    let strides = checked_strides(&out_shape)?;
    let bytes = allocate_zeroed_bytes(total_elements, element_bytes)?;
    let outer: usize = out_shape[..resolved_axis].iter().copied().product();
    let inner: usize = out_shape[resolved_axis + 1..].iter().copied().product();
    let byte_capacity = bytes.len();
    let mut record = MultiArrayData {
        shape: out_shape,
        strides,
        data_type,
        bytes,
        external_pointer: std::ptr::null_mut(),
        byte_capacity,
        deallocator: 0,
        pixel_buffer: 0,
    };
    let mut out_linear = 0usize;
    for outer_index in 0..outer {
        for (shape, values) in sources {
            let chunk = shape[resolved_axis].saturating_mul(inner);
            let start = outer_index.saturating_mul(chunk);
            if let Some(slice) = values.get(start..start + chunk) {
                for &val in slice {
                    record.write_linear_f64(out_linear, val as f64);
                    out_linear += 1;
                }
            }
        }
    }
    Some(record)
}
