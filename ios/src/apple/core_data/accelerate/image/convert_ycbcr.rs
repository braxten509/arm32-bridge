//! vImage's conversions between video packings and ARGB, and the conversion descriptions they take.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::ycbcr` and `loader::symbols`.
//!
//! A permute map orders the interleaved side: its channel `i` holds ARGB channel `map[i]` on the way
//! out, and ARGB channel `i` is read from channel `map[i]` on the way in.
//!
//! Main parts, in order: generating conversions, the RGB sample kinds, the two shared directions, the
//! named entry points, and `register`.

use super::ycbcr::{
    sample, write_frame, Conversion, FromRgbMatrix, Packing, PixelRange, ToRgbMatrix, FROM_RGB_601, FROM_RGB_709,
    TO_RGB_601, TO_RGB_709,
};
use super::{status, Buffer, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::{leak, Registry};

extern "C" fn generate_to_rgb(
    matrix: *const ToRgbMatrix,
    range: *const PixelRange,
    out: *mut Conversion,
    _video_type: u32,
    _rgb_type: u32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if matrix.is_null() || range.is_null() || out.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        out.write_unaligned(Conversion::to_rgb_of(matrix.read_unaligned(), range.read_unaligned()));
        Ok(())
    })
}

extern "C" fn generate_from_rgb(
    matrix: *const FromRgbMatrix,
    range: *const PixelRange,
    out: *mut Conversion,
    _rgb_type: u32,
    _video_type: u32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if matrix.is_null() || range.is_null() || out.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        out.write_unaligned(Conversion::from_rgb_of(matrix.read_unaligned(), range.read_unaligned()));
        Ok(())
    })
}

/// A channel kind of the RGB side and the value that means full.
trait Channel: Copy {
    const FULL: f32;
    fn unit(self) -> f32;
    fn of(unit: f32) -> Self;
}

impl Channel for u8 {
    const FULL: f32 = 255.0;
    #[inline(always)]
    fn unit(self) -> f32 {
        f32::from(self) / Self::FULL
    }
    #[inline(always)]
    fn of(unit: f32) -> u8 {
        (unit.clamp(0.0, 1.0) * Self::FULL + 0.5) as u8
    }
}

impl Channel for u16 {
    const FULL: f32 = 65535.0;
    #[inline(always)]
    fn unit(self) -> f32 {
        f32::from(self) / Self::FULL
    }
    #[inline(always)]
    fn of(unit: f32) -> u16 {
        (unit.clamp(0.0, 1.0) * Self::FULL + 0.5) as u16
    }
}

/// Signed 4.12 fixed point, where 4096 is full.
impl Channel for i16 {
    const FULL: f32 = 4096.0;
    #[inline(always)]
    fn unit(self) -> f32 {
        f32::from(self) / Self::FULL
    }
    #[inline(always)]
    fn of(unit: f32) -> i16 {
        (unit * Self::FULL).round() as i16
    }
}

unsafe fn order(map: *const u8) -> Result<[usize; 4], isize> {
    if map.is_null() {
        return Ok([0, 1, 2, 3]);
    }
    let map: [u8; 4] = map.cast::<[u8; 4]>().read_unaligned();
    if map.iter().any(|&place| place > 3) {
        return Err(INVALID_PARAMETER);
    }
    Ok(map.map(usize::from))
}

/// Checks each video plane holds `width` x `height` pixels of the packing.
unsafe fn video_planes(
    packing: Packing,
    planes: [*const Buffer; 3],
    (width, height): (usize, usize),
) -> Result<[Buffer; 3], isize> {
    let mut read = [Buffer {
        data: std::ptr::null_mut(),
        height: 0,
        width: 0,
        row_bytes: 0,
    }; 3];
    for (index, plane) in read.iter_mut().take(packing.plane_count()).enumerate() {
        *plane = Buffer::read(planes[index], 0)?;
        let subsampled = index > 0 && packing != Packing::ChromaFirstAlpha422;
        let rows = if subsampled {
            height.div_ceil(packing.subsampling().1)
        } else {
            height
        };
        if plane.row_bytes < packing.row_length(index, width) || plane.height < rows {
            return Err(ROI_LARGER_THAN_INPUT);
        }
    }
    Ok(read)
}

/// Video planes into an ARGB buffer, with `alpha` where the video has none.
unsafe fn to_argb<S: Channel>(
    packing: Packing,
    planes: [*const Buffer; 3],
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    alpha: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        if conversion.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let map = order(map)?;
        let target = Buffer::read(target, size_of::<[S; 4]>())?;
        let size = (target.width, target.height);
        let planes = video_planes(packing, planes, size)?;
        let conversion = conversion.read_unaligned();
        for y in 0..size.1 {
            for x in 0..size.0 {
                let (color, own) = sample(packing, &conversion, &planes, x, y);
                let argb = [own.unwrap_or(alpha), color[0], color[1], color[2]];
                target.set(x, y, map.map(|place| S::of(argb[place])));
            }
        }
        Ok(())
    })
}

/// An ARGB buffer into video planes.
unsafe fn from_argb<S: Channel>(
    packing: Packing,
    source: *const Buffer,
    planes: [*const Buffer; 3],
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    status(flags, || {
        if conversion.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let map = order(map)?;
        let source = Buffer::read(source, size_of::<[S; 4]>())?;
        let size = (source.width, source.height);
        let planes = video_planes(packing, planes, size)?;
        write_frame(packing, &conversion.read_unaligned(), &planes, size, |x, y| {
            let pixel: [S; 4] = source.get(x, y);
            let [alpha, red, green, blue] = map.map(|place| pixel[place].unit());
            ([red, green, blue], alpha)
        });
        Ok(())
    })
}

const NONE: *const Buffer = std::ptr::null();

/// The entry points of a packing that lives in one buffer and takes a constant alpha.
extern "C" fn packed_with_alpha<const PACKING: u8, S: Channel>(
    source: *const Buffer,
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    alpha: S,
    flags: u32,
) -> isize {
    let planes = [source, NONE, NONE];
    unsafe { to_argb::<S>(packing(PACKING), planes, target, conversion, map, alpha.unit(), flags) }
}

/// The entry points of a one-buffer packing that brings its own alpha or has no alpha argument.
extern "C" fn packed<const PACKING: u8, S: Channel>(
    source: *const Buffer,
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    let planes = [source, NONE, NONE];
    unsafe { to_argb::<S>(packing(PACKING), planes, target, conversion, map, 1.0, flags) }
}

extern "C" fn into_packed<const PACKING: u8, S: Channel>(
    source: *const Buffer,
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    unsafe { from_argb::<S>(packing(PACKING), source, [target, NONE, NONE], conversion, map, flags) }
}

extern "C" fn biplanar(
    luma: *const Buffer,
    chroma: *const Buffer,
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    alpha: u8,
    flags: u32,
) -> isize {
    let planes = [luma, chroma, NONE];
    unsafe {
        to_argb::<u8>(
            Packing::Biplanar420,
            planes,
            target,
            conversion,
            map,
            alpha.unit(),
            flags,
        )
    }
}

extern "C" fn into_biplanar(
    source: *const Buffer,
    luma: *const Buffer,
    chroma: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    unsafe {
        from_argb::<u8>(
            Packing::Biplanar420,
            source,
            [luma, chroma, NONE],
            conversion,
            map,
            flags,
        )
    }
}

extern "C" fn three_planes(
    luma: *const Buffer,
    blue_chroma: *const Buffer,
    red_chroma: *const Buffer,
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    alpha: u8,
    flags: u32,
) -> isize {
    let planes = [luma, blue_chroma, red_chroma];
    unsafe { to_argb::<u8>(Packing::Planar420, planes, target, conversion, map, alpha.unit(), flags) }
}

extern "C" fn into_three_planes(
    source: *const Buffer,
    luma: *const Buffer,
    blue_chroma: *const Buffer,
    red_chroma: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    let planes = [luma, blue_chroma, red_chroma];
    unsafe { from_argb::<u8>(Packing::Planar420, source, planes, conversion, map, flags) }
}

extern "C" fn with_alpha_plane(
    source: *const Buffer,
    alpha: *const Buffer,
    target: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    let planes = [source, alpha, NONE];
    unsafe {
        to_argb::<u8>(
            Packing::ChromaFirstAlpha422,
            planes,
            target,
            conversion,
            map,
            1.0,
            flags,
        )
    }
}

extern "C" fn into_alpha_plane(
    source: *const Buffer,
    target: *const Buffer,
    alpha: *const Buffer,
    conversion: *const Conversion,
    map: *const u8,
    flags: u32,
) -> isize {
    let planes = [target, alpha, NONE];
    unsafe { from_argb::<u8>(Packing::ChromaFirstAlpha422, source, planes, conversion, map, flags) }
}

/// The one-buffer packings by number, so they can be generic parameters.
const PACKED: [Packing; 8] = [
    Packing::ChromaFirst422,
    Packing::LumaFirst422,
    Packing::AlphaFirst444,
    Packing::RedChromaFirst444,
    Packing::AlphaLast444,
    Packing::Ten444,
    Packing::Ten422,
    Packing::Sixteen422,
];
const UYVY: u8 = 0;
const YUYV: u8 = 1;
const AYUV: u8 = 2;
const VYU: u8 = 3;
const UYVA: u8 = 4;
const TEN_444: u8 = 5;
const TEN_422: u8 = 6;
const SIXTEEN_422: u8 = 7;
const SIXTEEN_444: u8 = 8;

fn packing(number: u8) -> Packing {
    PACKED.get(number as usize).copied().unwrap_or(Packing::Sixteen444)
}

/// Registers the conversion generators, the standard matrices and the video conversions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "vImageConvert_YpCbCrToARGB_GenerateConversion",
        generate_to_rgb as usize,
    );
    registry.function(
        "vImageConvert_ARGBToYpCbCr_GenerateConversion",
        generate_from_rgb as usize,
    );
    for (name, matrix) in [
        ("kvImage_YpCbCrToARGBMatrix_ITU_R_601_4", TO_RGB_601.as_ptr() as usize),
        ("kvImage_YpCbCrToARGBMatrix_ITU_R_709_2", TO_RGB_709.as_ptr() as usize),
        ("kvImage_ARGBToYpCbCrMatrix_ITU_R_601_4", FROM_RGB_601.as_ptr() as usize),
        ("kvImage_ARGBToYpCbCrMatrix_ITU_R_709_2", FROM_RGB_709.as_ptr() as usize),
    ] {
        registry.data(name, leak(matrix));
    }
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImageConvert_", $name), $function as usize);
        )*};
    }
    named!(
        "420Yp8_CbCr8ToARGB8888" => biplanar, "ARGB8888To420Yp8_CbCr8" => into_biplanar,
        "420Yp8_Cb8_Cr8ToARGB8888" => three_planes, "ARGB8888To420Yp8_Cb8_Cr8" => into_three_planes,
        "422CbYpCrYp8_AA8ToARGB8888" => with_alpha_plane, "ARGB8888To422CbYpCrYp8_AA8" => into_alpha_plane,
        "422CbYpCrYp8ToARGB8888" => packed_with_alpha::<UYVY, u8>,
        "ARGB8888To422CbYpCrYp8" => into_packed::<UYVY, u8>,
        "422YpCbYpCr8ToARGB8888" => packed_with_alpha::<YUYV, u8>,
        "ARGB8888To422YpCbYpCr8" => into_packed::<YUYV, u8>,
        "444AYpCbCr8ToARGB8888" => packed::<AYUV, u8>, "ARGB8888To444AYpCbCr8" => into_packed::<AYUV, u8>,
        "444CrYpCb8ToARGB8888" => packed_with_alpha::<VYU, u8>, "ARGB8888To444CrYpCb8" => into_packed::<VYU, u8>,
        "444CbYpCrA8ToARGB8888" => packed::<UYVA, u8>, "ARGB8888To444CbYpCrA8" => into_packed::<UYVA, u8>,
        "444CrYpCb10ToARGB8888" => packed_with_alpha::<TEN_444, u8>,
        "444CrYpCb10ToARGB16Q12" => packed_with_alpha::<TEN_444, i16>,
        "ARGB8888To444CrYpCb10" => into_packed::<TEN_444, u8>,
        "ARGB16Q12To444CrYpCb10" => into_packed::<TEN_444, i16>,
        "422CrYpCbYpCbYpCbYpCrYpCrYp10ToARGB8888" => packed_with_alpha::<TEN_422, u8>,
        "422CrYpCbYpCbYpCbYpCrYpCrYp10ToARGB16Q12" => packed_with_alpha::<TEN_422, i16>,
        "ARGB8888To422CrYpCbYpCbYpCbYpCrYpCrYp10" => into_packed::<TEN_422, u8>,
        "ARGB16Q12To422CrYpCbYpCbYpCbYpCrYpCrYp10" => into_packed::<TEN_422, i16>,
        "422CbYpCrYp16ToARGB8888" => packed_with_alpha::<SIXTEEN_422, u8>,
        "422CbYpCrYp16ToARGB16U" => packed_with_alpha::<SIXTEEN_422, u16>,
        "ARGB8888To422CbYpCrYp16" => into_packed::<SIXTEEN_422, u8>,
        "ARGB16UTo422CbYpCrYp16" => into_packed::<SIXTEEN_422, u16>,
        "444AYpCbCr16ToARGB8888" => packed::<SIXTEEN_444, u8>, "444AYpCbCr16ToARGB16U" => packed::<SIXTEEN_444, u16>,
        "ARGB8888To444AYpCbCr16" => into_packed::<SIXTEEN_444, u8>,
        "ARGB16UTo444AYpCbCr16" => into_packed::<SIXTEEN_444, u16>,
    );
}
