//! `vImage` converters and Core Video formats for 32-bit games, and the standard video matrices.
//!
//! Used by `super::register`. Uses `super::picture_format` for buffers and image formats, the pixel
//! buffer mirrors of `super::super::core_video`, and `super::call`.
//!
//! Main parts, in order: making converters, converting, pixel buffers, channel descriptions, the matrix
//! constants and `register`.

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

use super::super::core_video::{mirrored_address, refresh_mirror};
use super::super::{has_host_data, host_symbol, object_to_guest, object_to_host, register_all};
use super::buffer_bridges::hand_over;
use super::call::{by_name, host, kept_copy, pointer, real_words};
use super::picture_format::{color, Format, HostBuffer};

/// `kvImageNullPointerArgument`.
const NULL_POINTER_ARGUMENT: i32 = -21772;
/// The most buffers one side of a conversion has.
const MOST_PLANES: u64 = 4;
/// The numbers of a channel description.
const DESCRIPTION_NUMBERS: u32 = 4;

/// Gives a made converter to the game, with the error the call reported.
fn finish(converter: usize, status: i64, error: u32) -> Ret {
    if error != 0 {
        mem().write_u32(error, status as u32);
    }
    Ret::U32(object_to_guest(converter))
}

/// `vImageConverter_CreateWithCGImageFormat(source, target, background, flags, error)` and, with a
/// color conversion first, `vImageConverter_CreateWithCGColorConversionInfo`.
fn with_formats(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    let converted = name.ends_with("ColorConversionInfo");
    let information = if converted { object_to_host(args.u32()) } else { 0 };
    let (mut source, mut target) = (Format::read(args.u32()), Format::read(args.u32()));
    let (background, flags, error) = (args.u32(), args.u32(), args.u32());
    let mut kept = Vec::new();
    let under = color(background, &mut kept);
    let (from, to) = (Format::address(&mut source), Format::address(&mut target));
    let mut status = 0i64;
    let converter = if converted {
        type Create = unsafe extern "C" fn(usize, u64, u64, u64, u32, *mut i64) -> usize;
        let create = host!(uc, name, Create);
        unsafe { create(information, from, to, under, flags, &mut status) }
    } else {
        type Create = unsafe extern "C" fn(u64, u64, u64, u32, *mut i64) -> usize;
        let create = host!(uc, name, Create);
        unsafe { create(from, to, under, flags, &mut status) }
    };
    finish(converter, status, error)
}

/// `vImageConverter_CreateForCGToCVImageFormat(source, video_format, background, flags, error)`.
fn cg_to_video(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Create = unsafe extern "C" fn(u64, usize, u64, u32, *mut i64) -> usize;
    let create = host!(uc, name, Create);
    let mut source = Format::read(args.u32());
    let video = object_to_host(args.u32());
    let (background, flags, error) = (args.u32(), args.u32(), args.u32());
    let mut kept = Vec::new();
    let under = color(background, &mut kept);
    let mut status = 0i64;
    let converter = unsafe { create(Format::address(&mut source), video, under, flags, &mut status) };
    finish(converter, status, error)
}

/// `vImageConverter_CreateForCVToCGImageFormat(video_format, target, background, flags, error)`.
fn video_to_cg(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Create = unsafe extern "C" fn(usize, u64, u64, u32, *mut i64) -> usize;
    let create = host!(uc, name, Create);
    let video = object_to_host(args.u32());
    let mut target = Format::read(args.u32());
    let (background, flags, error) = (args.u32(), args.u32(), args.u32());
    let mut kept = Vec::new();
    let under = color(background, &mut kept);
    let mut status = 0i64;
    let converter = unsafe { create(video, Format::address(&mut target), under, flags, &mut status) };
    finish(converter, status, error)
}

/// How many buffers a converter reads (`name` of the question) or writes.
fn buffer_count(name: &str, converter: usize) -> u32 {
    let count = host_symbol(name).map_or(0, |address| {
        // The address is the registered function of this signature.
        let ask: unsafe extern "C" fn(usize) -> u64 = unsafe { std::mem::transmute(address) };
        unsafe { ask(converter) }
    });
    count.min(MOST_PLANES) as u32
}

/// The buffers one after another at `address`.
fn buffers(address: u32, count: u32) -> Vec<HostBuffer> {
    (0..count).map(|index| HostBuffer::read(address + index * 16)).collect()
}

/// `vImageConvert_AnyToAny(converter, sources, targets, temporary, flags)`.
fn any_to_any(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Convert = unsafe extern "C" fn(usize, *const HostBuffer, *const HostBuffer, u64, u32) -> i64;
    let convert = host!(uc, name, Convert);
    let converter = object_to_host(args.u32());
    let (sources, targets, temporary, flags) = (args.u32(), args.u32(), args.u32(), args.u32());
    if sources == 0 || targets == 0 {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    }
    let from = buffers(
        sources,
        buffer_count("vImageConverter_GetNumberOfSourceBuffers", converter),
    );
    let to = buffers(
        targets,
        buffer_count("vImageConverter_GetNumberOfDestinationBuffers", converter),
    );
    let status = unsafe { convert(converter, from.as_ptr(), to.as_ptr(), pointer(temporary), flags) };
    Ret::U32(status as u32)
}

/// `vImageBuffer_InitWithCVPixelBuffer(buffer, format, pixels, video_format, background, flags)`.
fn from_pixel_buffer(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Init = unsafe extern "C" fn(*mut HostBuffer, u64, usize, usize, u64, u32) -> i64;
    let init = host!(uc, name, Init);
    let (address, format_address) = (args.u32(), args.u32());
    let (pixels, video) = (object_to_host(args.u32()), object_to_host(args.u32()));
    let (background, flags) = (args.u32(), args.u32());
    let mut buffer = HostBuffer::read(address);
    let target = if address == 0 {
        std::ptr::null_mut()
    } else {
        &raw mut buffer
    };
    let mut format = Format::read(format_address);
    let mut kept = Vec::new();
    let under = color(background, &mut kept);
    let status = unsafe { init(target, Format::address(&mut format), pixels, video, under, flags) };
    if address == 0 {
        return Ret::U32(status as u32);
    }
    hand_over(address, buffer, flags, status)
}

/// `vImageBuffer_CopyToCVPixelBuffer(buffer, format, pixels, video_format, background, flags)`.
fn to_pixel_buffer(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Copy = unsafe extern "C" fn(*const HostBuffer, u64, usize, usize, u64, u32) -> i64;
    let copy = host!(uc, name, Copy);
    let (address, format_address) = (args.u32(), args.u32());
    let (pixels, video) = (object_to_host(args.u32()), object_to_host(args.u32()));
    let (background, flags) = (args.u32(), args.u32());
    let buffer = HostBuffer::read(address);
    let source = if address == 0 {
        std::ptr::null()
    } else {
        &raw const buffer
    };
    let mut format = Format::read(format_address);
    let mut kept = Vec::new();
    let under = color(background, &mut kept);
    let status = unsafe { copy(source, Format::address(&mut format), pixels, video, under, flags) };
    if status == 0 {
        refresh_mirror(pixels);
    }
    Ret::U32(status as u32)
}

/// `vImageBuffer_InitForCopy{From,To}CVPixelBuffer(buffers, converter, pixels, flags)`: the buffers
/// point into the pixel buffer's mirror in the game's memory.
fn point_at_pixels(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Point = unsafe extern "C" fn(*mut HostBuffer, usize, usize, u32) -> i64;
    let point = host!(uc, name, Point);
    let address = args.u32();
    let (converter, pixels) = (object_to_host(args.u32()), object_to_host(args.u32()));
    let flags = args.u32();
    let question = if name.contains("CopyFrom") {
        "vImageConverter_GetNumberOfSourceBuffers"
    } else {
        "vImageConverter_GetNumberOfDestinationBuffers"
    };
    let count = buffer_count(question, converter);
    let mut planes = vec![HostBuffer::default(); count.max(1) as usize];
    let target = if address == 0 {
        std::ptr::null_mut()
    } else {
        planes.as_mut_ptr()
    };
    let status = unsafe { point(target, converter, pixels, flags) };
    if status == 0 && address != 0 {
        for (index, plane) in planes.iter().take(count as usize).enumerate() {
            plane.write(address + index as u32 * 16, mirrored_address(pixels, plane.data));
        }
    }
    Ret::U32(status as u32)
}

/// `vImageCVImageFormat_GetChannelDescription(format, description_out, channel)`: the host answers
/// with four doubles, the game expects four `CGFloat`s.
fn description(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Get = unsafe extern "C" fn(usize, *mut *const f64, u32) -> i64;
    let get = host!(uc, name, Get);
    let format = object_to_host(args.u32());
    let (out, channel) = (args.u32(), args.u32());
    let mut found = std::ptr::null();
    let target = if out == 0 { std::ptr::null_mut() } else { &raw mut found };
    let status = unsafe { get(format, target, channel) };
    if out != 0 && !found.is_null() {
        let numbers: Vec<u32> = (0..DESCRIPTION_NUMBERS as usize)
            .map(|index| (unsafe { found.add(index).read_unaligned() } as f32).to_bits())
            .collect();
        mem().write_u32(out, kept_copy(numbers.as_ptr(), numbers.len()));
    }
    Ret::U32(status as u32)
}

/// `vImageCVImageFormat_CopyChannelDescription(format, description, channel)`.
fn set_description(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Set = unsafe extern "C" fn(usize, *const u64, u32) -> i64;
    let set = host!(uc, name, Set);
    let format = object_to_host(args.u32());
    let (address, channel) = (args.u32(), args.u32());
    let numbers = if address == 0 {
        Vec::new()
    } else {
        real_words(address, DESCRIPTION_NUMBERS)
    };
    let source = if address == 0 {
        std::ptr::null()
    } else {
        numbers.as_ptr()
    };
    Ret::U32(unsafe { set(format, source, channel) } as u32)
}

/// The guest form of a matrix constant: a variable pointing at the matrix's floats.
fn matrix_constant(name: &'static str, numbers: u32) {
    if !has_host_data(name) {
        return;
    }
    crate::iphone_32bit::data(name, move || {
        let variable = crate::iphone_32bit::alloc_permanent(4, 4);
        let matrix = crate::loader::symbols::lookup(name)
            // The host variable holds the address of the matrix.
            .map_or(std::ptr::null(), |(address, _)| unsafe {
                *(address as *const *const u32)
            });
        mem().write_u32(variable, kept_copy(matrix, numbers as usize));
        variable
    });
}

/// Registers the converter calls and the matrix constants.
pub(super) fn register() {
    register_all(by_name! {
        "vImageConverter_CreateWithCGImageFormat" => with_formats,
        "vImageConverter_CreateWithCGColorConversionInfo" => with_formats,
        "vImageConverter_CreateForCGToCVImageFormat" => cg_to_video,
        "vImageConverter_CreateForCVToCGImageFormat" => video_to_cg,
        "vImageConvert_AnyToAny" => any_to_any,
        "vImageBuffer_InitWithCVPixelBuffer" => from_pixel_buffer,
        "vImageBuffer_CopyToCVPixelBuffer" => to_pixel_buffer,
        "vImageBuffer_InitForCopyFromCVPixelBuffer" => point_at_pixels,
        "vImageBuffer_InitForCopyToCVPixelBuffer" => point_at_pixels,
        "vImageCVImageFormat_GetChannelDescription" => description,
        "vImageCVImageFormat_CopyChannelDescription" => set_description,
    });
    matrix_constant("kvImage_YpCbCrToARGBMatrix_ITU_R_601_4", 5);
    matrix_constant("kvImage_YpCbCrToARGBMatrix_ITU_R_709_2", 5);
    matrix_constant("kvImage_ARGBToYpCbCrMatrix_ITU_R_601_4", 8);
    matrix_constant("kvImage_ARGBToYpCbCrMatrix_ITU_R_709_2", 8);
}
