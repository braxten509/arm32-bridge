//! Apple `Accelerate` vImage operations on 8-bit four-channel pictures.
//!
//! Used by `super::accelerate::register`. Uses `super::accelerate_images` for the buffer
//! layout, flags and error numbers, and `loader::symbols`.
//!
//! Main parts, in order: `register`, the reflect, matrix-multiply and box-convolve entry
//! points, and private buffer, edge and running-sum helpers.

use std::borrow::Cow;

use super::accelerate_images::{
    VImageBuffer, BACKGROUND_COLOR_FILL, COPY_IN_PLACE, EDGE_EXTEND, GET_TEMP_BUFFER_SIZE, INVALID_EDGE_STYLE,
    INVALID_KERNEL_SIZE, INVALID_OFFSET_X, INVALID_OFFSET_Y, INVALID_PARAMETER, INVALID_ROW_BYTES, KNOWN_FLAGS,
    LEAVE_ALPHA_UNCHANGED, NO_ERROR, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT, TRUNCATE_KERNEL, UNKNOWN_FLAGS_BIT,
};
use crate::loader::symbols::Registry;

/// Bytes in one `Pixel_8888`.
const CHANNELS: usize = 4;
/// Largest box side whose row sums still fit 32 bits.
const LARGEST_KERNEL: u32 = u32::MAX / 255;

/// Registers the vImage pixel operations.
pub(super) fn register(registry: &mut Registry) {
    registry.function("vImageHorizontalReflect_ARGB8888", horizontal_reflect as usize);
    registry.function("vImageVerticalReflect_ARGB8888", vertical_reflect as usize);
    registry.function("vImageMatrixMultiply_ARGB8888", matrix_multiply as usize);
    registry.function("vImageBoxConvolve_ARGB8888", box_convolve as usize);
}

extern "C" fn horizontal_reflect(source: *const VImageBuffer, target: *const VImageBuffer, flags: u32) -> isize {
    per_row(source, target, flags, |input, output, row, _| {
        for (from, to) in input
            .row(row)
            .chunks_exact(CHANNELS)
            .rev()
            .zip(output.chunks_exact_mut(CHANNELS))
        {
            to.copy_from_slice(from);
        }
    })
}

extern "C" fn vertical_reflect(source: *const VImageBuffer, target: *const VImageBuffer, flags: u32) -> isize {
    per_row(source, target, flags, |input, output, row, height| {
        output.copy_from_slice(input.row(height - 1 - row));
    })
}

/// `result[j] = (sum over i of (pixel[i] + pre[i]) * matrix[i * 4 + j] + post[j]) / divisor`,
/// held to `0..=255`.
extern "C" fn matrix_multiply(
    source: *const VImageBuffer,
    target: *const VImageBuffer,
    matrix: *const i16,
    divisor: i32,
    pre_bias: *const i16,
    post_bias: *const i32,
    flags: u32,
) -> isize {
    if matrix.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    if divisor == 0 {
        return INVALID_PARAMETER;
    }
    let matrix = unsafe { std::ptr::read_unaligned(matrix as *const [i16; 16]) };
    let pre = if pre_bias.is_null() {
        [0i16; CHANNELS]
    } else {
        unsafe { std::ptr::read_unaligned(pre_bias as *const [i16; CHANNELS]) }
    };
    let post = if post_bias.is_null() {
        [0i32; CHANNELS]
    } else {
        unsafe { std::ptr::read_unaligned(post_bias as *const [i32; CHANNELS]) }
    };
    per_row(source, target, flags, |input, output, row, _| {
        for (from, to) in input
            .row(row)
            .chunks_exact(CHANNELS)
            .zip(output.chunks_exact_mut(CHANNELS))
        {
            let biased: [i64; CHANNELS] = std::array::from_fn(|i| from[i] as i64 + pre[i] as i64);
            for (j, byte) in to.iter_mut().enumerate() {
                let sum: i64 = (0..CHANNELS).map(|i| biased[i] * matrix[i * CHANNELS + j] as i64).sum();
                *byte = ((sum + post[j] as i64) / divisor as i64).clamp(0, 255) as u8;
            }
        }
    })
}

extern "C" fn box_convolve(
    source: *const VImageBuffer,
    target: *const VImageBuffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel_height: u32,
    kernel_width: u32,
    background: *const u8,
    flags: u32,
) -> isize {
    if flags & !KNOWN_FLAGS != 0 {
        return UNKNOWN_FLAGS_BIT;
    }
    if kernel_width.is_multiple_of(2)
        || kernel_height.is_multiple_of(2)
        || kernel_width > LARGEST_KERNEL
        || kernel_height > LARGEST_KERNEL
    {
        return INVALID_KERNEL_SIZE;
    }
    // The working memory is our own; the size asked for only has to be allocatable.
    // Callers commonly query this size before allocating buffer data pointers.
    if flags & GET_TEMP_BUFFER_SIZE != 0 {
        if source.is_null() || target.is_null() {
            return NULL_POINTER_ARGUMENT;
        }
        let target_width = unsafe { (*target).width };
        return ((target_width + kernel_width as usize) * CHANNELS * 4) as isize;
    }
    let (source, target) = match buffers(source, target) {
        Ok(pair) => pair,
        Err(error) => return error,
    };
    let edges = flags & (COPY_IN_PLACE | BACKGROUND_COLOR_FILL | EDGE_EXTEND | TRUNCATE_KERNEL);
    if edges.count_ones() != 1 {
        return INVALID_EDGE_STYLE;
    }
    if offset_x >= source.width {
        return INVALID_OFFSET_X;
    }
    if offset_y >= source.height {
        return INVALID_OFFSET_Y;
    }
    if target.width > source.width - offset_x || target.height > source.height - offset_y {
        return ROI_LARGER_THAN_INPUT;
    }
    if edges == BACKGROUND_COLOR_FILL && background.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    if target.width == 0 || target.height == 0 {
        return NO_ERROR;
    }
    let fill = if edges == BACKGROUND_COLOR_FILL {
        unsafe { std::ptr::read_unaligned(background as *const [u8; CHANNELS]) }
    } else {
        [0; CHANNELS]
    };
    let pixels = Picture {
        data: snapshot(source, target),
        row_bytes: source.row_bytes,
        width: source.width,
        height: source.height,
        edges,
        fill,
    };
    let (radius_x, radius_y) = (kernel_width as isize / 2, kernel_height as isize / 2);
    let span = |center: usize, radius: isize, length: usize| {
        let center = center as isize;
        if edges == TRUNCATE_KERNEL {
            ((center + radius).min(length as isize - 1) - (center - radius).max(0) + 1) as u64
        } else {
            radius as u64 * 2 + 1
        }
    };
    // Running column sums of the row sums, moved down one row at a time.
    let mut columns = vec![0u64; target.width * CHANNELS];
    let mut row_sums = vec![0u32; target.width * CHANNELS];
    let mut add = |virtual_row: isize, columns: &mut [u64], leaving: bool| {
        if !pixels.row_sums(virtual_row, offset_x, radius_x, &mut row_sums) {
            return;
        }
        for (column, &sum) in columns.iter_mut().zip(&row_sums) {
            if leaving {
                *column -= sum as u64;
            } else {
                *column += sum as u64;
            }
        }
    };
    let first = offset_y as isize;
    for row in first - radius_y..=first + radius_y {
        add(row, &mut columns, false);
    }
    for y in 0..target.height {
        let center_y = offset_y + y;
        if y > 0 {
            add(center_y as isize - radius_y - 1, &mut columns, true);
            add(center_y as isize + radius_y, &mut columns, false);
        }
        let rows = span(center_y, radius_y, source.height);
        let output = unsafe { row_of(target, y) };
        for (x, to) in output.chunks_exact_mut(CHANNELS).enumerate() {
            let center_x = offset_x + x;
            let inside = center_x as isize >= radius_x
                && center_x as isize + radius_x < source.width as isize
                && center_y as isize >= radius_y
                && center_y as isize + radius_y < source.height as isize;
            let original = pixels.pixel(center_x, center_y);
            if edges == COPY_IN_PLACE && !inside {
                to.copy_from_slice(original);
                continue;
            }
            let count = span(center_x, radius_x, source.width) * rows;
            for (channel, byte) in to.iter_mut().enumerate() {
                *byte = ((columns[x * CHANNELS + channel] + count / 2) / count) as u8;
            }
            if flags & LEAVE_ALPHA_UNCHANGED != 0 {
                to[0] = original[0];
            }
        }
    }
    NO_ERROR
}

/// The source of a convolution and how it continues past its edges.
struct Picture<'a> {
    data: Cow<'a, [u8]>,
    row_bytes: usize,
    width: usize,
    height: usize,
    edges: u32,
    fill: [u8; CHANNELS],
}

impl Picture<'_> {
    fn pixel(&self, x: usize, y: usize) -> &[u8] {
        &self.data[y * self.row_bytes + x * CHANNELS..][..CHANNELS]
    }

    /// Fills `sums` with the horizontal box sums of one row, starting at column `first`.
    ///
    /// Rows outside the picture follow the edge style; `false` means the row adds nothing.
    fn row_sums(&self, row: isize, first: usize, radius: isize, sums: &mut [u32]) -> bool {
        let outside = row < 0 || row >= self.height as isize;
        if outside && self.edges == TRUNCATE_KERNEL {
            return false;
        }
        let filled_row = outside && self.edges == BACKGROUND_COLOR_FILL;
        let row = row.clamp(0, self.height as isize - 1) as usize;
        let at = |x: isize| -> [u8; CHANNELS] {
            let outside = x < 0 || x >= self.width as isize;
            if filled_row || (outside && self.edges == BACKGROUND_COLOR_FILL) {
                self.fill
            } else if outside && self.edges == TRUNCATE_KERNEL {
                [0; CHANNELS]
            } else {
                let x = x.clamp(0, self.width as isize - 1) as usize;
                let mut pixel = [0; CHANNELS];
                pixel.copy_from_slice(self.pixel(x, row));
                pixel
            }
        };
        let first = first as isize;
        let mut running = [0u32; CHANNELS];
        for x in first - radius..=first + radius {
            for (sum, byte) in running.iter_mut().zip(at(x)) {
                *sum += byte as u32;
            }
        }
        for (index, target) in sums.chunks_exact_mut(CHANNELS).enumerate() {
            if index > 0 {
                let center = first + index as isize;
                let (entering, leaving) = (at(center + radius), at(center - radius - 1));
                for channel in 0..CHANNELS {
                    running[channel] = running[channel] + entering[channel] as u32 - leaving[channel] as u32;
                }
            }
            target.copy_from_slice(&running);
        }
        true
    }
}

/// Checks a source and destination pair of four-channel buffers.
fn buffers<'a>(
    source: *const VImageBuffer,
    target: *const VImageBuffer,
) -> Result<(&'a VImageBuffer, &'a VImageBuffer), isize> {
    if source.is_null() || target.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let (source, target) = unsafe { (&*source, &*target) };
    if source.data.is_null() || target.data.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    for buffer in [source, target] {
        let packed = buffer.width.checked_mul(CHANNELS);
        if packed.is_none_or(|packed| buffer.row_bytes < packed) {
            return Err(INVALID_ROW_BYTES);
        }
    }
    Ok((source, target))
}

/// The source's bytes, copied first when the destination shares its memory.
fn snapshot<'a>(source: &'a VImageBuffer, target: &VImageBuffer) -> Cow<'a, [u8]> {
    let extent = |buffer: &VImageBuffer| match buffer.height {
        0 => 0,
        height => (height - 1) * buffer.row_bytes + buffer.width * CHANNELS,
    };
    let bytes = unsafe { std::slice::from_raw_parts(source.data, extent(source)) };
    let (start, other) = (source.data as usize, target.data as usize);
    if start < other + extent(target) && other < start + extent(source) {
        Cow::Owned(bytes.to_vec())
    } else {
        Cow::Borrowed(bytes)
    }
}

/// The packed pixels of one destination row.
unsafe fn row_of<'a>(buffer: &VImageBuffer, row: usize) -> &'a mut [u8] {
    std::slice::from_raw_parts_mut(buffer.data.add(row * buffer.row_bytes), buffer.width * CHANNELS)
}

/// Borrowed or copied source pixels indexed one destination-width row at a time.
struct SourceRows<'a> {
    bytes: &'a [u8],
    row_bytes: usize,
    width_bytes: usize,
}

impl SourceRows<'_> {
    fn row(&self, index: usize) -> &[u8] {
        &self.bytes[index * self.row_bytes..][..self.width_bytes]
    }
}

/// Runs `work` for every destination row over the same-sized corner of the source.
///
/// `work` gets the source rows, the destination row, its index and the row count.
fn per_row(
    source: *const VImageBuffer,
    target: *const VImageBuffer,
    flags: u32,
    work: impl Fn(&SourceRows<'_>, &mut [u8], usize, usize),
) -> isize {
    if flags & !KNOWN_FLAGS != 0 {
        return UNKNOWN_FLAGS_BIT;
    }
    if flags & GET_TEMP_BUFFER_SIZE != 0 {
        return 0;
    }
    let (source, target) = match buffers(source, target) {
        Ok(pair) => pair,
        Err(error) => return error,
    };
    if target.width > source.width || target.height > source.height {
        return ROI_LARGER_THAN_INPUT;
    }
    if target.width == 0 || target.height == 0 {
        return NO_ERROR;
    }
    let bytes = snapshot(source, target);
    let input = SourceRows {
        bytes: &bytes,
        row_bytes: source.row_bytes,
        width_bytes: target.width * CHANNELS,
    };
    for row in 0..target.height {
        work(&input, unsafe { row_of(target, row) }, row, target.height);
    }
    NO_ERROR
}
