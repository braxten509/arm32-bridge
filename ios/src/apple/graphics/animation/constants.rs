//! Core Animation exported `NSString` constant symbols and name table.
//!
//! Used by `super::register` to bind Apple's `kCA*` constant symbols into the loader registry, and
//! re-exported as `CONSTANT_NAMES` for 32-bit guest data imports (`crate::iphone_32bit::apple::core_foundation`). Uses
//! `crate::apple::core_data::string` and `crate::loader::symbols`.
//!
//! Main parts, in order: `CONSTANT_NAMES` public table, `CONSTANT_VALUES` name/value mapping, and
//! `register`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

/// Core Animation string constant symbol names (consumed by 32-bit guest data imports).
pub const CONSTANT_NAMES: &[&str] = &[
    "kCAFillModeRemoved",
    "kCAFillModeForwards",
    "kCAFillModeBackwards",
    "kCAFillModeBoth",
    "kCAMediaTimingFunctionLinear",
    "kCAMediaTimingFunctionEaseIn",
    "kCAMediaTimingFunctionEaseOut",
    "kCAMediaTimingFunctionEaseInEaseOut",
    "kCAMediaTimingFunctionDefault",
    "kCAAnimationLinear",
    "kCAAnimationDiscrete",
    "kCAAnimationPaced",
    "kCAAnimationCubic",
    "kCAAnimationCubicPaced",
    "kCAAnimationRotateAuto",
    "kCAAnimationRotateAutoReverse",
    "kCATransition",
    "kCATransitionFade",
    "kCATransitionMoveIn",
    "kCATransitionPush",
    "kCATransitionReveal",
    "kCATransitionFromRight",
    "kCATransitionFromLeft",
    "kCATransitionFromTop",
    "kCATransitionFromBottom",
    "kCAGravityResize",
    "kCAGravityResizeAspect",
    "kCAGravityResizeAspectFill",
    "kCAGravityCenter",
    "kCAGradientLayerAxial",
    "kCALineCapButt",
    "kCALineCapRound",
    "kCALineCapSquare",
    "kCALineJoinMiter",
    "kCALineJoinRound",
    "kCALineJoinBevel",
    "kCAFillRuleNonZero",
    "kCAFillRuleEvenOdd",
];

const CONSTANT_VALUES: &[(&str, &str)] = &[
    ("kCAFillModeRemoved", "removed"),
    ("kCAFillModeForwards", "forwards"),
    ("kCAFillModeBackwards", "backwards"),
    ("kCAFillModeBoth", "both"),
    ("kCAMediaTimingFunctionLinear", "linear"),
    ("kCAMediaTimingFunctionEaseIn", "easeIn"),
    ("kCAMediaTimingFunctionEaseOut", "easeOut"),
    ("kCAMediaTimingFunctionEaseInEaseOut", "easeInEaseOut"),
    ("kCAMediaTimingFunctionDefault", "default"),
    ("kCAAnimationLinear", "linear"),
    ("kCAAnimationDiscrete", "discrete"),
    ("kCAAnimationPaced", "paced"),
    ("kCAAnimationCubic", "cubic"),
    ("kCAAnimationCubicPaced", "cubicPaced"),
    ("kCAAnimationRotateAuto", "auto"),
    ("kCAAnimationRotateAutoReverse", "autoReverse"),
    ("kCATransition", "transition"),
    ("kCATransitionFade", "fade"),
    ("kCATransitionMoveIn", "moveIn"),
    ("kCATransitionPush", "push"),
    ("kCATransitionReveal", "reveal"),
    ("kCATransitionFromRight", "fromRight"),
    ("kCATransitionFromLeft", "fromLeft"),
    ("kCATransitionFromTop", "fromTop"),
    ("kCATransitionFromBottom", "fromBottom"),
    ("kCAGravityResize", "resize"),
    ("kCAGravityResizeAspect", "resizeAspect"),
    ("kCAGravityResizeAspectFill", "resizeAspectFill"),
    ("kCAGravityCenter", "center"),
    ("kCAGradientLayerAxial", "axial"),
    ("kCALineCapButt", "butt"),
    ("kCALineCapRound", "round"),
    ("kCALineCapSquare", "square"),
    ("kCALineJoinMiter", "miter"),
    ("kCALineJoinRound", "round"),
    ("kCALineJoinBevel", "bevel"),
    ("kCAFillRuleNonZero", "non-zero"),
    ("kCAFillRuleEvenOdd", "even-odd"),
    ("CADynamicRangeAutomatic", "automatic"),
    ("CADynamicRangeStandard", "standard"),
    ("CADynamicRangeConstrainedHigh", "constrainedHigh"),
    ("CADynamicRangeHigh", "high"),
];

/// Registers all Core Animation `NSString` constant symbols in `registry`.
pub(super) fn register(registry: &mut Registry) {
    for &(name, value) in CONSTANT_VALUES {
        registry.data(name, leak(string::make(value)));
    }
}
