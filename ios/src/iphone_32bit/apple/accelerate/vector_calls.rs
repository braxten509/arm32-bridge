//! Plain `vDSP` vector, matrix and reduction calls for 32-bit games.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the vDSP vector calls.
pub(super) fn register() {
    register_all(bridged! {
        "ZZZw" 'v': "vDSP_zcspec" "vDSP_zcspecD";
        "ZZlw" 'v': "vDSP_zvfill" "vDSP_zvfillD";
        "ZlZZlZlw" 'v': "vDSP_zvsma" "vDSP_zvsmaD";
        "ZlZZlw" 'v': "vDSP_zvzsml" "vDSP_zvzsmlD";
        "ZlZlZlZlZlZlw" 'v': "vDSP_zvmmaa" "vDSP_zvmmaaD";
        "ZlZlZlZlw" 'v': "vDSP_zvcma" "vDSP_zvcmaD" "vDSP_zvma" "vDSP_zvmaD";
        "ZlZlZlZlwww" 'v': "vDSP_zmma" "vDSP_zmmaD" "vDSP_zmms" "vDSP_zmmsD" "vDSP_zmsm" "vDSP_zmsmD";
        "ZlZlZlw" 'v': "vDSP_zvadd" "vDSP_zvaddD" "vDSP_zvcmul" "vDSP_zvcmulD" "vDSP_zvdiv" "vDSP_zvdivD"
            "vDSP_zvsub" "vDSP_zvsubD";
        "ZlZlZlwi" 'v': "vDSP_zvmul" "vDSP_zvmulD";
        "ZlZlZlwww" 'v': "vDSP_zmmul" "vDSP_zmmulD";
        "ZlZlZw" 'v': "vDSP_zdotpr" "vDSP_zdotprD" "vDSP_zidotpr" "vDSP_zidotprD";
        "ZlZlw" 'v': "vDSP_zvconj" "vDSP_zvconjD" "vDSP_zvmov" "vDSP_zvmovD" "vDSP_zvneg" "vDSP_zvnegD";
        "ZlplZlw" 'v': "vDSP_zrvadd" "vDSP_zrvaddD" "vDSP_zrvdiv" "vDSP_zrvdivD" "vDSP_zrvmul" "vDSP_zrvmulD"
            "vDSP_zrvsub" "vDSP_zrvsubD";
        "ZlplZw" 'v': "vDSP_zrdotpr" "vDSP_zrdotprD";
        "Zlplplw" 'v': "vDSP_zvmgsa" "vDSP_zvmgsaD";
        "Zlplw" 'v': "vDSP_ztoc" "vDSP_ztocD" "vDSP_zvabs" "vDSP_zvabsD" "vDSP_zvmags" "vDSP_zvmagsD" "vDSP_zvphas"
            "vDSP_zvphasD";
        "Zpw" 'v': "vDSP_zaspec" "vDSP_zaspecD";
        "pZZw" 'v': "vDSP_ztrans" "vDSP_ztransD";
        "plZlw" 'v': "vDSP_ctoz" "vDSP_ctozD";
        "plpWw" 'v': "vDSP_maxmgvi" "vDSP_maxmgviD" "vDSP_maxvi" "vDSP_maxviD" "vDSP_minmgvi" "vDSP_minmgviD"
            "vDSP_minvi" "vDSP_minviD";
        "plplplplplw" 'v': "vDSP_vaam" "vDSP_vaamD" "vDSP_vasbm" "vDSP_vasbmD" "vDSP_vmma" "vDSP_vmmaD"
            "vDSP_vmmsb" "vDSP_vmmsbD" "vDSP_vpythg" "vDSP_vpythgD" "vDSP_vsbsbm" "vDSP_vsbsbmD";
        "plplplplw" 'v': "vDSP_vam" "vDSP_vamD" "vDSP_venvlp" "vDSP_venvlpD" "vDSP_vma" "vDSP_vmaD" "vDSP_vmsb"
            "vDSP_vmsbD" "vDSP_vsbm" "vDSP_vsbmD";
        "plplplppw" 'v': "vDSP_dotpr2" "vDSP_dotpr2D" "vDSP_dotpr2_s1_15" "vDSP_dotpr2_s8_24";
        "plplplw" 'v': "vDSP_vadd" "vDSP_vaddD" "vDSP_vaddi" "vDSP_vcmprs" "vDSP_vcmprsD" "vDSP_vdist"
            "vDSP_vdistD" "vDSP_vdiv" "vDSP_vdivD" "vDSP_vdivi" "vDSP_vmax" "vDSP_vmaxD" "vDSP_vmaxmg"
            "vDSP_vmaxmgD" "vDSP_vmin" "vDSP_vminD" "vDSP_vminmg" "vDSP_vminmgD" "vDSP_vmul" "vDSP_vmulD"
            "vDSP_vsub" "vDSP_vsubD" "vDSP_vtmerg" "vDSP_vtmergD";
        "plplplww" 'v': "vDSP_vgenp" "vDSP_vgenpD" "vDSP_vpoly" "vDSP_vpolyD";
        "plplplwww" 'v': "vDSP_mmul" "vDSP_mmulD";
        "plplpplw" 'v': "vDSP_vasm" "vDSP_vasmD" "vDSP_vintb" "vDSP_vintbD" "vDSP_vmsa" "vDSP_vmsaD" "vDSP_vsbsm"
            "vDSP_vsbsmD";
        "plplppw" 'v': "vDSP_normalize" "vDSP_normalizeD";
        "plplpw" 'v': "vDSP_distancesq" "vDSP_distancesqD" "vDSP_dotpr" "vDSP_dotprD" "vDSP_dotpr_s1_15"
            "vDSP_dotpr_s8_24";
        "plplw" 'v': "vDSP_polar" "vDSP_polarD" "vDSP_rect" "vDSP_rectD" "vDSP_vabs" "vDSP_vabsD" "vDSP_vabsi"
            "vDSP_vdpsp" "vDSP_vfix16" "vDSP_vfix16D" "vDSP_vfix24" "vDSP_vfix32" "vDSP_vfix32D" "vDSP_vfix8"
            "vDSP_vfix8D" "vDSP_vfixr16" "vDSP_vfixr16D" "vDSP_vfixr24" "vDSP_vfixr32" "vDSP_vfixr32D"
            "vDSP_vfixr8" "vDSP_vfixr8D" "vDSP_vfixru16" "vDSP_vfixru16D" "vDSP_vfixru24" "vDSP_vfixru32"
            "vDSP_vfixru32D" "vDSP_vfixru8" "vDSP_vfixru8D" "vDSP_vfixu16" "vDSP_vfixu16D" "vDSP_vfixu24"
            "vDSP_vfixu32" "vDSP_vfixu32D" "vDSP_vfixu8" "vDSP_vfixu8D" "vDSP_vflt16" "vDSP_vflt16D" "vDSP_vflt24"
            "vDSP_vflt32" "vDSP_vflt32D" "vDSP_vflt8" "vDSP_vflt8D" "vDSP_vfltu16" "vDSP_vfltu16D" "vDSP_vfltu24"
            "vDSP_vfltu32" "vDSP_vfltu32D" "vDSP_vfltu8" "vDSP_vfltu8D" "vDSP_vfrac" "vDSP_vfracD" "vDSP_vnabs"
            "vDSP_vnabsD" "vDSP_vneg" "vDSP_vnegD" "vDSP_vspdp" "vDSP_vsq" "vDSP_vsqD" "vDSP_vssq" "vDSP_vssqD"
            "vDSP_vswap" "vDSP_vswapD";
        "plplww" 'v': "vDSP_mtrans" "vDSP_mtransD" "vDSP_vswmax" "vDSP_vswmaxD" "vDSP_vswsum" "vDSP_vswsumD";
        "plpplplw" 'v': "vDSP_vsma" "vDSP_vsmaD" "vDSP_vsmsb" "vDSP_vsmsbD";
        "plpplpplw" 'v': "vDSP_vsmsma" "vDSP_vsmsmaD";
        "plpplw" 'v': "vDSP_vavlin" "vDSP_vavlinD" "vDSP_vfltsm24" "vDSP_vfltsmu24" "vDSP_vrsum" "vDSP_vrsumD"
            "vDSP_vsadd" "vDSP_vsaddD" "vDSP_vsaddi" "vDSP_vsdiv" "vDSP_vsdivD" "vDSP_vsdivi" "vDSP_vsimps"
            "vDSP_vsimpsD" "vDSP_vsmfix24" "vDSP_vsmfixu24" "vDSP_vsmul" "vDSP_vsmulD" "vDSP_vthr" "vDSP_vthrD"
            "vDSP_vthres" "vDSP_vthresD" "vDSP_vtrapz" "vDSP_vtrapzD";
        "plpplwi" 'v': "vDSP_vdbcon" "vDSP_vdbconD";
        "plppplw" 'v': "vDSP_vclip" "vDSP_vclipD" "vDSP_viclip" "vDSP_viclipD" "vDSP_vlim" "vDSP_vlimD"
            "vDSP_vrampmul" "vDSP_vrampmulD" "vDSP_vrampmul_s1_15" "vDSP_vrampmul_s8_24" "vDSP_vrampmuladd"
            "vDSP_vrampmuladdD" "vDSP_vrampmuladd_s1_15" "vDSP_vrampmuladd_s8_24" "vDSP_vsmsa" "vDSP_vsmsaD"
            "vDSP_vthrsc" "vDSP_vthrscD";
        "plppplwWW" 'v': "vDSP_vclipc" "vDSP_vclipcD";
        "plpppwplw" 'v': "vDSP_vtabi" "vDSP_vtabiD";
        "plppw" 'v': "vDSP_sve_svesq" "vDSP_sve_svesqD";
        "plpw" 'v': "vDSP_maxmgv" "vDSP_maxmgvD" "vDSP_maxv" "vDSP_maxvD" "vDSP_meamgv" "vDSP_meamgvD" "vDSP_meanv"
            "vDSP_meanvD" "vDSP_measqv" "vDSP_measqvD" "vDSP_minmgv" "vDSP_minmgvD" "vDSP_minv" "vDSP_minvD"
            "vDSP_mvessq" "vDSP_mvessqD" "vDSP_rmsqv" "vDSP_rmsqvD" "vDSP_sve" "vDSP_sveD" "vDSP_svemg"
            "vDSP_svemgD" "vDSP_svesq" "vDSP_svesqD" "vDSP_svs" "vDSP_svsD";
        "plw" 'v': "vDSP_vclr" "vDSP_vclrD" "vDSP_vrvrs" "vDSP_vrvrsD";
        "plwWWw" 'v': "vDSP_nzcros" "vDSP_nzcrosD";
        "ppZpw" 'v': "vDSP_zcoher" "vDSP_zcoherD";
        "pplplw" 'v': "vDSP_svdiv" "vDSP_svdivD" "vDSP_vindex" "vDSP_vindexD";
        "pplplww" 'v': "vDSP_vlint" "vDSP_vlintD" "vDSP_vqint" "vDSP_vqintD";
        "pplpppplw" 'v': "vDSP_vrampmul2" "vDSP_vrampmul2D" "vDSP_vrampmul2_s1_15" "vDSP_vrampmul2_s8_24"
            "vDSP_vrampmuladd2" "vDSP_vrampmuladd2D" "vDSP_vrampmuladd2_s1_15" "vDSP_vrampmuladd2_s8_24";
        "pplw" 'v': "vDSP_vfill" "vDSP_vfillD" "vDSP_vfilli";
        "ppplw" 'v': "vDSP_vgen" "vDSP_vgenD" "vDSP_vramp" "vDSP_vrampD";
        "ppwwww" 'v': "vDSP_mmov" "vDSP_mmovD";
        "pwi" 'v': "vDSP_blkman_window" "vDSP_blkman_windowD" "vDSP_hamm_window" "vDSP_hamm_windowD"
            "vDSP_hann_window" "vDSP_hann_windowD" "vDSP_vsort" "vDSP_vsortD";
    });
}
