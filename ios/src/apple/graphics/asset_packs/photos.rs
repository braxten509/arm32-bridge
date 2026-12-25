//! Packed pictures kept in a photo or graphics chip format: JPEG with an alpha beside it, HEVC, ASTC.
//!
//! JPEG and ASTC are read by the program itself. HEVC photos are read by Android's own picture reader;
//! elsewhere they are left out, and an older version of the picture in the pack is used if there is one.
//!
//! Used by `super::unpack`. Uses `super::container` number readers, `super::unpack`,
//! `crate::apple::graphics::drawing::decode` and the `texture2ddecoder` crate.
//!
//! Main parts, in order: `jpeg_with_alpha`, `astc`, `hevc`, and Android's picture reader.

use super::container::{small_u16, small_u32};
use super::unpack::{expand, whole_rows};
use crate::apple::graphics::drawing;

const COLOR_BYTES: usize = 4;

const JPEG_HEADER_BYTES: usize = 20;
const ALPHA_LENGTH_OFFSET: usize = 8;
const ALPHA_ROW_OFFSET: usize = 12;
const JPEG_LENGTH_OFFSET: usize = 16;

const PHOTO_HEADER_BYTES: usize = 8;
const CHIP_HEADER_BYTES: usize = 12;
const CHIP_SIZE_OFFSET: usize = 8;
const ASTC_HEADER_BYTES: usize = 16;
const ASTC_SMALLEST_BLOCK: usize = 4;
const ASTC_LARGEST_BLOCK: usize = 12;
const ASTC_MAGIC: usize = 0x5CA1_AB13;

/// A JPEG for the colors, already multiplied by the alpha, which is packed beside it.
pub fn jpeg_with_alpha(bytes: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let alpha_length = small_u32(bytes, ALPHA_LENGTH_OFFSET)?;
    let alpha_row = small_u32(bytes, ALPHA_ROW_OFFSET)?;
    let alpha_end = JPEG_HEADER_BYTES.checked_add(alpha_length)?;
    let jpeg = bytes.get(alpha_end..alpha_end.checked_add(small_u32(bytes, JPEG_LENGTH_OFFSET)?)?)?;
    let (photo, _) = drawing::decode(jpeg)?;
    if (photo.width, photo.height) != (width, height) {
        return None;
    }
    let mut data = photo.straight_rgba()?;
    data.chunks_exact_mut(COLOR_BYTES).for_each(|pixel| pixel.swap(0, 2));
    if alpha_length > 0 {
        if alpha_row < width {
            return None;
        }
        let alpha = expand(&bytes[JPEG_HEADER_BYTES..alpha_end], alpha_row.checked_mul(height)?)?;
        for (row, pixels) in data.chunks_exact_mut(width * COLOR_BYTES).enumerate() {
            let alphas = alpha.get(row * alpha_row..row * alpha_row + width)?;
            for (pixel, &alpha) in pixels.chunks_exact_mut(COLOR_BYTES).zip(alphas) {
                pixel[3] = alpha;
            }
        }
    }
    whole_rows(&data, width, height, COLOR_BYTES)
}

/// A packed `.astc` file, the format graphics chips read directly.
pub fn astc(bytes: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let size = small_u32(bytes, CHIP_SIZE_OFFSET)?;
    let file = expand(bytes.get(CHIP_HEADER_BYTES..)?, size)?;
    if file.len() < ASTC_HEADER_BYTES || small_u32(&file, 0)? != ASTC_MAGIC {
        return None;
    }
    let (block_width, block_height) = (file[4] as usize, file[5] as usize);
    // Sizes are kept in three bytes each.
    let side = |at: usize| Some(small_u16(&file, at)? as usize | (*file.get(at + 2)? as usize) << 16);
    let sizes = ASTC_SMALLEST_BLOCK..=ASTC_LARGEST_BLOCK;
    if !sizes.contains(&block_width) || !sizes.contains(&block_height) || (side(7)?, side(10)?) != (width, height) {
        return None;
    }
    let mut colors = vec![0u32; width * height];
    texture2ddecoder::decode_astc(
        file.get(ASTC_HEADER_BYTES..)?,
        width,
        height,
        block_width,
        block_height,
        &mut colors,
    )
    .ok()?;
    // The library's numbers are blue, green, red, alpha in memory order.
    let data: Vec<u8> = colors.iter().flat_map(|color| color.to_le_bytes()).collect();
    whole_rows(&data, width, height, COLOR_BYTES)
}

/// A whole HEIC photo file after a short header.
pub fn hevc(bytes: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let photo = bytes.get(PHOTO_HEADER_BYTES..)?;
    system_photo(photo, width, height)
}

#[cfg(not(target_os = "android"))]
fn system_photo(_photo: &[u8], _width: usize, _height: usize) -> Option<Vec<u8>> {
    None
}

/// Asks Android's picture reader (`AImageDecoder`, Android 11 and newer) for the pixels.
#[cfg(target_os = "android")]
fn system_photo(photo: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    const SUCCESS: i32 = 0;
    /// `ANDROID_BITMAP_FORMAT_RGBA_8888`: photos with finer colors are brought down to bytes.
    const EIGHT_BITS: i32 = 1;

    let reader = reader()?;
    let mut decoder = std::ptr::null_mut();
    unsafe {
        if (reader.create)(photo.as_ptr() as *const c_void, photo.len(), &mut decoder) != SUCCESS {
            return None;
        }
        let row = width * COLOR_BYTES;
        let ready = (reader.set_format)(decoder, EIGHT_BITS) == SUCCESS
            && (reader.set_size)(decoder, width as i32, height as i32) == SUCCESS
            && (reader.minimum_row)(decoder) == row;
        let mut data = vec![0u8; if ready { row * height } else { 0 }];
        // Without being asked otherwise it multiplies the colors by the alpha.
        let done = ready && (reader.decode)(decoder, data.as_mut_ptr() as *mut c_void, row, data.len()) == SUCCESS;
        (reader.delete)(decoder);
        if !done {
            return None;
        }
        data.chunks_exact_mut(COLOR_BYTES).for_each(|pixel| pixel.swap(0, 2));
        Some(data)
    }
}

/// The functions of Android's picture reader, declared as in its `imagedecoder.h`.
#[cfg(target_os = "android")]
struct SystemReader {
    create: unsafe extern "C" fn(*const std::ffi::c_void, usize, *mut *mut std::ffi::c_void) -> i32,
    set_format: unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> i32,
    set_size: unsafe extern "C" fn(*mut std::ffi::c_void, i32, i32) -> i32,
    minimum_row: unsafe extern "C" fn(*const std::ffi::c_void) -> usize,
    decode: unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void, usize, usize) -> i32,
    delete: unsafe extern "C" fn(*mut std::ffi::c_void),
}

/// Looks the reader up once. Android 10 and older have none.
#[cfg(target_os = "android")]
fn reader() -> Option<&'static SystemReader> {
    static READER: std::sync::OnceLock<Option<SystemReader>> = std::sync::OnceLock::new();
    let look = || unsafe {
        let library = libc::dlopen(c"libjnigraphics.so".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return None;
        }
        let find = |name: &std::ffi::CStr| {
            let address = libc::dlsym(library, name.as_ptr());
            (!address.is_null()).then_some(address)
        };
        Some(SystemReader {
            create: std::mem::transmute(find(c"AImageDecoder_createFromBuffer")?),
            set_format: std::mem::transmute(find(c"AImageDecoder_setAndroidBitmapFormat")?),
            set_size: std::mem::transmute(find(c"AImageDecoder_setTargetSize")?),
            minimum_row: std::mem::transmute(find(c"AImageDecoder_getMinimumStride")?),
            decode: std::mem::transmute(find(c"AImageDecoder_decodeImage")?),
            delete: std::mem::transmute(find(c"AImageDecoder_delete")?),
        })
    };
    READER.get_or_init(look).as_ref()
}
