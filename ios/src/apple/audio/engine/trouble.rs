//! How Apple's newer sound system says no: exceptions and errors in its own words.
//!
//! Used by every file of `super` that checks what a game asks for. Uses
//! `crate::apple::core_data::collections` to raise and `crate::apple::services::extras` for errors.
//!
//! Main parts, in order: `refuse` (an exception), and `report` and `report_system` (an `NSError`).

use crate::apple::core_data::collections;
use crate::apple::services::extras;
use crate::apple_objects::runtime::Id;

const DOMAIN: &str = "com.apple.coreaudio.avfaudio";

/// Raises the exception Apple raises when `condition` does not hold.
pub fn refuse(condition: &str) {
    crate::log!("AVAudioEngine: a game broke the rule {condition}");
    collections::raise_named(DOMAIN, format!("required condition is false: {condition}"));
}

/// Stores an error with Apple's `code` where the caller asked for one, and says no.
pub fn report(error: *mut Id, code: i32, what: &str) -> bool {
    report_in(DOMAIN, error, code, what)
}

/// The same for errors that come from the sound system below.
pub fn report_system(error: *mut Id, code: i32, what: &str) -> bool {
    report_in("NSOSStatusErrorDomain", error, code, what)
}

fn report_in(domain: &str, error: *mut Id, code: i32, what: &str) -> bool {
    crate::log!("AVAudioEngine: {what} ({code})");
    if !error.is_null() {
        unsafe { *error = extras::error_autoreleased(domain, code as isize, what) };
    }
    false
}
