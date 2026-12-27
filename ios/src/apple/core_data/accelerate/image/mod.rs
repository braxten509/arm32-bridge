//! vImage: the buffers, error numbers, flags and pixel loops every image operation shares.
//!
//! Used by `super::register` and every file of `image`. Uses `apple_system::heap` and `loader::symbols`.
//!
//! An 8888 pixel is A, R, G, B in memory unless a name says otherwise.
//!
//! Main parts, in order: the submodules, errors and flags, `Buffer`, the sample types, the pixel loops,
//! owned `Plane`s for the filters, and `register`.

mod alpha;
mod channels;
mod color_management;
mod convert_depth;
mod convert_dithered;
mod convert_packed;
mod convert_planar;
mod convert_ycbcr;
mod converter;
mod converter_formats;
mod convolution;
mod convolution_job;
mod core_graphics;
mod core_video;
mod geometry;
mod handles;
mod histogram;
mod matrix_transform;
mod morphology;
mod resampling;
mod shearing;
mod sides;
mod tables;
mod tone;
mod ycbcr;

pub use tables::table_channels;

use crate::loader::symbols::Registry;

pub(super) const NO_ERROR: isize = 0;
pub(super) const ROI_LARGER_THAN_INPUT: isize = -21766;
pub(super) const INVALID_KERNEL_SIZE: isize = -21767;
pub(super) const INVALID_EDGE_STYLE: isize = -21768;
pub(super) const INVALID_OFFSET_X: isize = -21769;
pub(super) const INVALID_OFFSET_Y: isize = -21770;
pub(super) const MEMORY_ALLOCATION_ERROR: isize = -21771;
pub(super) const NULL_POINTER_ARGUMENT: isize = -21772;
pub(super) const INVALID_PARAMETER: isize = -21773;
pub(super) const UNKNOWN_FLAGS_BIT: isize = -21775;
pub(super) const INVALID_ROW_BYTES: isize = -21777;
pub(super) const INVALID_IMAGE_FORMAT: isize = -21778;
pub(super) const OUT_OF_PLACE_REQUIRED: isize = -21780;
pub(super) const INVALID_IMAGE_OBJECT: isize = -21781;
pub(super) const INVALID_CV_IMAGE_FORMAT: isize = -21782;
pub(super) const UNSUPPORTED_CONVERSION: isize = -21783;

pub(super) const LEAVE_ALPHA_UNCHANGED: u32 = 1;
pub(super) const COPY_IN_PLACE: u32 = 2;
pub(super) const BACKGROUND_COLOR_FILL: u32 = 4;
pub(super) const EDGE_EXTEND: u32 = 8;
pub(super) const HIGH_QUALITY_RESAMPLING: u32 = 32;
pub(super) const TRUNCATE_KERNEL: u32 = 64;
pub(super) const GET_TEMP_BUFFER_SIZE: u32 = 128;
pub(super) const NO_ALLOCATE: u32 = 512;
/// Every `kvImage*` flag bit Apple defines (no-op ones such as `kvImageDoNotTile` included).
pub(super) const KNOWN_FLAGS: u32 = 0x1FFF;

/// Apple's `vImage_Buffer`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Buffer {
    pub(super) data: *mut u8,
    pub(super) height: usize,
    pub(super) width: usize,
    pub(super) row_bytes: usize,
}

impl Buffer {
    /// The buffer behind a pointer, checked for pixels of `size` bytes.
    pub(super) unsafe fn read(buffer: *const Buffer, size: usize) -> Result<Buffer, isize> {
        if buffer.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let buffer = buffer.read_unaligned();
        if buffer.data.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let packed = buffer.width.checked_mul(size).ok_or(INVALID_ROW_BYTES)?;
        if buffer.row_bytes < packed {
            return Err(INVALID_ROW_BYTES);
        }
        Ok(buffer)
    }

    #[inline(always)]
    pub(super) unsafe fn row(&self, y: usize) -> *mut u8 {
        self.data.add(y * self.row_bytes)
    }

    #[inline(always)]
    pub(super) unsafe fn get<P: Copy>(&self, x: usize, y: usize) -> P {
        self.row(y).cast::<P>().add(x).read_unaligned()
    }

    #[inline(always)]
    pub(super) unsafe fn set<P: Copy>(&self, x: usize, y: usize, value: P) {
        self.row(y).cast::<P>().add(x).write_unaligned(value);
    }

    /// Whether the two buffers' memory overlaps, for pixels of the given sizes.
    pub(super) fn overlaps(&self, other: &Buffer) -> bool {
        let end = |buffer: &Buffer| buffer.data as usize + buffer.height * buffer.row_bytes;
        (self.data as usize) < end(other) && (other.data as usize) < end(self)
    }
}

/// Checks flags and answers the common early exits: unknown bits, and the temporary size question.
pub(super) fn early(flags: u32) -> Option<isize> {
    if flags & !KNOWN_FLAGS != 0 {
        return Some(UNKNOWN_FLAGS_BIT);
    }
    // These operations bring their own working memory.
    (flags & GET_TEMP_BUFFER_SIZE != 0).then_some(0)
}

/// The status of work written with `?`.
pub(super) fn status(flags: u32, work: impl FnOnce() -> Result<(), isize>) -> isize {
    match early(flags) {
        Some(answer) => answer,
        None => work().err().unwrap_or(NO_ERROR),
    }
}

/// A half precision float, as its bits.
#[derive(Clone, Copy, Default)]
#[repr(transparent)]
pub(super) struct Half(pub(super) u16);

impl Half {
    pub(super) fn single(self) -> f32 {
        let bits = u32::from(self.0);
        let sign = (bits & 0x8000) << 16;
        let exponent = (bits >> 10) & 0x1F;
        let fraction = bits & 0x3FF;
        match exponent {
            // A subnormal half: its fraction counts units of 2^-24.
            0 => {
                let value = fraction as f32 * (1.0 / 16_777_216.0);
                f32::from_bits(value.to_bits() | sign)
            }
            31 => f32::from_bits(sign | 0x7F80_0000 | (fraction << 13)),
            _ => f32::from_bits(sign | ((exponent + 112) << 23) | (fraction << 13)),
        }
    }

    pub(super) fn from_single(value: f32) -> Half {
        let bits = value.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let magnitude = bits & 0x7FFF_FFFF;
        if magnitude > 0x7F80_0000 {
            return Half(sign | 0x7E00);
        }
        // 65520 and above rounds to infinity.
        if magnitude >= 0x477F_F000 {
            return Half(sign | 0x7C00);
        }
        if magnitude < 0x3880_0000 {
            let units = (f32::from_bits(magnitude) * 16_777_216.0).round_ties_even();
            return Half(sign | units as u16);
        }
        let rounded = magnitude + 0x0FFF + ((magnitude >> 13) & 1);
        Half(sign | ((rounded - 0x3800_0000) >> 13) as u16)
    }
}

/// One channel value of any buffer kind, read and written as a float in the channel's own units.
pub(super) trait Sample: Copy + Default + 'static {
    fn value(self) -> f32;
    /// Rounded and held to the type's range.
    fn from_value(value: f32) -> Self;
}

impl Sample for u8 {
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
    #[inline(always)]
    fn from_value(value: f32) -> u8 {
        (value + 0.5) as u8
    }
}

impl Sample for u16 {
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
    #[inline(always)]
    fn from_value(value: f32) -> u16 {
        (value + 0.5) as u16
    }
}

impl Sample for i16 {
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
    #[inline(always)]
    fn from_value(value: f32) -> i16 {
        value.round() as i16
    }
}

impl Sample for f32 {
    #[inline(always)]
    fn value(self) -> f32 {
        self
    }
    #[inline(always)]
    fn from_value(value: f32) -> f32 {
        value
    }
}

impl Sample for Half {
    #[inline(always)]
    fn value(self) -> f32 {
        self.single()
    }
    #[inline(always)]
    fn from_value(value: f32) -> Half {
        Half::from_single(value)
    }
}

/// `target(x, y) = work(source(x, y))` over the target's size.
pub(super) unsafe fn map_pixels<P: Copy, Q: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
    work: impl Fn(P) -> Q,
) -> isize {
    status(flags, || {
        let source = Buffer::read(source, size_of::<P>())?;
        let target = Buffer::read(target, size_of::<Q>())?;
        if target.width > source.width || target.height > source.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        for y in 0..target.height {
            for x in 0..target.width {
                target.set(x, y, work(source.get(x, y)));
            }
        }
        Ok(())
    })
}

/// The source, copied into `copy` first when writing the destination would spoil it.
///
/// `packed` is the bytes a row's pixels take, so nothing past the last row is read.
pub(super) unsafe fn detached(source: Buffer, target: &Buffer, packed: usize, copy: &mut Vec<u8>) -> Buffer {
    if source.height == 0 || !source.overlaps(target) {
        return source;
    }
    let length = (source.height - 1) * source.row_bytes + packed;
    *copy = std::slice::from_raw_parts(source.data, length).to_vec();
    Buffer {
        data: copy.as_mut_ptr(),
        ..source
    }
}

/// Splits one interleaved source into `N` planes, or merges `N` planes into one.
pub(super) unsafe fn read_planes<const COUNT: usize>(
    buffers: [*const Buffer; COUNT],
    size: usize,
    width: usize,
    height: usize,
) -> Result<[Buffer; COUNT], isize> {
    let mut planes = [Buffer {
        data: std::ptr::null_mut(),
        height: 0,
        width: 0,
        row_bytes: 0,
    }; COUNT];
    for (plane, buffer) in planes.iter_mut().zip(buffers) {
        *plane = Buffer::read(buffer, size)?;
        if plane.width < width || plane.height < height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
    }
    Ok(planes)
}

/// An image copied into floats, `channels` values per pixel.
pub(super) struct Plane {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) channels: usize,
    pub(super) values: Vec<f32>,
}

impl Plane {
    pub(super) fn zero(width: usize, height: usize, channels: usize) -> Plane {
        Plane {
            width,
            height,
            channels,
            values: vec![0.0; width * height * channels],
        }
    }

    pub(super) unsafe fn read<S: Sample>(buffer: &Buffer, channels: usize) -> Plane {
        let mut plane = Plane::zero(buffer.width, buffer.height, channels);
        let line = buffer.width * channels;
        for y in 0..buffer.height {
            let row = buffer.row(y).cast::<S>();
            for (index, value) in plane.values[y * line..][..line].iter_mut().enumerate() {
                *value = row.add(index).read_unaligned().value();
            }
        }
        plane
    }

    pub(super) unsafe fn write<S: Sample>(&self, buffer: &Buffer) {
        let line = self.width * self.channels;
        for y in 0..self.height.min(buffer.height) {
            let row = buffer.row(y).cast::<S>();
            for (index, &value) in self.values[y * line..][..line.min(buffer.width * self.channels)]
                .iter()
                .enumerate()
            {
                row.add(index).write_unaligned(S::from_value(value));
            }
        }
    }

    #[inline(always)]
    pub(super) fn pixel(&self, x: usize, y: usize) -> &[f32] {
        &self.values[(y * self.width + x) * self.channels..][..self.channels]
    }

    #[inline(always)]
    pub(super) fn pixel_mut(&mut self, x: usize, y: usize) -> &mut [f32] {
        &mut self.values[(y * self.width + x) * self.channels..][..self.channels]
    }
}

/// Registers every vImage function.
pub(super) fn register(registry: &mut Registry) {
    core_graphics::register(registry);
    core_video::register(registry);
    converter::register(registry);
    channels::register(registry);
    convert_depth::register(registry);
    convert_planar::register(registry);
    convert_packed::register(registry);
    convert_dithered::register(registry);
    convert_ycbcr::register(registry);
    alpha::register(registry);
    geometry::register(registry);
    resampling::register(registry);
    convolution::register(registry);
    morphology::register(registry);
    histogram::register(registry);
    matrix_transform::register(registry);
    tables::register(registry);
    tone::register(registry);
}
