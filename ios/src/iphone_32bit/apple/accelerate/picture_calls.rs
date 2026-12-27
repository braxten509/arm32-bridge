//! The other `vImage` calls of 32-bit games that need no hand work.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the vImage calls.
pub(super) fn register() {
    register_all(bridged! {
        "BBBBBBi" 'i': "vImageAlphaBlend_Planar8" "vImageAlphaBlend_PlanarF";
        "BBBBi" 'i': "vImagePremultipliedAlphaBlend_Planar8" "vImagePremultipliedAlphaBlend_PlanarF";
        "BBBi" 'i': "vImageAlphaBlend_ARGB8888" "vImageAlphaBlend_ARGBFFFF"
            "vImageAlphaBlend_NonpremultipliedToPremultiplied_ARGB8888"
            "vImageAlphaBlend_NonpremultipliedToPremultiplied_ARGBFFFF" "vImageClipToAlpha_Planar8"
            "vImageClipToAlpha_PlanarF" "vImagePremultipliedAlphaBlendDarken_RGBA8888"
            "vImagePremultipliedAlphaBlendLighten_RGBA8888" "vImagePremultipliedAlphaBlendMultiply_RGBA8888"
            "vImagePremultipliedAlphaBlendScreen_RGBA8888" "vImagePremultipliedAlphaBlend_ARGB8888"
            "vImagePremultipliedAlphaBlend_ARGBFFFF" "vImagePremultipliedAlphaBlend_BGRA8888"
            "vImagePremultipliedAlphaBlend_BGRAFFFF" "vImagePremultiplyData_Planar8"
            "vImagePremultiplyData_PlanarF" "vImageUnpremultiplyData_Planar8" "vImageUnpremultiplyData_PlanarF";
        "BBBii" 'i': "vImageOverwriteChannels_ARGB8888" "vImageOverwriteChannels_ARGBFFFF"
            "vImageSelectChannels_ARGB8888" "vImageSelectChannels_ARGBFFFF";
        "BBBpii" 'i': "vImagePremultipliedAlphaBlendWithPermute_ARGB8888"
            "vImagePremultipliedAlphaBlendWithPermute_RGBA8888";
        "BBfBBi" 'i': "vImagePremultipliedConstAlphaBlend_PlanarF";
        "BBhi" 'i': "vImageGamma_Planar8toPlanarF" "vImageGamma_PlanarF" "vImageGamma_PlanarFtoPlanar8";
        "BBi" 'i': "vImageByteSwap_Planar16U" "vImageClipToAlpha_ARGB8888" "vImageClipToAlpha_ARGBFFFF"
            "vImageClipToAlpha_RGBA8888" "vImageClipToAlpha_RGBAFFFF" "vImageContrastStretch_ARGB8888"
            "vImageContrastStretch_Planar8" "vImageEqualization_ARGB8888" "vImageEqualization_Planar8"
            "vImagePremultiplyData_ARGB16F" "vImagePremultiplyData_ARGB16U" "vImagePremultiplyData_ARGB8888"
            "vImagePremultiplyData_ARGBFFFF" "vImagePremultiplyData_RGBA16F" "vImagePremultiplyData_RGBA16U"
            "vImagePremultiplyData_RGBA8888" "vImagePremultiplyData_RGBAFFFF" "vImageUnpremultiplyData_ARGB16F"
            "vImageUnpremultiplyData_ARGB16U" "vImageUnpremultiplyData_ARGB8888" "vImageUnpremultiplyData_ARGBFFFF"
            "vImageUnpremultiplyData_RGBA16F" "vImageUnpremultiplyData_RGBA16U" "vImageUnpremultiplyData_RGBA8888"
            "vImageUnpremultiplyData_RGBAFFFF";
        "BBiBBi" 'i': "vImagePremultipliedConstAlphaBlend_Planar8";
        "BBiii" 'i': "vImageEndsInContrastStretch_Planar8";
        "BBli" 'i': "vImageExtractChannel_ARGB16F" "vImageExtractChannel_ARGB16U" "vImageExtractChannel_ARGB8888"
            "vImageExtractChannel_ARGBFFFF";
        "BBpfpfi" 'i': "vImagePiecewiseGamma_PlanarF" "vImagePiecewiseGamma_PlanarFtoPlanar8"
            "vImageSymmetricPiecewiseGamma_PlanarF";
        "BBpfpii" 'i': "vImagePiecewiseGamma_Planar16Q12toPlanar8" "vImagePiecewiseGamma_Planar8"
            "vImagePiecewiseGamma_Planar8toPlanar16Q12" "vImagePiecewiseGamma_Planar8toPlanarF"
            "vImageSymmetricPiecewiseGamma_Planar16Q12";
        "BBpi" 'i': "vImageLookupTable_Planar16" "vImageLookupTable_Planar8toPlanar128"
            "vImageLookupTable_Planar8toPlanar16" "vImageLookupTable_Planar8toPlanar24"
            "vImageLookupTable_Planar8toPlanar48" "vImageLookupTable_Planar8toPlanar96"
            "vImageLookupTable_Planar8toPlanarF" "vImageLookupTable_PlanarFtoPlanar8"
            "vImagePermuteChannels_ARGB16F" "vImagePermuteChannels_ARGB16U" "vImagePermuteChannels_ARGB8888"
            "vImagePermuteChannels_ARGBFFFF" "vImagePermuteChannels_RGB888" "vImageTableLookUp_Planar8";
        "BBpii" 'i': "vImageFlatten_ARGB8888" "vImageFlatten_ARGB8888ToRGB888" "vImageFlatten_ARGBFFFF"
            "vImageFlatten_ARGBFFFFToRGBFFF" "vImageFlatten_BGRA8888ToRGB888" "vImageFlatten_BGRAFFFFToRGBFFF"
            "vImageFlatten_RGBA8888" "vImageFlatten_RGBA8888ToRGB888" "vImageFlatten_RGBAFFFF"
            "vImageFlatten_RGBAFFFFToRGBFFF";
        "BBpipi" 'i': "vImagePermuteChannelsWithMaskedInsert_ARGB16F"
            "vImagePermuteChannelsWithMaskedInsert_ARGB16U" "vImagePermuteChannelsWithMaskedInsert_ARGB8888"
            "vImagePermuteChannelsWithMaskedInsert_ARGBFFFF";
        "BBpipii" 'i': "vImageMatrixMultiply_ARGB8888ToPlanar8";
        "BBpippi" 'i': "vImageMatrixMultiply_ARGB16S" "vImageMatrixMultiply_ARGB8888";
        "BBppfi" 'i': "vImageMatrixMultiply_ARGBFFFFToPlanarF";
        "BBppi" 'i': "vImageEndsInContrastStretch_ARGB8888";
        "BBpppi" 'i': "vImageMatrixMultiply_ARGBFFFF";
        "BBppppi" 'i': "vImageTableLookUp_ARGB8888";
        "BBpwffi" 'i': "vImageInterpolatedLookupTable_PlanarF";
        "BBwi" 'i': "vImageCopyBuffer";
        "BBwiffi" 'i': "vImageContrastStretch_ARGBFFFF" "vImageContrastStretch_PlanarF"
            "vImageEqualization_ARGBFFFF" "vImageEqualization_PlanarF";
        "BBwiiiffi" 'i': "vImageEndsInContrastStretch_PlanarF";
        "BBwppiffi" 'i': "vImageEndsInContrastStretch_ARGBFFFF";
        "BBwwpwwi" 'i': "vImageDilate_ARGB8888" "vImageDilate_ARGBFFFF" "vImageDilate_Planar8"
            "vImageDilate_PlanarF" "vImageErode_ARGB8888" "vImageErode_ARGBFFFF" "vImageErode_Planar8"
            "vImageErode_PlanarF";
        "BBwwwiiii" 'i': "vImageBoxConvolve_Planar8" "vImageTentConvolve_Planar8";
        "BBwwwiipi" 'i': "vImageBoxConvolve_ARGB8888" "vImageTentConvolve_ARGB8888";
        "BBwwwpiiffi" 'i': "vImageConvolveWithBias_PlanarF" "vImageConvolveWithBias_PlanarF_wrapper";
        "BBwwwpiifi" 'i': "vImageConvolve_PlanarF" "vImageConvolve_PlanarF_wrapper";
        "BBwwwpiifii" 'i': "vImageConvolveWithBias_Planar16F";
        "BBwwwpiifpi" 'i': "vImageConvolveWithBias_ARGB16F" "vImageConvolveWithBias_ARGBFFFF"
            "vImageConvolveWithBias_ARGBFFFF_wrapper";
        "BBwwwpiiii" 'i': "vImageConvolve_Planar16F";
        "BBwwwpiiiii" 'i': "vImageConvolve_Planar16S" "vImageConvolve_Planar16U" "vImageConvolve_Planar8";
        "BBwwwpiiiiii" 'i': "vImageConvolveWithBias_Planar16S" "vImageConvolveWithBias_Planar16U"
            "vImageConvolveWithBias_Planar8";
        "BBwwwpiiiipi" 'i': "vImageConvolveWithBias_ARGB16S" "vImageConvolveWithBias_ARGB16U"
            "vImageConvolveWithBias_ARGB8888";
        "BBwwwpiiipi" 'i': "vImageConvolve_ARGB16S" "vImageConvolve_ARGB16U" "vImageConvolve_ARGB8888";
        "BBwwwpiipi" 'i': "vImageConvolveFloatKernel_ARGB8888" "vImageConvolve_ARGB16F" "vImageConvolve_ARGBFFFF"
            "vImageConvolve_ARGBFFFF_wrapper";
        "BBwwwpiippi" 'i': "vImageConvolveMultiKernel_ARGBFFFF";
        "BBwwwpiipppi" 'i': "vImageConvolveMultiKernel_ARGB8888";
        "BBwwwpipiffi" 'i': "vImageSepConvolve_PlanarF";
        "BBwwwpipifii" 'i': "vImageSepConvolve_Planar16F" "vImageSepConvolve_Planar16U" "vImageSepConvolve_Planar8";
        "BBwwwpipifpi" 'i': "vImageSepConvolve_ARGB16F" "vImageSepConvolve_ARGB8888" "vImageSepConvolve_ARGBFFFF";
        "BBwwwppiiiifii" 'i': "vImageRichardsonLucyDeConvolve_PlanarF";
        "BBwwwppiiiiiiiii" 'i': "vImageRichardsonLucyDeConvolve_Planar8";
        "BBwwwppiiiiiipii" 'i': "vImageRichardsonLucyDeConvolve_ARGB8888";
        "BBwwwppiiiipii" 'i': "vImageRichardsonLucyDeConvolve_ARGBFFFF";
        "BBwwwwwi" 'i': "vImageMax_ARGB8888" "vImageMax_ARGBFFFF" "vImageMax_Planar8" "vImageMax_PlanarF"
            "vImageMin_ARGB8888" "vImageMin_ARGBFFFF" "vImageMin_Planar8" "vImageMin_PlanarF";
        "BfBBi" 'i': "vImagePremultipliedConstAlphaBlend_ARGBFFFF";
        "BiBBi" 'i': "vImagePremultipliedConstAlphaBlend_ARGB8888";
        "Bpi" 'i': "vImageBufferFill_ARGB16F" "vImageBufferFill_ARGB16S" "vImageBufferFill_ARGB16U"
            "vImageBufferFill_ARGB8888" "vImageBufferFill_ARGBFFFF" "vImageBufferFill_CbCr16F"
            "vImageBufferFill_CbCr16S" "vImageBufferFill_CbCr16U" "vImageBufferFill_CbCr8";
        "Bwwwiii" 'i': "vImageFloodFill_Planar16U" "vImageFloodFill_Planar8";
        "Bwwwpii" 'i': "vImageFloodFill_ARGB16U" "vImageFloodFill_ARGB8888";
        "fBBii" 'i': "vImageOverwriteChannelsWithScalar_ARGBFFFF";
        "fBi" 'i': "vImageOverwriteChannelsWithScalar_PlanarF";
        "fii" 'h': "vImageCreateGammaFunction";
        "fwfi" 'i': "vImageGetResamplingFilterSize";
        "h" 'v': "vImageDestroyGammaFunction";
        "iBBii" 'i': "vImageOverwriteChannelsWithScalar_ARGB8888";
        "iBi" 'i': "vImageOverwriteChannelsWithScalar_Planar16F" "vImageOverwriteChannelsWithScalar_Planar16S"
            "vImageOverwriteChannelsWithScalar_Planar16U" "vImageOverwriteChannelsWithScalar_Planar8";
        "ipooi" 'o': "vImageCVImageFormat_Create";
        "o" 'L': "vImageCVImageFormat_GetChannelNames";
        "o" 'i': "vImageCVImageFormat_GetAlphaHint" "vImageCVImageFormat_GetChannelCount"
            "vImageCVImageFormat_GetFormatTypeCode" "vImageCVImageFormat_GetImageFormatType"
            "vImageCVImageFormat_GetUserData";
        "o" 'o': "vImageCVImageFormat_Copy" "vImageCVImageFormat_CreateWithCVPixelBuffer"
            "vImageCVImageFormat_GetChromaSiting" "vImageCVImageFormat_GetColorSpace" "vImageCVImageFormat_Retain"
            "vImageMultidimensionalTable_Retain";
        "o" 'v': "vImageCVImageFormat_Release" "vImageMultidimensionalTable_Release";
        "oi" 'i': "vImageCVImageFormat_SetAlphaHint";
        "oo" 'i': "vImageCVImageFormat_SetChromaSiting" "vImageCVImageFormat_SetColorSpace";
        "op" 'M': "vImageCVImageFormat_GetConversionMatrix";
        "opi" 'i': "vImageCVImageFormat_CopyConversionMatrix";
        "oww" 'i': "vImageCVImageFormat_SetUserData";
        "pBBii" 'i': "vImageOverwriteChannelsWithPixel_ARGB16F" "vImageOverwriteChannelsWithPixel_ARGB16U"
            "vImageOverwriteChannelsWithPixel_ARGB8888" "vImageOverwriteChannelsWithPixel_ARGBFFFF";
        "pi" 'i': "vImageGetResamplingFilterExtent";
        "piipiiW" 'o': "vImageMultidimensionalTable_Create";
    });
}
