//! Apple `Accelerate` vImage buffers: allocation and the bridge to and from `CGImage`.
//!
//! Used by `super::accelerate::register`; `super::accelerate_image_filters` shares the buffer
//! layout and error numbers. Uses `apple::graphics::drawing` for pixel layouts and images,
//! `apple_system::heap` so the game can `free` what is allocated here, and `loader::symbols`.
//!
//! Main parts, in order: error and flag constants, `VImageBuffer` and `CgImageFormat` layouts,
//! `register`, the three C entry points, and private conversion helpers.

use crate::apple::graphics::drawing::{
    image_bitmap, layout, make_image, set_image_release, space_object, space_of, Bitmap, Space, ALPHA_LAST, ALPHA_MASK,
    ALPHA_ONLY,
};
use crate::apple_objects::runtime::Id;
use crate::apple_system::heap;
use crate::loader::symbols::Registry;

pub(super) const NO_ERROR: isize = 0;
pub(super) const ROI_LARGER_THAN_INPUT: isize = -21766;
pub(super) const INVALID_KERNEL_SIZE: isize = -21767;
pub(super) const INVALID_EDGE_STYLE: isize = -21768;
pub(super) const INVALID_OFFSET_X: isize = -21769;
pub(super) const INVALID_OFFSET_Y: isize = -21770;
const MEMORY_ALLOCATION_ERROR: isize = -21771;
pub(super) const NULL_POINTER_ARGUMENT: isize = -21772;
pub(super) const INVALID_PARAMETER: isize = -21773;
pub(super) const UNKNOWN_FLAGS_BIT: isize = -21775;
pub(super) const INVALID_ROW_BYTES: isize = -21777;
const INVALID_IMAGE_FORMAT: isize = -21778;

pub(super) const LEAVE_ALPHA_UNCHANGED: u32 = 1;
pub(super) const COPY_IN_PLACE: u32 = 2;
pub(super) const BACKGROUND_COLOR_FILL: u32 = 4;
pub(super) const EDGE_EXTEND: u32 = 8;
pub(super) const TRUNCATE_KERNEL: u32 = 64;
pub(super) const GET_TEMP_BUFFER_SIZE: u32 = 128;
const NO_ALLOCATE: u32 = 512;
/// Every `kvImage*` flag bit Apple defines (no-op ones such as `kvImageDoNotTile` included).
pub(super) const KNOWN_FLAGS: u32 = 0x7FF;
/// Row and allocation alignment of the buffers made here.
const BUFFER_ALIGNMENT: usize = 16;

/// Apple's `vImage_Buffer`.
#[repr(C)]
pub(super) struct VImageBuffer {
    pub(super) data: *mut u8,
    pub(super) height: usize,
    pub(super) width: usize,
    pub(super) row_bytes: usize,
}

/// Apple's `vImage_CGImageFormat`.
#[repr(C)]
struct CgImageFormat {
    bits_per_component: u32,
    bits_per_pixel: u32,
    color_space: Id,
    bitmap_info: u32,
    version: u32,
    decode: *const f64,
    rendering_intent: i32,
}

type ReleaseCallback = extern "C" fn(usize, *mut u8);

/// Registers the vImage buffer and `CGImage` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("vImageBuffer_Init", buffer_init as usize);
    registry.function("vImageBuffer_InitWithCGImage", buffer_init_with_image as usize);
    registry.function("vImageCreateCGImageFromBuffer", create_image_from_buffer as usize);
}

extern "C" fn buffer_init(
    buffer: *mut VImageBuffer,
    height: usize,
    width: usize,
    pixel_bits: u32,
    flags: u32,
) -> isize {
    if buffer.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    if flags & !KNOWN_FLAGS != 0 {
        return UNKNOWN_FLAGS_BIT;
    }
    let buffer = unsafe { &mut *buffer };
    let Some(row_bytes) = aligned_row_bytes(width, pixel_bits as usize) else {
        return MEMORY_ALLOCATION_ERROR;
    };
    (buffer.height, buffer.width, buffer.row_bytes) = (height, width, row_bytes);
    // Without allocating, the answer is the alignment the caller should allocate with.
    if flags & NO_ALLOCATE != 0 {
        return BUFFER_ALIGNMENT as isize;
    }
    buffer.data = allocate(row_bytes, height);
    if buffer.data.is_null() {
        MEMORY_ALLOCATION_ERROR
    } else {
        NO_ERROR
    }
}

/// Converts a `CGImage` into the pixel format the caller asks for.
///
/// A format left at zero bits takes the picture's own layout. Pictures with transparency
/// converted to a format without it are laid over `background` (black when null).
extern "C" fn buffer_init_with_image(
    buffer: *mut VImageBuffer,
    format: *mut CgImageFormat,
    background: *const f64,
    picture: Id,
    flags: u32,
) -> isize {
    if buffer.is_null() || format.is_null() || picture == 0 {
        return NULL_POINTER_ARGUMENT;
    }
    if flags & !KNOWN_FLAGS != 0 {
        return UNKNOWN_FLAGS_BIT;
    }
    let (buffer, format) = unsafe { (&mut *buffer, &mut *format) };
    let Some(source) = image_bitmap(picture) else {
        return INVALID_PARAMETER;
    };
    let source = source.unindexed().map(std::sync::Arc::new).unwrap_or(source);
    let blank = format.bits_per_component == 0 && format.bits_per_pixel == 0;
    if blank {
        format.bits_per_component = 8;
        format.bits_per_pixel = source.bits_per_pixel as u32;
        format.bitmap_info = source.info;
        if format.color_space == 0 {
            format.color_space = space_object(source.space);
        }
    }
    let space = format_space(format, if blank { source.space } else { Space::Rgb });
    let (Some(from), Some(to)) = (
        source.layout(),
        layout(
            space,
            format.bits_per_component as usize,
            format.bits_per_pixel as usize,
            format.bitmap_info,
        ),
    ) else {
        return INVALID_IMAGE_FORMAT;
    };
    if !identity_decode(format, space) {
        return INVALID_IMAGE_FORMAT;
    }
    let Some(packed) = source.width.checked_mul(to.bytes) else {
        return MEMORY_ALLOCATION_ERROR;
    };
    if flags & NO_ALLOCATE != 0 {
        if buffer.data.is_null() {
            return NULL_POINTER_ARGUMENT;
        }
        if buffer.width < source.width || buffer.height < source.height {
            return ROI_LARGER_THAN_INPUT;
        }
        if buffer.row_bytes < packed {
            return INVALID_ROW_BYTES;
        }
    } else {
        let Some(row_bytes) = aligned_row_bytes(source.width, to.bytes * 8) else {
            return MEMORY_ALLOCATION_ERROR;
        };
        let data = allocate(row_bytes, source.height);
        if data.is_null() {
            return MEMORY_ALLOCATION_ERROR;
        }
        (buffer.data, buffer.row_bytes) = (data, row_bytes);
    }
    (buffer.width, buffer.height) = (source.width, source.height);
    // Straight-alpha targets and identical layouts keep their bytes exactly.
    let same = from == to && format.bitmap_info & ALPHA_MASK == source.info & ALPHA_MASK;
    let under = background_color(background, space);
    for row in 0..source.height {
        let input = &source.data[row * source.bytes_per_row..][..source.width * from.bytes];
        let output = unsafe { std::slice::from_raw_parts_mut(buffer.data.add(row * buffer.row_bytes), packed) };
        if same {
            output.copy_from_slice(input);
            continue;
        }
        for (pixel, target) in input.chunks_exact(from.bytes).zip(output.chunks_exact_mut(to.bytes)) {
            let mut color = from.read(pixel);
            if !to.has_alpha() {
                let keep = 1.0 - color[3];
                for (channel, behind) in color.iter_mut().zip(under) {
                    *channel += behind * keep;
                }
                color[3] = 1.0;
            }
            to.write(target, color);
        }
    }
    NO_ERROR
}

/// Makes a `CGImage` holding a copy of the buffer's pixels.
///
/// With `kvImageNoAllocate` the picture also takes over the buffer's memory: the callback (or
/// `free` when there is none) runs when the picture's last reference goes.
extern "C" fn create_image_from_buffer(
    buffer: *const VImageBuffer,
    format: *const CgImageFormat,
    callback: Option<ReleaseCallback>,
    user_data: usize,
    flags: u32,
    error: *mut isize,
) -> Id {
    let (status, picture) = match unsafe { image_from_buffer(buffer, format, flags) } {
        Ok(picture) => (NO_ERROR, picture),
        Err(status) => (status, 0),
    };
    if !error.is_null() {
        unsafe { *error = status };
    }
    if picture != 0 && flags & NO_ALLOCATE != 0 {
        let data = unsafe { (*buffer).data } as usize;
        set_image_release(
            picture,
            Box::new(move || match callback {
                Some(callback) => callback(user_data, data as *mut u8),
                None => heap::free(data as *mut libc::c_void),
            }),
        );
    }
    picture
}

unsafe fn image_from_buffer(
    buffer: *const VImageBuffer,
    format: *const CgImageFormat,
    flags: u32,
) -> Result<Id, isize> {
    if buffer.is_null() || format.is_null() || (*buffer).data.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    if flags & !KNOWN_FLAGS != 0 {
        return Err(UNKNOWN_FLAGS_BIT);
    }
    let (buffer, format) = (&*buffer, &*format);
    let space = format_space(format, Space::Rgb);
    let info = format.bitmap_info;
    let Some(pixel) = layout(
        space,
        format.bits_per_component as usize,
        format.bits_per_pixel as usize,
        info,
    ) else {
        return Err(INVALID_IMAGE_FORMAT);
    };
    if !identity_decode(format, space) {
        return Err(INVALID_IMAGE_FORMAT);
    }
    if buffer.width == 0 || buffer.height == 0 {
        return Err(INVALID_PARAMETER);
    }
    let packed = buffer.width.checked_mul(pixel.bytes).ok_or(INVALID_PARAMETER)?;
    if buffer.row_bytes < packed {
        return Err(INVALID_ROW_BYTES);
    }
    let total = packed.checked_mul(buffer.height).ok_or(MEMORY_ALLOCATION_ERROR)?;
    let mut data = Vec::new();
    data.try_reserve_exact(total).map_err(|_| MEMORY_ALLOCATION_ERROR)?;
    for row in 0..buffer.height {
        data.extend_from_slice(std::slice::from_raw_parts(
            buffer.data.add(row * buffer.row_bytes),
            packed,
        ));
    }
    Ok(make_image(Bitmap {
        width: buffer.width,
        height: buffer.height,
        bits_per_pixel: pixel.bytes * 8,
        bytes_per_row: packed,
        info,
        space,
        data,
    }))
}

/// The format's color space; a null one means alpha-only when `kCGImageAlphaOnly`, else `default_space`.
fn format_space(format: &CgImageFormat, default_space: Space) -> Space {
    if format.color_space != 0 {
        return space_of(format.color_space);
    }
    if format.bits_per_pixel == 8 && format.bitmap_info & ALPHA_MASK == ALPHA_ONLY {
        Space::None
    } else {
        default_space
    }
}

/// Whether the format's decode ramp leaves every component as it is (only such ramps are read).
fn identity_decode(format: &CgImageFormat, space: Space) -> bool {
    if format.decode.is_null() {
        return true;
    }
    let colors = match space {
        Space::Rgb => 3,
        Space::Gray | Space::Indexed(_) => 1,
        Space::None => 0,
    };
    let alpha = usize::from(matches!(format.bitmap_info & ALPHA_MASK, 1..=ALPHA_LAST | 4));
    let pairs = unsafe { std::slice::from_raw_parts(format.decode, (colors + alpha) * 2) };
    pairs.chunks_exact(2).all(|pair| pair == [0.0, 1.0])
}

/// The background color as red, green, blue, read in the destination's color space.
fn background_color(background: *const f64, space: Space) -> [f32; 3] {
    if background.is_null() {
        return [0.0; 3];
    }
    let read = |index: usize| unsafe { *background.add(index) } as f32;
    match space {
        Space::Rgb => [read(0), read(1), read(2)],
        Space::Gray => [read(0); 3],
        _ => [0.0; 3],
    }
}

fn aligned_row_bytes(width: usize, pixel_bits: usize) -> Option<usize> {
    width
        .checked_mul(pixel_bits)?
        .div_ceil(8)
        .checked_next_multiple_of(BUFFER_ALIGNMENT)
}

/// A block from the game's heap, which the game releases with `free`.
fn allocate(row_bytes: usize, height: usize) -> *mut u8 {
    match row_bytes.checked_mul(height) {
        Some(total) => heap::malloc(total.max(1)) as *mut u8,
        None => std::ptr::null_mut(),
    }
}
