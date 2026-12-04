//! Foundation `NSError` stand-in and Rust constructors for framework error reporting.
//!
//! Used by `super::register` and across Apple framework modules (`audio`, `media`, `services`,
//! and `fw`) via `error` and `error_in`.
//!
//! Uses `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::fw::{collections, string}`.
//!
//! Main parts, in order: instance field offsets, public `error` and `error_in` constructors,
//! `register`, and Objective-C `NSError` methods.

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DOMAIN_OFFSET: usize = 8;
const CODE_OFFSET: usize = 16;
const USER_INFO_OFFSET: usize = 24;

/// Creates an `NSError` with a freshly created domain string, code, and localized description.
pub fn error(domain: &str, code: isize, description: &str) -> Id {
    error_in(string::make(domain), code, description)
}

/// Creates an `NSError` using an existing `domain` string object.
///
/// Framework callers pass exported string constants here so games that compare
/// error domains by pointer identity match them.
pub fn error_in(domain: Id, code: isize, description: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSError"));
    let info = collections::dictionary_from(&[(string::make("NSLocalizedDescription"), string::make(description))]);
    unsafe {
        *((object + DOMAIN_OFFSET) as *mut Id) = domain;
        *((object + CODE_OFFSET) as *mut isize) = code;
        *((object + USER_INFO_OFFSET) as *mut Id) = info;
    }
    object
}

/// Registers the `NSError` class and its methods.
pub(super) fn register() {
    let error_class = define_class("NSError", "NSObject", 32);
    class_methods(
        error_class,
        &[("errorWithDomain:code:userInfo:", error_with_domain as usize)],
    );
    methods(
        error_class,
        &[
            ("initWithDomain:code:userInfo:", error_init_with_domain as usize),
            ("domain", error_domain as usize),
            ("code", error_code as usize),
            ("userInfo", error_user_info as usize),
            ("localizedDescription", error_description as usize),
            ("localizedFailureReason", error_failure_reason as usize),
            ("localizedRecoverySuggestion", error_recovery_suggestion as usize),
            ("description", error_description as usize),
        ],
    );
}

// ----- NSError: { isa, domain, code, userInfo } -----

extern "C" fn error_with_domain(_: Class, _: Sel, domain: Id, code: isize, info: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSError"));
    unsafe {
        *((object + DOMAIN_OFFSET) as *mut Id) = domain;
        *((object + CODE_OFFSET) as *mut isize) = code;
        *((object + USER_INFO_OFFSET) as *mut Id) = info;
    }
    object
}

extern "C" fn error_init_with_domain(this: Id, _: Sel, domain: Id, code: isize, info: Id) -> Id {
    unsafe {
        *((this + DOMAIN_OFFSET) as *mut Id) = domain;
        *((this + CODE_OFFSET) as *mut isize) = code;
        *((this + USER_INFO_OFFSET) as *mut Id) = info;
    }
    this
}

extern "C" fn error_domain(this: Id, _: Sel) -> Id {
    unsafe { *((this + DOMAIN_OFFSET) as *const Id) }
}

extern "C" fn error_code(this: Id, _: Sel) -> isize {
    unsafe { *((this + CODE_OFFSET) as *const isize) }
}

extern "C" fn error_user_info(this: Id, _: Sel) -> Id {
    unsafe { *((this + USER_INFO_OFFSET) as *const Id) }
}

extern "C" fn error_description(this: Id, _: Sel) -> Id {
    let info = error_user_info(this, 0);
    let text = collections::dictionary_get(info, string::make("NSLocalizedDescription"));
    if text != 0 {
        return text;
    }
    string::make(&format!(
        "{} error {}",
        string::get(error_domain(this, 0)),
        error_code(this, 0)
    ))
}

/// A userInfo string (the reason, the suggestion), nil when the error has none.
fn error_info_text(this: Id, key: &str) -> Id {
    collections::dictionary_get(error_user_info(this, 0), string::make(key))
}

extern "C" fn error_failure_reason(this: Id, _: Sel) -> Id {
    error_info_text(this, "NSLocalizedFailureReason")
}

extern "C" fn error_recovery_suggestion(this: Id, _: Sel) -> Id {
    error_info_text(this, "NSLocalizedRecoverySuggestion")
}
