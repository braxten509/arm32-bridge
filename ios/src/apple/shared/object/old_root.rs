//! `Object`, the old root class of `libobjc`.
//!
//! Used by `crate::apple::register` at startup, through `super::define_old_root`. Uses the root method
//! functions of `super` and `crate::apple_objects::runtime`.

use super::{autorelease, class_methods, methods, nothing, release, retain, return_self, ROOT_INSTANCE_SIZE};
use crate::apple_objects::runtime::lock;

/// Defines `Object`, the old root class `libobjc` still has beside `NSObject`.
///
/// It answers only what Apple's does. Programs made with RoboVM (Java) look it up for the base class
/// of all their Objective-C types.
pub fn define_old_root() {
    let old_root = lock().define_class("Object", 0, ROOT_INSTANCE_SIZE);
    methods(
        old_root,
        &[
            ("retain", retain as usize),
            ("release", release as usize),
            ("autorelease", autorelease as usize),
        ],
    );
    class_methods(
        old_root,
        &[
            ("initialize", return_self as usize),
            ("class", return_self as usize),
            ("retain", return_self as usize),
            ("release", nothing as usize),
            ("autorelease", return_self as usize),
        ],
    );
}
