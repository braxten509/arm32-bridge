//! `vImageConverter`: a remembered pair of formats that converts any one into the other.
//!
//! Used by `super::register`; `super::core_video` reads a converter's sides. Uses `super::{sides, handles,
//! converter_formats, core_graphics}` and `loader::symbols`.
//!
//! Color spaces are all device spaces here, so a color conversion description adds nothing to apply.
//!
//! Main parts, in order: `Converter`, the four ways to make one, converting, the buffer questions, and
//! `register`.

use super::converter_formats::{CgImageFormat, PixelFormat, MOST_BYTES};
use super::core_graphics::background_of;
use super::core_video::CvFormat;
use super::sides::{convert, Side};
use super::{
    detached, handles, status, Buffer, INVALID_CV_IMAGE_FORMAT, INVALID_IMAGE_FORMAT, INVALID_IMAGE_OBJECT, NO_ERROR,
    NULL_POINTER_ARGUMENT, OUT_OF_PLACE_REQUIRED, UNSUPPORTED_CONVERSION,
};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::sync::{Arc, Mutex};

const CLASS: &str = "vImageConverter";

/// The `vImageBufferTypeCode` numbers: color channel n of a space is n, the rest follow the 16 groups.
pub(super) mod buffer_type {
    pub(in super::super) const END: u32 = 0;
    pub(in super::super) const ALPHA: u32 = 17;
    pub(in super::super) const CHROMA: u32 = 18;
    pub(in super::super) const LUMINANCE: u32 = 19;
    pub(in super::super) const BLUE_CHROMA: u32 = 20;
    pub(in super::super) const RED_CHROMA: u32 = 21;
    pub(in super::super) const PIXEL_FORMAT: u32 = 22;
    pub(in super::super) const PACKED_VIDEO: u32 = 23;
}

pub(super) struct Converter {
    pub(super) source: Side,
    pub(super) target: Side,
    background: [f32; 4],
}

pub(super) fn converter_of(object: Id) -> Option<Arc<Converter>> {
    handles::state::<Converter>(object)
}

/// Makes the handle, or reports why there is none.
unsafe fn finish(made: Result<Converter, isize>, error: *mut isize) -> Id {
    let (code, object) = match made {
        Ok(converter) => (NO_ERROR, handles::make(CLASS, converter)),
        Err(code) => (code, 0),
    };
    if !error.is_null() {
        *error = code;
    }
    object
}

unsafe fn chunky(format: *const CgImageFormat) -> Result<Side, isize> {
    if format.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    Side::chunky(&*format).ok_or(INVALID_IMAGE_FORMAT)
}

fn video(format: Id) -> Result<Side, isize> {
    let format = handles::state::<Mutex<CvFormat>>(format).ok_or(INVALID_CV_IMAGE_FORMAT)?;
    let format = format.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    format.side().ok_or(UNSUPPORTED_CONVERSION)
}

/// Pairs two sides; the background is given in the destination format's components.
unsafe fn pair(source: Side, target: Side, background: *const f64) -> Converter {
    let background = match &target {
        Side::Chunky { format, .. } => background_of(background, format),
        Side::Video { .. } => background_of(background, &PixelFormat::five_six_five()),
    };
    Converter {
        source,
        target,
        background,
    }
}

unsafe extern "C" fn with_formats(
    source: *const CgImageFormat,
    target: *const CgImageFormat,
    background: *const f64,
    _flags: u32,
    error: *mut isize,
) -> Id {
    let made = chunky(source).and_then(|source| Ok(pair(source, chunky(target)?, background)));
    finish(made, error)
}

unsafe extern "C" fn with_color_conversion(
    _conversion: Id,
    source: *const CgImageFormat,
    target: *const CgImageFormat,
    background: *const f64,
    flags: u32,
    error: *mut isize,
) -> Id {
    with_formats(source, target, background, flags, error)
}

unsafe extern "C" fn cg_to_video(
    source: *const CgImageFormat,
    target: Id,
    background: *const f64,
    _flags: u32,
    error: *mut isize,
) -> Id {
    let made = chunky(source).and_then(|source| Ok(pair(source, video(target)?, background)));
    finish(made, error)
}

unsafe extern "C" fn video_to_cg(
    source: Id,
    target: *const CgImageFormat,
    background: *const f64,
    _flags: u32,
    error: *mut isize,
) -> Id {
    let made = video(source).and_then(|source| Ok(pair(source, chunky(target)?, background)));
    finish(made, error)
}

/// Whether the conversion may write over its own source: one buffer each with pixels of one size.
fn works_in_place(converter: &Converter) -> bool {
    matches!(
        (&converter.source, &converter.target),
        (Side::Chunky { format: from, .. }, Side::Chunky { format: to, .. }) if from.bytes == to.bytes
    )
}

extern "C" fn any_to_any(
    object: Id,
    sources: *const Buffer,
    targets: *const Buffer,
    _temporary: usize,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let converter = converter_of(object).ok_or(INVALID_IMAGE_OBJECT)?;
        if targets.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let first = Buffer::read(targets, 0)?;
        let size = (first.width, first.height);
        let to = converter.target.buffers(targets, size)?;
        let mut from = converter.source.buffers(sources, size)?;
        // Sources the writing would spoil are converted from copies.
        let mut copies: [Vec<u8>; 3] = Default::default();
        if !works_in_place(&converter) {
            let planes = from.iter_mut().zip(&mut copies).take(converter.source.buffer_count());
            for (source, copy) in planes {
                for target in &to[..converter.target.buffer_count()] {
                    *source = detached(*source, target, source.row_bytes.min(source.width * MOST_BYTES), copy);
                }
            }
        }
        convert(
            (&converter.source, &from),
            (&converter.target, &to),
            size,
            converter.background,
        );
        Ok(())
    })
}

extern "C" fn source_count(object: Id) -> usize {
    converter_of(object).map_or(0, |converter| converter.source.buffer_count())
}

extern "C" fn target_count(object: Id) -> usize {
    converter_of(object).map_or(0, |converter| converter.target.buffer_count())
}

/// The kinds of a side's buffers in order, ending in zero.
fn order_of(side: &Side) -> &'static [u32] {
    use super::ycbcr::Packing;
    use buffer_type::{BLUE_CHROMA, CHROMA, END, LUMINANCE, PACKED_VIDEO, PIXEL_FORMAT, RED_CHROMA};
    match side {
        Side::Chunky { .. } => &[PIXEL_FORMAT, END],
        Side::Video { packing, .. } => match packing {
            Packing::Biplanar420 => &[LUMINANCE, CHROMA, END],
            Packing::Planar420 => &[LUMINANCE, BLUE_CHROMA, RED_CHROMA, END],
            Packing::ChromaFirstAlpha422 => &[PACKED_VIDEO, buffer_type::ALPHA, END],
            _ => &[PACKED_VIDEO, END],
        },
    }
}

extern "C" fn source_order(object: Id) -> *const u32 {
    converter_of(object).map_or(std::ptr::null(), |converter| order_of(&converter.source).as_ptr())
}

extern "C" fn target_order(object: Id) -> *const u32 {
    converter_of(object).map_or(std::ptr::null(), |converter| order_of(&converter.target).as_ptr())
}

extern "C" fn must_work_out_of_place(object: Id, _sources: usize, _targets: usize, _flags: u32) -> isize {
    match converter_of(object) {
        Some(converter) if works_in_place(&converter) => NO_ERROR,
        Some(_) => OUT_OF_PLACE_REQUIRED,
        None => INVALID_IMAGE_OBJECT,
    }
}

/// Registers the converter functions.
pub(super) fn register(registry: &mut Registry) {
    handles::add_class(CLASS);
    for (name, function) in [
        ("vImageConverter_CreateWithCGImageFormat", with_formats as usize),
        (
            "vImageConverter_CreateWithCGColorConversionInfo",
            with_color_conversion as usize,
        ),
        ("vImageConverter_CreateForCGToCVImageFormat", cg_to_video as usize),
        ("vImageConverter_CreateForCVToCGImageFormat", video_to_cg as usize),
        ("vImageConvert_AnyToAny", any_to_any as usize),
        ("vImageConverter_Retain", handles::retain as usize),
        ("vImageConverter_Release", handles::release as usize),
        ("vImageConverter_GetNumberOfSourceBuffers", source_count as usize),
        ("vImageConverter_GetNumberOfDestinationBuffers", target_count as usize),
        ("vImageConverter_GetSourceBufferOrder", source_order as usize),
        ("vImageConverter_GetDestinationBufferOrder", target_order as usize),
        ("vImageConverter_MustOperateOutOfPlace", must_work_out_of_place as usize),
    ] {
        registry.function(name, function);
    }
}
