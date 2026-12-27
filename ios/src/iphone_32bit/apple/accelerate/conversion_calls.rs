//! `vImage` format conversions for 32-bit games.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the conversion calls.
pub(super) fn register() {
    register_all(bridged! {
        "BBBBBi" 'i': "vImageConvert_ARGB1555toPlanar8" "vImageConvert_ARGB16UtoPlanar16U"
            "vImageConvert_ARGB8888toPlanar8" "vImageConvert_ARGBFFFFtoPlanarF" "vImageConvert_Planar16UtoARGB16U"
            "vImageConvert_Planar8toARGB1555" "vImageConvert_Planar8toARGB8888" "vImageConvert_PlanarFtoARGBFFFF";
        "BBBBBppi" 'i': "vImageConvert_ARGB8888toPlanarF" "vImageConvert_ARGBFFFFtoPlanar8"
            "vImageConvert_Planar8toARGBFFFF" "vImageConvert_PlanarFToARGB8888";
        "BBBBi" 'i': "vImageConvert_BGRX8888ToPlanar8" "vImageConvert_BGRXFFFFToPlanarF"
            "vImageConvert_Planar16UtoRGB16U" "vImageConvert_Planar8toRGB565" "vImageConvert_Planar8toRGB888"
            "vImageConvert_PlanarFtoRGBFFF" "vImageConvert_RGB16UtoPlanar16U" "vImageConvert_RGB565toPlanar8"
            "vImageConvert_RGB888toPlanar8" "vImageConvert_RGBFFFtoPlanarF" "vImageConvert_XRGB8888ToPlanar8"
            "vImageConvert_XRGBFFFFToPlanarF";
        "BBBBppi" 'i': "vImageConvert_ARGB8888To420Yp8_Cb8_Cr8";
        "BBBBppii" 'i': "vImageConvert_420Yp8_Cb8_Cr8ToARGB8888";
        "BBBfBi" 'i': "vImageConvert_PlanarFToBGRXFFFF";
        "BBBiBi" 'i': "vImageConvert_Planar8ToBGRX8888";
        "BBBppi" 'i': "vImageConvert_422CbYpCrYp8_AA8ToARGB8888" "vImageConvert_ARGB8888To420Yp8_CbCr8"
            "vImageConvert_ARGB8888To422CbYpCrYp8_AA8";
        "BBBppii" 'i': "vImageConvert_420Yp8_CbCr8ToARGB8888";
        "BBfBii" 'i': "vImageConvert_RGBFFFtoARGBFFFF" "vImageConvert_RGBFFFtoBGRAFFFF"
            "vImageConvert_RGBFFFtoRGBAFFFF";
        "BBffi" 'i': "vImageConvert_16SToF" "vImageConvert_16UToF" "vImageConvert_FTo16S" "vImageConvert_FTo16U"
            "vImageConvert_Planar8toPlanarF" "vImageConvert_PlanarFtoPlanar8";
        "BBffii" 'i': "vImageConvert_PlanarFtoPlanar8_dithered";
        "BBi" 'i': "vImageConvert_12UTo16U" "vImageConvert_16Fto16Q12" "vImageConvert_16Fto16U"
            "vImageConvert_16Q12to16F" "vImageConvert_16Q12to16U" "vImageConvert_16Q12to8" "vImageConvert_16Q12toF"
            "vImageConvert_16Q12toPlanar8" "vImageConvert_16UTo12U" "vImageConvert_16UToPlanar8"
            "vImageConvert_16Uto16F" "vImageConvert_16Uto16Q12" "vImageConvert_16UtoPlanar8"
            "vImageConvert_8to16Q12" "vImageConvert_ARGB1555toARGB8888" "vImageConvert_ARGB16UtoRGB16U"
            "vImageConvert_ARGB8888toARGB1555" "vImageConvert_ARGB8888toBGR888" "vImageConvert_ARGB8888toRGB565"
            "vImageConvert_ARGB8888toRGB888" "vImageConvert_ARGBFFFFtoRGBFFF" "vImageConvert_BGRA16UtoRGB16U"
            "vImageConvert_BGRA8888toBGR888" "vImageConvert_BGRA8888toRGB565" "vImageConvert_BGRA8888toRGB888"
            "vImageConvert_BGRAFFFFtoRGBFFF" "vImageConvert_FTo16Q12" "vImageConvert_Planar16FtoPlanar8"
            "vImageConvert_Planar16FtoPlanarF" "vImageConvert_Planar1toPlanar8" "vImageConvert_Planar2toPlanar8"
            "vImageConvert_Planar4toPlanar8" "vImageConvert_Planar8To16U" "vImageConvert_Planar8to16Q12"
            "vImageConvert_Planar8to16U" "vImageConvert_Planar8toPlanar16F" "vImageConvert_PlanarFtoPlanar16F"
            "vImageConvert_RGB565toRGB888" "vImageConvert_RGB888toRGB565" "vImageConvert_RGB888toRGBA5551"
            "vImageConvert_RGBA16UtoRGB16U" "vImageConvert_RGBA5551toRGB888" "vImageConvert_RGBA5551toRGBA8888"
            "vImageConvert_RGBA8888toBGR888" "vImageConvert_RGBA8888toRGB565" "vImageConvert_RGBA8888toRGB888"
            "vImageConvert_RGBA8888toRGBA5551" "vImageConvert_RGBAFFFFtoRGBFFF";
        "BBiBii" 'i': "vImageConvert_RGB16UtoARGB16U" "vImageConvert_RGB16UtoBGRA16U"
            "vImageConvert_RGB16UtoRGBA16U" "vImageConvert_RGB888toARGB8888" "vImageConvert_RGB888toBGRA8888"
            "vImageConvert_RGB888toRGBA8888";
        "BBii" 'i': "vImageConvert_ARGB16UtoARGB8888_dithered" "vImageConvert_ARGB8888toRGB565_dithered"
            "vImageConvert_BGRA8888toRGB565_dithered" "vImageConvert_Planar16FtoPlanar8_dithered"
            "vImageConvert_Planar16UtoPlanar8_dithered" "vImageConvert_RGB16UtoRGB888_dithered"
            "vImageConvert_RGB888toRGB565_dithered" "vImageConvert_RGBA8888toRGB565_dithered";
        "BBiiiipi" 'i': "vImageConvert_ARGB16UToARGB2101010" "vImageConvert_ARGB16UToRGBA1010102"
            "vImageConvert_ARGB8888ToARGB2101010" "vImageConvert_ARGB8888ToRGBA1010102";
        "BBiipi" 'i': "vImageConvert_ARGB2101010ToARGB16U" "vImageConvert_ARGB2101010ToARGB8888"
            "vImageConvert_RGBA1010102ToARGB16U" "vImageConvert_RGBA1010102ToARGB8888";
        "BBpi" 'i': "vImageConvert_Indexed1toPlanar8" "vImageConvert_Indexed2toPlanar8"
            "vImageConvert_Indexed4toPlanar8";
        "BBppi" 'i': "vImageConvert_444AYpCbCr16ToARGB16U" "vImageConvert_444AYpCbCr16ToARGB8888"
            "vImageConvert_444AYpCbCr8ToARGB8888" "vImageConvert_444CbYpCrA8ToARGB8888"
            "vImageConvert_ARGB16Q12To422CrYpCbYpCbYpCbYpCrYpCrYp10" "vImageConvert_ARGB16Q12To444CrYpCb10"
            "vImageConvert_ARGB16UTo422CbYpCrYp16" "vImageConvert_ARGB16UTo444AYpCbCr16"
            "vImageConvert_ARGB8888To422CbYpCrYp16" "vImageConvert_ARGB8888To422CbYpCrYp8"
            "vImageConvert_ARGB8888To422CrYpCbYpCbYpCbYpCrYpCrYp10" "vImageConvert_ARGB8888To422YpCbYpCr8"
            "vImageConvert_ARGB8888To444AYpCbCr16" "vImageConvert_ARGB8888To444AYpCbCr8"
            "vImageConvert_ARGB8888To444CbYpCrA8" "vImageConvert_ARGB8888To444CrYpCb10"
            "vImageConvert_ARGB8888To444CrYpCb8";
        "BBppii" 'i': "vImageConvert_422CbYpCrYp16ToARGB16U" "vImageConvert_422CbYpCrYp16ToARGB8888"
            "vImageConvert_422CbYpCrYp8ToARGB8888" "vImageConvert_422CrYpCbYpCbYpCbYpCrYpCrYp10ToARGB16Q12"
            "vImageConvert_422CrYpCbYpCbYpCbYpCrYpCrYp10ToARGB8888" "vImageConvert_422YpCbYpCr8ToARGB8888"
            "vImageConvert_444CrYpCb10ToARGB16Q12" "vImageConvert_444CrYpCb10ToARGB8888"
            "vImageConvert_444CrYpCb8ToARGB8888" "vImageConvert_ARGBFFFFtoARGB8888_dithered"
            "vImageConvert_RGBFFFtoRGB888_dithered";
        "BBwii" 'i': "vImageConvert_Planar8toPlanar1" "vImageConvert_Planar8toPlanar2"
            "vImageConvert_Planar8toPlanar4";
        "BBwpii" 'i': "vImageConvert_Planar8toIndexed1" "vImageConvert_Planar8toIndexed2"
            "vImageConvert_Planar8toIndexed4";
        "fBBBBi" 'i': "vImageConvert_PlanarFToXRGBFFFF";
        "iBBBBi" 'i': "vImageConvert_Planar8ToXRGB8888";
        "iBBi" 'i': "vImageConvert_RGB565toARGB8888" "vImageConvert_RGB565toBGRA8888"
            "vImageConvert_RGB565toRGBA8888";
        "o" 'L': "vImageConverter_GetDestinationBufferOrder" "vImageConverter_GetSourceBufferOrder";
        "o" 'i': "vImageConverter_GetNumberOfDestinationBuffers" "vImageConverter_GetNumberOfSourceBuffers";
        "o" 'o': "vImageConverter_Retain";
        "o" 'v': "vImageConverter_Release";
        "owwi" 'i': "vImageConverter_MustOperateOutOfPlace";
        "pppiii" 'i': "vImageConvert_ARGBToYpCbCr_GenerateConversion"
            "vImageConvert_YpCbCrToARGB_GenerateConversion";
    });
}
