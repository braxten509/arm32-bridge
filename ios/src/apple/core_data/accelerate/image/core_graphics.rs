//! vImage buffers: allocating them, copying them, and the bridge to and from `CGImage`.
//!
//! Used by `super::register`; `super::core_video` and `super::converter` share the allocation and the
//! image reading. Uses `apple::graphics::drawing` for images, `apple_system::heap` so the game can
//! `free` what is allocated here, `super::converter_formats` and `loader::symbols`.
//!
//! Main parts, in order: allocation, reading a picture into a buffer, making a picture from one,
//! copying and format questions, and `register`.

use super::color_management::{matched, Profile};
use super::converter_formats::{CgImageFormat, Color, Model, PixelFormat, MOST_BYTES};
use super::{
    status, Buffer, INVALID_IMAGE_FORMAT, INVALID_PARAMETER, INVALID_ROW_BYTES, KNOWN_FLAGS, MEMORY_ALLOCATION_ERROR,
    NO_ALLOCATE, NO_ERROR, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT, UNKNOWN_FLAGS_BIT,
};
use crate::apple::graphics::drawing::{
    image_bitmap, layout, make_image, set_image_release, space_object, Bitmap, Space, ALPHA_LAST,
};
use crate::apple::graphics::geometry::Size;
use crate::apple_objects::runtime::Id;
use crate::apple_system::heap;
use crate::loader::symbols::Registry;

/// Row and allocation alignment of the buffers made here.
pub(super) const BUFFER_ALIGNMENT: usize = 16;
/// The bitmap info of the 8-bit picture made from formats drawing cannot hold.
const PREMULTIPLIED_RGBA: u32 = 1;

type ReleaseCallback = extern "C" fn(usize, *mut u8);

pub(super) fn aligned_row_bytes(width: usize, pixel_bits: usize) -> Option<usize> {
    width
        .checked_mul(pixel_bits)?
        .div_ceil(8)
        .checked_next_multiple_of(BUFFER_ALIGNMENT)
}

/// A block from the game's heap, which the game releases with `free`.
pub(super) fn allocate(row_bytes: usize, height: usize) -> *mut u8 {
    match row_bytes.checked_mul(height) {
        Some(total) => heap::malloc(total.max(1)) as *mut u8,
        None => std::ptr::null_mut(),
    }
}

/// Sizes `buffer` for a picture and allocates it, unless the caller's memory is to be used.
pub(super) unsafe fn prepare(
    buffer: *mut Buffer,
    width: usize,
    height: usize,
    pixel_bits: usize,
    flags: u32,
) -> Result<Buffer, isize> {
    if buffer.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let mut made = buffer.read_unaligned();
    if flags & NO_ALLOCATE != 0 {
        let packed = width
            .checked_mul(pixel_bits)
            .ok_or(MEMORY_ALLOCATION_ERROR)?
            .div_ceil(8);
        if made.data.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        if made.width < width || made.height < height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        if made.row_bytes < packed {
            return Err(INVALID_ROW_BYTES);
        }
    } else {
        made.row_bytes = aligned_row_bytes(width, pixel_bits).ok_or(MEMORY_ALLOCATION_ERROR)?;
        made.data = allocate(made.row_bytes, height);
        if made.data.is_null() {
            return Err(MEMORY_ALLOCATION_ERROR);
        }
    }
    (made.width, made.height) = (width, height);
    buffer.write_unaligned(made);
    Ok(made)
}

extern "C" fn buffer_init(buffer: *mut Buffer, height: usize, width: usize, pixel_bits: u32, flags: u32) -> isize {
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

/// The background components a program gives, in the format's color model (black when null).
pub(super) unsafe fn background_of(background: *const f64, format: &PixelFormat) -> [f32; 4] {
    let mut color = [0.0; 4];
    if !background.is_null() {
        for (index, part) in color.iter_mut().take(format.color_count()).enumerate() {
            *part = background.add(index).read_unaligned() as f32;
        }
    }
    color
}

/// Applies a format's decode ramp to a color read from a buffer (`forward`), or undoes it.
pub(super) unsafe fn apply_decode(color: &mut Color, decode: *const f64, colors: usize, forward: bool) {
    if decode.is_null() {
        return;
    }
    for (index, part) in color.parts.iter_mut().take(colors).enumerate() {
        let low = decode.add(2 * index).read_unaligned() as f32;
        let high = decode.add(2 * index + 1).read_unaligned() as f32;
        if forward {
            *part = low + *part * (high - low);
        } else if high != low {
            *part = (*part - low) / (high - low);
        }
    }
}

/// Converts a `CGImage` into the pixel format the caller asks for.
///
/// A format left at zero bits takes the picture's own layout. Pictures with transparency
/// converted to a format without it are laid over `background` (black when null).
extern "C" fn buffer_init_with_image(
    buffer: *mut Buffer,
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
    let format = unsafe { &mut *format };
    let Some(source) = image_bitmap(picture) else {
        return INVALID_PARAMETER;
    };
    let source = source.unindexed().map(std::sync::Arc::new).unwrap_or(source);
    let Some(from) = source.layout() else {
        return INVALID_IMAGE_FORMAT;
    };
    let blank = format.bits_per_component == 0 && format.bits_per_pixel == 0;
    if blank {
        format.bits_per_component = 8;
        format.bits_per_pixel = source.bits_per_pixel as u32;
        format.bitmap_info = source.info;
    }
    if format.color_space == 0 && blank {
        format.color_space = space_object(source.space);
    }
    let Some(to) = PixelFormat::new(format) else {
        return INVALID_IMAGE_FORMAT;
    };
    let made = unsafe {
        match prepare(buffer, source.width, source.height, to.bytes * 8, flags) {
            Ok(made) => made,
            Err(error) => return error,
        }
    };
    // Identical layouts keep their bytes exactly.
    let same = blank
        || (to.is_plain()
            && format.bits_per_component == 8
            && format.bitmap_info == source.info
            && from.bytes == to.bytes);
    let under = unsafe { background_of(background, &to) };
    let source_format = PixelFormat::new(&CgImageFormat {
        bits_per_component: 8,
        bits_per_pixel: 32,
        color_space: 0,
        bitmap_info: ALPHA_LAST,
        version: 0,
        decode: std::ptr::null(),
        rendering_intent: 0,
    });
    let Some(rgba) = source_format else {
        return INVALID_IMAGE_FORMAT;
    };
    for y in 0..source.height {
        let input = &source.data[y * source.bytes_per_row..][..source.width * from.bytes];
        let output = unsafe { std::slice::from_raw_parts_mut(made.row(y), source.width * to.bytes) };
        if same {
            output.copy_from_slice(input);
            continue;
        }
        for (pixel, target) in input.chunks_exact(from.bytes).zip(output.chunks_exact_mut(to.bytes)) {
            let [red, green, blue, alpha] = from.read_straight(pixel);
            let color = Color {
                parts: [red, green, blue, 0.0],
                alpha,
            };
            let mut color = rgba.convert(color, &to, under);
            unsafe { apply_decode(&mut color, format.decode, to.color_count(), false) };
            to.encode(color, target);
        }
    }
    NO_ERROR
}

/// Makes a `CGImage` holding a copy of the buffer's pixels.
///
/// With `kvImageNoAllocate` the picture also takes over the buffer's memory: the callback (or
/// `free` when there is none) runs when the picture's last reference goes.
extern "C" fn create_image_from_buffer(
    buffer: *const Buffer,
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

unsafe fn image_from_buffer(buffer: *const Buffer, format: *const CgImageFormat, flags: u32) -> Result<Id, isize> {
    if buffer.is_null() || format.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    if flags & !KNOWN_FLAGS != 0 {
        return Err(UNKNOWN_FLAGS_BIT);
    }
    let format = &*format;
    let pixel = PixelFormat::new(format).ok_or(INVALID_IMAGE_FORMAT)?;
    let buffer = Buffer::read(buffer, pixel.bytes)?;
    if buffer.width == 0 || buffer.height == 0 {
        return Err(INVALID_PARAMETER);
    }
    picture_of(&buffer, format, &pixel)
}

/// A picture of a checked buffer, in its own layout when drawing knows it and as 8-bit RGBA otherwise.
pub(super) unsafe fn picture_of(buffer: &Buffer, format: &CgImageFormat, pixel: &PixelFormat) -> Result<Id, isize> {
    let space = match pixel.model {
        Model::Gray => Space::Gray,
        Model::Mask => Space::None,
        _ => Space::Rgb,
    };
    let own = format.decode.is_null()
        && pixel.is_plain()
        && pixel.model != Model::Cmyk
        && layout(
            space,
            format.bits_per_component as usize,
            format.bits_per_pixel as usize,
            format.bitmap_info,
        )
        .is_some();
    let (space, info, bytes) = if own {
        (space, format.bitmap_info, pixel.bytes)
    } else {
        (Space::Rgb, PREMULTIPLIED_RGBA, 4)
    };
    let packed = buffer.width.checked_mul(bytes).ok_or(INVALID_PARAMETER)?;
    let total = packed.checked_mul(buffer.height).ok_or(MEMORY_ALLOCATION_ERROR)?;
    let mut data = Vec::new();
    data.try_reserve_exact(total).map_err(|_| MEMORY_ALLOCATION_ERROR)?;
    for y in 0..buffer.height {
        let row = std::slice::from_raw_parts(buffer.row(y), buffer.width * pixel.bytes);
        if own {
            data.extend_from_slice(row);
            continue;
        }
        for source in row.chunks_exact(pixel.bytes) {
            let mut color = pixel.decode(source);
            apply_decode(&mut color, format.decode, pixel.color_count(), true);
            let drawn = (Model::Rgb, Profile::STANDARD);
            let [red, green, blue, _] = matched(color.parts, pixel.meaning(), drawn);
            for value in [red * color.alpha, green * color.alpha, blue * color.alpha, color.alpha] {
                data.push((value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
        }
    }
    Ok(make_image(Bitmap {
        width: buffer.width,
        height: buffer.height,
        bits_per_pixel: bytes * 8,
        bytes_per_row: packed,
        info,
        space,
        data,
    }))
}

extern "C" fn buffer_size(buffer: *const Buffer) -> Size {
    if buffer.is_null() {
        return Size {
            width: 0.0,
            height: 0.0,
        };
    }
    let buffer = unsafe { buffer.read_unaligned() };
    Size {
        width: buffer.width as f64,
        height: buffer.height as f64,
    }
}

/// Copies pixels of `size` bytes from one buffer to another of at most the same size.
extern "C" fn copy_buffer(source: *const Buffer, target: *const Buffer, size: usize, flags: u32) -> isize {
    status(flags, || unsafe {
        if size == 0 || size > MOST_BYTES * 8 {
            return Err(INVALID_PARAMETER);
        }
        let source = Buffer::read(source, size)?;
        let target = Buffer::read(target, size)?;
        if target.width > source.width || target.height > source.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        for y in 0..target.height {
            std::ptr::copy(source.row(y), target.row(y), target.width * size);
        }
        Ok(())
    })
}

/// The color components plus alpha a format describes.
extern "C" fn component_count(format: *const CgImageFormat) -> u32 {
    if format.is_null() {
        return 0;
    }
    PixelFormat::new(unsafe { &*format })
        .map_or(0, |pixel| (pixel.color_count() + usize::from(pixel.has_alpha())) as u32)
}

extern "C" fn formats_equal(first: *const CgImageFormat, second: *const CgImageFormat) -> u8 {
    if first.is_null() || second.is_null() {
        return 0;
    }
    let (first, second) = unsafe { (&*first, &*second) };
    let same = match (PixelFormat::new(first), PixelFormat::new(second)) {
        (Some(one), Some(two)) => one == two && first.rendering_intent == second.rendering_intent,
        _ => false,
    };
    u8::from(same)
}

/// Registers the vImage buffer and `CGImage` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("vImageBuffer_Init", buffer_init as usize);
    registry.function("vImageBuffer_InitWithCGImage", buffer_init_with_image as usize);
    registry.function("vImageCreateCGImageFromBuffer", create_image_from_buffer as usize);
    registry.function("vImageBuffer_GetSize", buffer_size as usize);
    registry.function("vImageCopyBuffer", copy_buffer as usize);
    registry.function("vImageCGImageFormat_GetComponentCount", component_count as usize);
    registry.function("vImageCGImageFormat_IsEqual", formats_equal as usize);
}
