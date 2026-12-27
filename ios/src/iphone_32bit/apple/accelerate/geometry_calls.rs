//! `vImage` scaling, rotating, shearing, warping and reflecting for 32-bit games.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the geometry calls.
pub(super) fn register() {
    register_all(bridged! {
        "BBi" 'i': "vImageHorizontalReflect_ARGB16F" "vImageHorizontalReflect_ARGB16S"
            "vImageHorizontalReflect_ARGB16U" "vImageHorizontalReflect_ARGB8888" "vImageHorizontalReflect_ARGBFFFF"
            "vImageHorizontalReflect_CbCr16F" "vImageHorizontalReflect_CbCr16S" "vImageHorizontalReflect_CbCr16U"
            "vImageHorizontalReflect_CbCr8" "vImageHorizontalReflect_Planar16F" "vImageHorizontalReflect_Planar16S"
            "vImageHorizontalReflect_Planar16U" "vImageHorizontalReflect_Planar8" "vImageHorizontalReflect_PlanarF"
            "vImageVerticalReflect_ARGB16F" "vImageVerticalReflect_ARGB16S" "vImageVerticalReflect_ARGB16U"
            "vImageVerticalReflect_ARGB8888" "vImageVerticalReflect_ARGBFFFF" "vImageVerticalReflect_CbCr16F"
            "vImageVerticalReflect_CbCr16S" "vImageVerticalReflect_CbCr16U" "vImageVerticalReflect_CbCr8"
            "vImageVerticalReflect_Planar16F" "vImageVerticalReflect_Planar16S" "vImageVerticalReflect_Planar16U"
            "vImageVerticalReflect_Planar8" "vImageVerticalReflect_PlanarF";
        "BBifi" 'i': "vImageRotate90_PlanarF";
        "BBiii" 'i': "vImageRotate90_Planar16F" "vImageRotate90_Planar16S" "vImageRotate90_Planar16U"
            "vImageRotate90_Planar8";
        "BBipi" 'i': "vImageRotate90_ARGB16F" "vImageRotate90_ARGB16S" "vImageRotate90_ARGB16U"
            "vImageRotate90_ARGB8888" "vImageRotate90_ARGBFFFF" "vImageRotate90_CbCr16F" "vImageRotate90_CbCr16S"
            "vImageRotate90_CbCr16U" "vImageRotate90_CbCr8";
        "BBwCfi" 'i': "vImageAffineWarpCG_PlanarF";
        "BBwCii" 'i': "vImageAffineWarpCG_Planar16F" "vImageAffineWarpCG_Planar16S" "vImageAffineWarpCG_Planar16U"
            "vImageAffineWarpCG_Planar8";
        "BBwCpi" 'i': "vImageAffineWarpCG_ARGB16F" "vImageAffineWarpCG_ARGB16S" "vImageAffineWarpCG_ARGB16U"
            "vImageAffineWarpCG_ARGB8888" "vImageAffineWarpCG_ARGBFFFF" "vImageAffineWarpCG_CbCr16F"
            "vImageAffineWarpCG_CbCr16S" "vImageAffineWarpCG_CbCr16U" "vImageAffineWarpCG_CbCr8";
        "BBwffi" 'i': "vImageRotate_PlanarF";
        "BBwfii" 'i': "vImageRotate_Planar16F" "vImageRotate_Planar16S" "vImageRotate_Planar16U"
            "vImageRotate_Planar8";
        "BBwfpi" 'i': "vImageRotate_ARGB16F" "vImageRotate_ARGB16S" "vImageRotate_ARGB16U" "vImageRotate_ARGB8888"
            "vImageRotate_ARGBFFFF" "vImageRotate_CbCr16F" "vImageRotate_CbCr16S" "vImageRotate_CbCr16U"
            "vImageRotate_CbCr8";
        "BBwi" 'i': "vImageScale_ARGB16F" "vImageScale_ARGB16S" "vImageScale_ARGB16U" "vImageScale_ARGB8888"
            "vImageScale_ARGBFFFF" "vImageScale_CbCr16F" "vImageScale_CbCr16S" "vImageScale_CbCr16U"
            "vImageScale_CbCr8" "vImageScale_Planar16F" "vImageScale_Planar16S" "vImageScale_Planar16U"
            "vImageScale_Planar8" "vImageScale_PlanarF";
        "BBwpfi" 'i': "vImageAffineWarpD_PlanarF" "vImageAffineWarp_PlanarF";
        "BBwpifi" 'i': "vImagePerspectiveWarp_PlanarF";
        "BBwpii" 'i': "vImageAffineWarpD_Planar16F" "vImageAffineWarpD_Planar16S" "vImageAffineWarpD_Planar16U"
            "vImageAffineWarpD_Planar8" "vImageAffineWarp_Planar16F" "vImageAffineWarp_Planar16S"
            "vImageAffineWarp_Planar16U" "vImageAffineWarp_Planar8";
        "BBwpiii" 'i': "vImagePerspectiveWarp_Planar16F" "vImagePerspectiveWarp_Planar16S"
            "vImagePerspectiveWarp_Planar16U" "vImagePerspectiveWarp_Planar8";
        "BBwpipi" 'i': "vImagePerspectiveWarp_ARGB16F" "vImagePerspectiveWarp_ARGB16S"
            "vImagePerspectiveWarp_ARGB16U" "vImagePerspectiveWarp_ARGB8888" "vImagePerspectiveWarp_ARGBFFFF"
            "vImagePerspectiveWarp_CbCr16F" "vImagePerspectiveWarp_CbCr16S" "vImagePerspectiveWarp_CbCr16U"
            "vImagePerspectiveWarp_CbCr8";
        "BBwppi" 'i': "vImageAffineWarpD_ARGB16F" "vImageAffineWarpD_ARGB16S" "vImageAffineWarpD_ARGB16U"
            "vImageAffineWarpD_ARGB8888" "vImageAffineWarpD_ARGBFFFF" "vImageAffineWarpD_CbCr16F"
            "vImageAffineWarpD_CbCr16S" "vImageAffineWarpD_CbCr16U" "vImageAffineWarpD_CbCr8"
            "vImageAffineWarp_ARGB16F" "vImageAffineWarp_ARGB16S" "vImageAffineWarp_ARGB16U"
            "vImageAffineWarp_ARGB8888" "vImageAffineWarp_ARGBFFFF" "vImageAffineWarp_CbCr16F"
            "vImageAffineWarp_CbCr16S" "vImageAffineWarp_CbCr16U" "vImageAffineWarp_CbCr8";
        "BBwwddpfi" 'i': "vImageHorizontalShearD_PlanarF" "vImageVerticalShearD_PlanarF";
        "BBwwddpii" 'i': "vImageHorizontalShearD_Planar16F" "vImageHorizontalShearD_Planar16S"
            "vImageHorizontalShearD_Planar16U" "vImageHorizontalShearD_Planar8" "vImageVerticalShearD_Planar16F"
            "vImageVerticalShearD_Planar16S" "vImageVerticalShearD_Planar16U" "vImageVerticalShearD_Planar8";
        "BBwwddppi" 'i': "vImageHorizontalShearD_ARGB16F" "vImageHorizontalShearD_ARGB16S"
            "vImageHorizontalShearD_ARGB16U" "vImageHorizontalShearD_ARGB8888" "vImageHorizontalShearD_ARGBFFFF"
            "vImageHorizontalShearD_CbCr16F" "vImageHorizontalShearD_CbCr16S" "vImageHorizontalShearD_CbCr16U"
            "vImageHorizontalShearD_CbCr8" "vImageVerticalShearD_ARGB16F" "vImageVerticalShearD_ARGB16S"
            "vImageVerticalShearD_ARGB16U" "vImageVerticalShearD_ARGB8888" "vImageVerticalShearD_ARGBFFFF"
            "vImageVerticalShearD_CbCr16F" "vImageVerticalShearD_CbCr16S" "vImageVerticalShearD_CbCr16U"
            "vImageVerticalShearD_CbCr8";
        "BBwwffpfi" 'i': "vImageHorizontalShear_PlanarF" "vImageVerticalShear_PlanarF";
        "BBwwffpii" 'i': "vImageHorizontalShear_Planar16F" "vImageHorizontalShear_Planar16S"
            "vImageHorizontalShear_Planar16U" "vImageHorizontalShear_Planar8" "vImageVerticalShear_Planar16F"
            "vImageVerticalShear_Planar16S" "vImageVerticalShear_Planar16U" "vImageVerticalShear_Planar8";
        "BBwwffppi" 'i': "vImageHorizontalShear_ARGB16F" "vImageHorizontalShear_ARGB16S"
            "vImageHorizontalShear_ARGB16U" "vImageHorizontalShear_ARGB8888" "vImageHorizontalShear_ARGBFFFF"
            "vImageHorizontalShear_CbCr16F" "vImageHorizontalShear_CbCr16S" "vImageHorizontalShear_CbCr16U"
            "vImageHorizontalShear_CbCr8" "vImageVerticalShear_ARGB16F" "vImageVerticalShear_ARGB16S"
            "vImageVerticalShear_ARGB16U" "vImageVerticalShear_ARGB8888" "vImageVerticalShear_ARGBFFFF"
            "vImageVerticalShear_CbCr16F" "vImageVerticalShear_CbCr16S" "vImageVerticalShear_CbCr16U"
            "vImageVerticalShear_CbCr8";
        "pppi" 'i': "vImageGetPerspectiveWarp";
    });
}
