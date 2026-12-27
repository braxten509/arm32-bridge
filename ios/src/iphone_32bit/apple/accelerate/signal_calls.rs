//! `vDSP` transforms and filters for 32-bit games.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the vDSP signal calls.
pub(super) fn register() {
    register_all(bridged! {
        "ZlZZww" 'v': "vDSP_zdesamp" "vDSP_zdesampD";
        "ZlZlZlww" 'v': "vDSP_zconv" "vDSP_zconvD";
        "ZlpZww" 'v': "vDSP_zrdesamp" "vDSP_zrdesampD";
        "h" 'v': "vDSP_DFT_DestroySetup" "vDSP_DFT_DestroySetupD" "vDSP_DFT_Interleaved_DestroySetup"
            "vDSP_DFT_Interleaved_DestroySetupD" "vDSP_biquad_DestroySetup" "vDSP_biquad_DestroySetupD"
            "vDSP_biquadm_DestroySetup" "vDSP_biquadm_DestroySetupD" "vDSP_biquadm_ResetState"
            "vDSP_biquadm_ResetStateD" "vDSP_destroy_fftsetup" "vDSP_destroy_fftsetupD";
        "hZlZlZwi" 'v': "vDSP_fft_zopt" "vDSP_fft_zoptD" "vDSP_fft_zropt" "vDSP_fft_zroptD";
        "hZlZlwi" 'v': "vDSP_fft3_zop" "vDSP_fft3_zopD" "vDSP_fft5_zop" "vDSP_fft5_zopD" "vDSP_fft_zop"
            "vDSP_fft_zopD" "vDSP_fft_zrop" "vDSP_fft_zropD";
        "hZlZwi" 'v': "vDSP_fft_zipt" "vDSP_fft_ziptD" "vDSP_fft_zript" "vDSP_fft_zriptD";
        "hZllZllZwwi" 'v': "vDSP_fft2d_zopt" "vDSP_fft2d_zoptD" "vDSP_fft2d_zropt" "vDSP_fft2d_zroptD"
            "vDSP_fftm_zopt" "vDSP_fftm_zoptD" "vDSP_fftm_zropt" "vDSP_fftm_zroptD";
        "hZllZllwwi" 'v': "vDSP_fft2d_zop" "vDSP_fft2d_zopD" "vDSP_fft2d_zrop" "vDSP_fft2d_zropD" "vDSP_fftm_zop"
            "vDSP_fftm_zopD" "vDSP_fftm_zrop" "vDSP_fftm_zropD";
        "hZllZwwi" 'v': "vDSP_fft2d_zipt" "vDSP_fft2d_ziptD" "vDSP_fft2d_zript" "vDSP_fft2d_zriptD"
            "vDSP_fftm_zipt" "vDSP_fftm_ziptD" "vDSP_fftm_zript" "vDSP_fftm_zriptD";
        "hZllwwi" 'v': "vDSP_fft2d_zip" "vDSP_fft2d_zipD" "vDSP_fft2d_zrip" "vDSP_fft2d_zripD" "vDSP_fftm_zip"
            "vDSP_fftm_zipD" "vDSP_fftm_zrip" "vDSP_fftm_zripD";
        "hZlwi" 'v': "vDSP_fft_zip" "vDSP_fft_zipD" "vDSP_fft_zrip" "vDSP_fft_zripD";
        "hh" 'v': "vDSP_biquadm_CopyState" "vDSP_biquadm_CopyStateD";
        "hp" 'v': "vDSP_biquadm_SetActiveFilters" "vDSP_biquadm_SetActiveFiltersD";
        "hpffwwww" 'v': "vDSP_biquadm_SetTargetsDouble" "vDSP_biquadm_SetTargetsDoubleD"
            "vDSP_biquadm_SetTargetsSingle" "vDSP_biquadm_SetTargetsSingleD";
        "hpp" 'v': "vDSP_DCT_Execute" "vDSP_DFT_Interleaved_Execute" "vDSP_DFT_Interleaved_ExecuteD";
        "hpplplw" 'v': "vDSP_biquad" "vDSP_biquadD";
        "hpplppli" 'v': "vDSP_DFT_zop" "vDSP_DFT_zopD";
        "hpppp" 'v': "vDSP_DFT_Execute" "vDSP_DFT_ExecuteD";
        "hpww" 'v': "vDSP_biquad_SetCoefficientsDouble" "vDSP_biquad_SetCoefficientsSingle";
        "hpwwww" 'v': "vDSP_biquadm_SetCoefficientsDouble" "vDSP_biquadm_SetCoefficientsDoubleD"
            "vDSP_biquadm_SetCoefficientsSingle" "vDSP_biquadm_SetCoefficientsSingleD";
        "plplplww" 'v': "vDSP_conv" "vDSP_convD";
        "plpplw" 'v': "vDSP_deq22" "vDSP_deq22D";
        "plppww" 'v': "vDSP_desamp" "vDSP_desampD";
        "ppi" 'v': "vDSP_FFT16_copv" "vDSP_FFT32_copv";
        "ppppi" 'v': "vDSP_FFT16_zopv" "vDSP_FFT32_zopv";
        "pw" 'h': "vDSP_biquad_CreateSetup" "vDSP_biquad_CreateSetupD";
        "pww" 'h': "vDSP_biquadm_CreateSetup" "vDSP_biquadm_CreateSetupD";
        "pwwpp" 'v': "vDSP_f3x3" "vDSP_f3x3D" "vDSP_f5x5" "vDSP_f5x5D";
        "pwwppww" 'v': "vDSP_imgfir" "vDSP_imgfirD";
        "wi" 'h': "vDSP_create_fftsetup" "vDSP_create_fftsetupD";
        "wppppip" 'v': "vDSP_wiener" "vDSP_wienerD";
        "ww" 'h': "vDSP_DFT_CreateSetup" "vDSP_DFT_CreateSetupD";
        "wwi" 'h': "vDSP_DCT_CreateSetup" "vDSP_DFT_zop_CreateSetup" "vDSP_DFT_zop_CreateSetupD"
            "vDSP_DFT_zrop_CreateSetup" "vDSP_DFT_zrop_CreateSetupD";
        "wwii" 'h': "vDSP_DFT_Interleaved_CreateSetup" "vDSP_DFT_Interleaved_CreateSetupD";
    });
}
