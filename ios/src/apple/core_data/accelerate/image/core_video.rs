//! vImage with Core Video: copying pixel buffers to and from images, and `vImageCVImageFormat`.
//!
//! Used by `super::register`; `super::converter` reads `CvFormat`. Uses `apple::media::core_video` for
//! pixel buffers, `super::{sides, handles, converter_formats, core_graphics, ycbcr}` and `loader::symbols`.
//!
//! Main parts, in order: `CvFormat`, a pixel buffer's planes, the copies, pointing buffers at a pixel
//! buffer, the format's functions, and `register`.

use super::converter::{buffer_type, converter_of};
use super::converter_formats::{CgImageFormat, Model, PixelFormat};
use super::core_graphics::{background_of, prepare};
use super::sides::{convert, Side};
use super::ycbcr::{FromRgbMatrix, ToRgbMatrix, FROM_RGB_601, FROM_RGB_709, TO_RGB_601, TO_RGB_709};
use super::{
    handles, status, Buffer, INVALID_CV_IMAGE_FORMAT, INVALID_IMAGE_FORMAT, INVALID_IMAGE_OBJECT, INVALID_PARAMETER,
    NO_ERROR, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT, UNSUPPORTED_CONVERSION,
};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{space_object, Space};
use crate::apple::media::core_video::{buffer_of, note_text, with_locked_pixels, PixelBuffer};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::sync::Mutex;

const CLASS: &str = "vImageCVImageFormat";
const MATRIX_NONE: u32 = 0;
const MATRIX_ARGB_TO_YPCBCR: u32 = 1;
const BGRA_PREMULTIPLIED: u32 = 2 | 2 << 12;

/// Apple's `vImageChannelDescription`: the code values that bound a channel and mean zero and full.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Description {
    min: f64,
    zero: f64,
    full: f64,
    max: f64,
}

/// What a `vImageCVImageFormat` remembers about a video format.
pub(super) struct CvFormat {
    code: u32,
    to_rgb: ToRgbMatrix,
    from_rgb: FromRgbMatrix,
    chroma_siting: Id,
    color_space: Id,
    alpha_is_one: i32,
    user_data: usize,
    /// Descriptions of the channels, in the order of `channel_names`.
    channels: [Description; 4],
}

impl Drop for CvFormat {
    fn drop(&mut self) {
        counted::release(self.chroma_siting);
        counted::release(self.color_space);
    }
}

/// The ARGB-to-YpCbCr matrix turned around.
fn reversed(matrix: &FromRgbMatrix) -> ToRgbMatrix {
    let [a, b, c, d, e, half, g, h] = matrix.map(f64::from);
    let rows = [[a, b, c], [d, e, half], [half, g, h]];
    let cofactor = |row: usize, column: usize| {
        let keep = |skip: usize| [(skip + 1) % 3, (skip + 2) % 3];
        let ([first_row, second_row], [first_column, second_column]) = (keep(row), keep(column));
        rows[first_row][first_column] * rows[second_row][second_column]
            - rows[first_row][second_column] * rows[second_row][first_column]
    };
    let determinant: f64 = (0..3).map(|column| rows[0][column] * cofactor(0, column)).sum();
    if determinant == 0.0 {
        return TO_RGB_601;
    }
    let inverse = |row: usize, column: usize| (cofactor(column, row) / determinant) as f32;
    [
        inverse(0, 0),
        inverse(0, 2),
        inverse(1, 2),
        inverse(1, 1),
        inverse(2, 1),
    ]
}

impl CvFormat {
    fn new(code: u32, from_rgb: FromRgbMatrix) -> CvFormat {
        let to_rgb = if from_rgb == FROM_RGB_709 {
            TO_RGB_709
        } else if from_rgb == FROM_RGB_601 {
            TO_RGB_601
        } else {
            reversed(&from_rgb)
        };
        let mut format = CvFormat {
            code,
            to_rgb,
            from_rgb,
            chroma_siting: 0,
            color_space: counted::retain(space_object(Space::Rgb)),
            alpha_is_one: 0,
            user_data: 0,
            channels: [Description::default(); 4],
        };
        format.describe();
        format
    }

    pub(super) fn side(&self) -> Option<Side> {
        Side::core_video(self.code, self.to_rgb, self.from_rgb, self.alpha_is_one != 0)
            .map(|side| side.in_space(self.color_space))
    }

    /// The channels' type codes, ending in zero.
    fn channel_names(&self) -> &'static [u32] {
        use buffer_type::{ALPHA, BLUE_CHROMA, END, LUMINANCE, RED_CHROMA};
        match self.side() {
            Some(Side::Video { packing, .. }) if packing.has_alpha() => {
                &[LUMINANCE, BLUE_CHROMA, RED_CHROMA, ALPHA, END]
            }
            Some(Side::Video { .. }) => &[LUMINANCE, BLUE_CHROMA, RED_CHROMA, END],
            Some(Side::Chunky { format, .. }) => match format.model {
                Model::Gray => &[1, END],
                _ if format.has_alpha() => &[1, 2, 3, ALPHA, END],
                _ => &[1, 2, 3, END],
            },
            None => &[END],
        }
    }

    fn describe(&mut self) {
        let unit = |most: f64| Description {
            min: 0.0,
            zero: 0.0,
            full: most,
            max: most,
        };
        self.channels = match self.side() {
            Some(Side::Video { reading, .. }) => {
                let range = reading.range;
                let luma = Description {
                    min: range.luma_min.into(),
                    zero: range.luma_bias.into(),
                    full: range.luma_range_max.into(),
                    max: range.luma_max.into(),
                };
                let chroma = Description {
                    min: range.chroma_min.into(),
                    zero: range.chroma_bias.into(),
                    full: range.chroma_range_max.into(),
                    max: range.chroma_max.into(),
                };
                [
                    luma,
                    chroma,
                    chroma,
                    unit(f64::from(range.luma_bias.max(1) / 16 * 256 - 1).max(255.0)),
                ]
            }
            _ => [unit(255.0); 4],
        };
    }

    fn channel(&self, name: u32) -> Option<usize> {
        let names = self.channel_names();
        names
            .iter()
            .position(|&known| known == name && name != buffer_type::END)
    }
}

fn with_format<Output>(object: Id, work: impl FnOnce(&mut CvFormat) -> Output) -> Option<Output> {
    let format = handles::state::<Mutex<CvFormat>>(object)?;
    let mut format = format.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(work(&mut format))
}

/// The format a pixel buffer's own type and attachments describe.
fn format_of_buffer(object: Id) -> Option<CvFormat> {
    let buffer = buffer_of(object)?;
    let code = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).format;
    let wide = note_text(object, "CVImageBufferYCbCrMatrix").is_some_and(|text| text.contains("709"));
    let mut format = CvFormat::new(code, if wide { FROM_RGB_709 } else { FROM_RGB_601 });
    if let Some(siting) = note_text(object, "CVImageBufferChromaLocationTopField") {
        format.chroma_siting = counted::retain(string::make(&siting));
    }
    Some(format)
}

/// A pixel buffer's planes as vImage buffers.
fn planes_of(buffer: &PixelBuffer) -> [Buffer; 3] {
    let base = buffer.base();
    std::array::from_fn(|index| {
        let plane = buffer.planes.get(index).or(buffer.planes.first());
        plane.map_or(
            Buffer {
                data: base,
                height: 0,
                width: 0,
                row_bytes: 0,
            },
            |plane| Buffer {
                data: unsafe { base.add(plane.offset) },
                height: plane.height,
                width: plane.width,
                row_bytes: plane.stride,
            },
        )
    })
}

/// The pixel buffer's side, from the format given or else from the buffer itself.
fn side_of(pixel_buffer: Id, format: Id) -> Result<Side, isize> {
    let side = if format != 0 {
        with_format(format, |format| format.side()).ok_or(INVALID_CV_IMAGE_FORMAT)?
    } else {
        format_of_buffer(pixel_buffer).ok_or(INVALID_PARAMETER)?.side()
    };
    side.ok_or(UNSUPPORTED_CONVERSION)
}

/// Makes a buffer holding a pixel buffer's picture in the desired format (32-bit BGRA when left blank).
unsafe extern "C" fn init_with_pixel_buffer(
    buffer: *mut Buffer,
    desired: *mut CgImageFormat,
    pixel_buffer: Id,
    video_format: Id,
    background: *const f64,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if desired.is_null() || pixel_buffer == 0 {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let format = &mut *desired;
        if format.bits_per_component == 0 && format.bits_per_pixel == 0 {
            (format.bits_per_component, format.bits_per_pixel) = (8, 32);
            format.bitmap_info = BGRA_PREMULTIPLIED;
        }
        if format.color_space == 0 {
            format.color_space = space_object(Space::Rgb);
        }
        let pixel = PixelFormat::new(format).ok_or(INVALID_IMAGE_FORMAT)?;
        let target = Side::chunky(format).ok_or(INVALID_IMAGE_FORMAT)?;
        let source = side_of(pixel_buffer, video_format)?;
        let under = background_of(background, &pixel);
        with_locked_pixels(pixel_buffer, true, |video| {
            let size = (video.width, video.height);
            let made = prepare(buffer, size.0, size.1, pixel.bytes * 8, flags)?;
            convert((&source, &planes_of(video)), (&target, &[made; 3]), size, under);
            Ok(())
        })
        .ok_or(INVALID_PARAMETER)?
    })
}

unsafe extern "C" fn copy_to_pixel_buffer(
    buffer: *const Buffer,
    format: *const CgImageFormat,
    pixel_buffer: Id,
    video_format: Id,
    background: *const f64,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if format.is_null() || pixel_buffer == 0 {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let format = &*format;
        let pixel = PixelFormat::new(format).ok_or(INVALID_IMAGE_FORMAT)?;
        let source = Side::chunky(format).ok_or(INVALID_IMAGE_FORMAT)?;
        let from = Buffer::read(buffer, pixel.bytes)?;
        let target = side_of(pixel_buffer, video_format)?;
        let under = background_of(background, &pixel);
        with_locked_pixels(pixel_buffer, false, |video| {
            let size = (video.width, video.height);
            if from.width < size.0 || from.height < size.1 {
                return Err(ROI_LARGER_THAN_INPUT);
            }
            convert((&source, &[from; 3]), (&target, &planes_of(video)), size, under);
            Ok(())
        })
        .ok_or(INVALID_PARAMETER)?
    })
}

/// Points a converter's buffer array at the planes of a locked pixel buffer.
unsafe fn point_at(buffers: *mut Buffer, pixel_buffer: Id, count: usize) -> Result<(), isize> {
    if buffers.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let video = buffer_of(pixel_buffer).ok_or(INVALID_PARAMETER)?;
    let video = video.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // A chunky format has one buffer; video needs one for each plane the pixel buffer has.
    if count > video.planes.len() {
        return Err(UNSUPPORTED_CONVERSION);
    }
    for (index, plane) in planes_of(&video).into_iter().take(count).enumerate() {
        buffers.add(index).write_unaligned(plane);
    }
    Ok(())
}

unsafe extern "C" fn init_for_copy_from(buffers: *mut Buffer, converter: Id, pixel_buffer: Id, flags: u32) -> isize {
    status(flags & !super::NO_ALLOCATE, || unsafe {
        let converter = converter_of(converter).ok_or(INVALID_IMAGE_OBJECT)?;
        point_at(buffers, pixel_buffer, converter.source.buffer_count())
    })
}

unsafe extern "C" fn init_for_copy_to(buffers: *mut Buffer, converter: Id, pixel_buffer: Id, flags: u32) -> isize {
    status(flags & !super::NO_ALLOCATE, || unsafe {
        let converter = converter_of(converter).ok_or(INVALID_IMAGE_OBJECT)?;
        point_at(buffers, pixel_buffer, converter.target.buffer_count())
    })
}

unsafe extern "C" fn create(
    code: u32,
    matrix: *const FromRgbMatrix,
    chroma_siting: Id,
    color_space: Id,
    alpha_is_one: i32,
) -> Id {
    let matrix = if matrix.is_null() {
        FROM_RGB_601
    } else {
        matrix.read_unaligned()
    };
    let mut format = CvFormat::new(code, matrix);
    format.chroma_siting = counted::retain(chroma_siting);
    if color_space != 0 {
        counted::release(format.color_space);
        format.color_space = counted::retain(color_space);
    }
    format.alpha_is_one = alpha_is_one;
    format.describe();
    handles::make::<Mutex<CvFormat>>(CLASS, Mutex::new(format))
}

extern "C" fn create_with_pixel_buffer(pixel_buffer: Id) -> Id {
    format_of_buffer(pixel_buffer).map_or(0, |format| handles::make(CLASS, Mutex::new(format)))
}

extern "C" fn copy(object: Id) -> Id {
    let Some(format) = handles::state::<Mutex<CvFormat>>(object) else {
        return 0;
    };
    let format = format.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut made = CvFormat::new(format.code, format.from_rgb);
    counted::release(made.color_space);
    made.color_space = counted::retain(format.color_space);
    made.chroma_siting = counted::retain(format.chroma_siting);
    (made.alpha_is_one, made.user_data) = (format.alpha_is_one, format.user_data);
    made.channels = format.channels;
    handles::make(CLASS, Mutex::new(made))
}

extern "C" fn format_type(object: Id) -> u32 {
    with_format(object, |format| format.code).unwrap_or(0)
}

extern "C" fn channel_count(object: Id) -> u32 {
    with_format(object, |format| format.channel_names().len() as u32 - 1).unwrap_or(0)
}

extern "C" fn channel_names(object: Id) -> *const u32 {
    with_format(object, |format| format.channel_names().as_ptr()).unwrap_or(std::ptr::null())
}

unsafe extern "C" fn channel_description(object: Id, out: *mut *const Description, name: u32) -> isize {
    if out.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    let found = with_format(object, |format| {
        format
            .channel(name)
            .map(|index| &format.channels[index] as *const Description)
    });
    match found {
        Some(Some(description)) => {
            *out = description;
            NO_ERROR
        }
        Some(None) => INVALID_PARAMETER,
        None => INVALID_CV_IMAGE_FORMAT,
    }
}

unsafe extern "C" fn copy_channel_description(object: Id, description: *const Description, name: u32) -> isize {
    if description.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    let done = with_format(object, |format| {
        let index = format.channel(name)?;
        format.channels[index] = description.read_unaligned();
        Some(())
    });
    match done {
        Some(Some(())) => NO_ERROR,
        Some(None) => INVALID_PARAMETER,
        None => INVALID_CV_IMAGE_FORMAT,
    }
}

/// Puts a retained object in a field, releasing what was there.
fn replace_field(object: Id, value: Id, field: impl FnOnce(&mut CvFormat) -> &mut Id) -> isize {
    let done = with_format(object, |format| {
        let slot = field(format);
        counted::release(std::mem::replace(slot, counted::retain(value)));
    });
    done.map_or(INVALID_CV_IMAGE_FORMAT, |()| NO_ERROR)
}

extern "C" fn color_space(object: Id) -> Id {
    with_format(object, |format| format.color_space).unwrap_or(0)
}

extern "C" fn set_color_space(object: Id, space: Id) -> isize {
    replace_field(object, space, |format| &mut format.color_space)
}

extern "C" fn chroma_siting(object: Id) -> Id {
    with_format(object, |format| format.chroma_siting).unwrap_or(0)
}

extern "C" fn set_chroma_siting(object: Id, siting: Id) -> isize {
    replace_field(object, siting, |format| &mut format.chroma_siting)
}

extern "C" fn alpha_hint(object: Id) -> i32 {
    with_format(object, |format| format.alpha_is_one).unwrap_or(0)
}

extern "C" fn set_alpha_hint(object: Id, alpha_is_one: i32) -> isize {
    let done = with_format(object, |format| format.alpha_is_one = alpha_is_one);
    done.map_or(INVALID_CV_IMAGE_FORMAT, |()| NO_ERROR)
}

extern "C" fn user_data(object: Id) -> usize {
    with_format(object, |format| format.user_data).unwrap_or(0)
}

extern "C" fn set_user_data(object: Id, data: usize, _release: usize) -> isize {
    let done = with_format(object, |format| format.user_data = data);
    done.map_or(INVALID_CV_IMAGE_FORMAT, |()| NO_ERROR)
}

/// The stored ARGB-to-YpCbCr matrix, which lives as long as the format.
unsafe extern "C" fn conversion_matrix(object: Id, kind: *mut u32) -> *const FromRgbMatrix {
    let matrix = with_format(object, |format| {
        matches!(format.side(), Some(Side::Video { .. })).then_some(&format.from_rgb as *const FromRgbMatrix)
    })
    .flatten();
    if !kind.is_null() {
        *kind = if matrix.is_some() {
            MATRIX_ARGB_TO_YPCBCR
        } else {
            MATRIX_NONE
        };
    }
    matrix.unwrap_or(std::ptr::null())
}

unsafe extern "C" fn set_conversion_matrix(object: Id, matrix: *const FromRgbMatrix, kind: u32) -> isize {
    if matrix.is_null() || kind != MATRIX_ARGB_TO_YPCBCR {
        return INVALID_PARAMETER;
    }
    let done = with_format(object, |format| {
        format.from_rgb = matrix.read_unaligned();
        format.to_rgb = reversed(&format.from_rgb);
    });
    done.map_or(INVALID_CV_IMAGE_FORMAT, |()| NO_ERROR)
}

/// Registers the Core Video bridge.
pub(super) fn register(registry: &mut Registry) {
    handles::add_class(CLASS);
    macro_rules! named {
        ($($name:literal => $function:ident),* $(,)?) => {$(
            registry.function($name, $function as usize);
        )*};
    }
    named!(
        "vImageBuffer_InitWithCVPixelBuffer" => init_with_pixel_buffer,
        "vImageBuffer_CopyToCVPixelBuffer" => copy_to_pixel_buffer,
        "vImageBuffer_InitForCopyFromCVPixelBuffer" => init_for_copy_from,
        "vImageBuffer_InitForCopyToCVPixelBuffer" => init_for_copy_to,
        "vImageCVImageFormat_Create" => create,
        "vImageCVImageFormat_CreateWithCVPixelBuffer" => create_with_pixel_buffer,
        "vImageCVImageFormat_Copy" => copy,
        "vImageCVImageFormat_GetFormatCode" => format_type,
        "vImageCVImageFormat_GetFormatTypeCode" => format_type,
        "vImageCVImageFormat_GetImageFormatType" => format_type,
        "vImageCVImageFormat_GetChannelCount" => channel_count,
        "vImageCVImageFormat_GetChannelNames" => channel_names,
        "vImageCVImageFormat_GetChannelDescription" => channel_description,
        "vImageCVImageFormat_CopyChannelDescription" => copy_channel_description,
        "vImageCVImageFormat_GetColorSpace" => color_space,
        "vImageCVImageFormat_SetColorSpace" => set_color_space,
        "vImageCVImageFormat_GetChromaSiting" => chroma_siting,
        "vImageCVImageFormat_SetChromaSiting" => set_chroma_siting,
        "vImageCVImageFormat_GetAlphaHint" => alpha_hint,
        "vImageCVImageFormat_SetAlphaHint" => set_alpha_hint,
        "vImageCVImageFormat_GetUserData" => user_data,
        "vImageCVImageFormat_SetUserData" => set_user_data,
        "vImageCVImageFormat_GetConversionMatrix" => conversion_matrix,
        "vImageCVImageFormat_CopyConversionMatrix" => set_conversion_matrix,
    );
    registry.function("vImageCVImageFormat_Retain", handles::retain as usize);
    registry.function("vImageCVImageFormat_Release", handles::release as usize);
}
