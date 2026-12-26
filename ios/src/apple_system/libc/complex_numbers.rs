//! C's complex numbers (`cabs`, `cexp`, `cpow`...), in full, single and `long double` form.
//!
//! Used by `super::register`. Uses the host's `libm`, which passes the two halves in the same
//! registers as Apple does, and `crate::loader::symbols`.
//!
//! Main parts, in order: the host's functions and `register`.

use crate::loader::symbols::Registry;

/// Registers each host function under its own name; on Apple's 64-bit ARM `long double` is `double`.
macro_rules! complex_functions {
    ($registry:ident, $($full:ident $single:ident $long:literal),* $(,)?) => {
        extern "C" {
            $( fn $full(); fn $single(); )*
        }
        $(
            $registry.function(stringify!($full), $full as usize);
            $registry.function(stringify!($single), $single as usize);
            $registry.function($long, $full as usize);
        )*
    };
}

pub(super) fn register(registry: &mut Registry) {
    complex_functions!(
        registry,
        cabs cabsf "cabsl",
        cacos cacosf "cacosl",
        cacosh cacoshf "cacoshl",
        carg cargf "cargl",
        casin casinf "casinl",
        casinh casinhf "casinhl",
        catan catanf "catanl",
        catanh catanhf "catanhl",
        ccos ccosf "ccosl",
        ccosh ccoshf "ccoshl",
        cexp cexpf "cexpl",
        cimag cimagf "cimagl",
        clog clogf "clogl",
        conj conjf "conjl",
        cpow cpowf "cpowl",
        cproj cprojf "cprojl",
        creal crealf "creall",
        csin csinf "csinl",
        csinh csinhf "csinhl",
        csqrt csqrtf "csqrtl",
        ctan ctanf "ctanl",
        ctanh ctanhf "ctanhl",
    );
}
