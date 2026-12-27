//! `vForce` for 32-bit games: every argument is an address.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the vForce calls.
pub(super) fn register() {
    register_all(bridged! {
        "ppp" 'v': "vvacos" "vvacosf" "vvacosh" "vvacoshf" "vvasin" "vvasinf" "vvasinh" "vvasinhf" "vvatan"
            "vvatanf" "vvatanh" "vvatanhf" "vvcbrt" "vvcbrtf" "vvceil" "vvceilf" "vvcos" "vvcosf" "vvcosh"
            "vvcoshf" "vvcosisin" "vvcosisinf" "vvcospi" "vvcospif" "vvexp" "vvexp2" "vvexp2f" "vvexpf" "vvexpm1"
            "vvexpm1f" "vvfabs" "vvfabsf" "vvfloor" "vvfloorf" "vvint" "vvintf" "vvlog" "vvlog10" "vvlog10f"
            "vvlog1p" "vvlog1pf" "vvlog2" "vvlog2f" "vvlogb" "vvlogbf" "vvlogf" "vvnint" "vvnintf" "vvrec" "vvrecf"
            "vvrsqrt" "vvrsqrtf" "vvsin" "vvsinf" "vvsinh" "vvsinhf" "vvsinpi" "vvsinpif" "vvsqrt" "vvsqrtf"
            "vvtan" "vvtanf" "vvtanh" "vvtanhf" "vvtanpi" "vvtanpif" "vvtrunc" "vvtruncf";
        "pppp" 'v': "vvatan2" "vvatan2f" "vvcopysign" "vvcopysignf" "vvdiv" "vvdivf" "vvfmod" "vvfmodf"
            "vvnextafter" "vvnextafterf" "vvpow" "vvpowf" "vvpows" "vvpowsf" "vvremainder" "vvremainderf"
            "vvsincos" "vvsincosf";
    });
}
