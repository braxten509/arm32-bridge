//! Shared no-op and default Objective-C method stubs for Apple classes.
//!
//! Used by Apple framework modules (such as unavailable services, Game Center,
//! and StoreKit) so identical do-nothing method handlers live in one place.
//! Main parts, in order: empty return stubs, boolean/nil stubs, and argument-ignoring setters.

use crate::apple_objects::runtime::{Class, Id, Sel};

/// Instance method that does nothing.
pub extern "C" fn return_nothing(_instance: Id, _selector: Sel) {}

/// Instance method that returns `nil` (0).
pub extern "C" fn return_nil(_instance: Id, _selector: Sel) -> Id {
    0
}

/// Instance method that returns `false`.
pub extern "C" fn return_false(_instance: Id, _selector: Sel) -> bool {
    false
}

/// Instance method that returns `true`.
pub extern "C" fn return_true(_instance: Id, _selector: Sel) -> bool {
    true
}

/// Class method that returns `false`.
pub extern "C" fn class_return_false(_class: Class, _selector: Sel) -> bool {
    false
}

/// Class method that returns `nil` (0).
pub extern "C" fn class_return_nil(_class: Class, _selector: Sel) -> Id {
    0
}

/// Instance method accepting one object argument and returning `false`.
pub extern "C" fn return_false_for_object(_instance: Id, _selector: Sel, _value: Id) -> bool {
    false
}

/// Instance setter accepting one object argument and doing nothing.
pub extern "C" fn ignore_object(_instance: Id, _selector: Sel, _value: Id) {}

/// Instance setter accepting one boolean byte argument and doing nothing.
pub extern "C" fn ignore_bool(_instance: Id, _selector: Sel, _value: u8) {}

/// Instance setter accepting one integer argument and doing nothing.
pub extern "C" fn ignore_integer(_instance: Id, _selector: Sel, _value: isize) {}

/// Instance setter accepting one floating-point argument and doing nothing.
pub extern "C" fn ignore_double(_instance: Id, _selector: Sel, _value: f64) {}

/// Instance method accepting three object arguments and doing nothing.
pub extern "C" fn ignore_three_objects(_instance: Id, _selector: Sel, _first: Id, _second: Id, _third: Id) {}
