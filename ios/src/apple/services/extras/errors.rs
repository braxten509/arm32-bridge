//! Foundation `NSError` stand-in and Rust constructors for framework error reporting.
//!
//! Used by `super::register` and across Apple framework modules (`audio`, `media`, `services`,
//! and `fw`) via `error` and `error_in`.
//!
//! Uses `crate::apple::shared::{object, self_counted}`, `crate::apple_objects::runtime`, and
//! `crate::fw::{collections, string}`.
//!
//! Main parts, in order: instance field offsets, public `error` and `error_in` constructors,
//! `register`, and Objective-C `NSError` methods.

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::self_counted;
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
        *((object + DOMAIN_OFFSET) as *mut Id) = self_counted::hold(domain);
        *((object + CODE_OFFSET) as *mut isize) = code;
        *((object + USER_INFO_OFFSET) as *mut Id) = self_counted::hold(info);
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
            ("localizedDescription", error_localized_description as usize),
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
        *((object + DOMAIN_OFFSET) as *mut Id) = self_counted::hold(domain);
        *((object + CODE_OFFSET) as *mut isize) = code;
        *((object + USER_INFO_OFFSET) as *mut Id) = self_counted::hold(info);
    }
    object
}

extern "C" fn error_init_with_domain(this: Id, _: Sel, domain: Id, code: isize, info: Id) -> Id {
    unsafe {
        *((this + DOMAIN_OFFSET) as *mut Id) = self_counted::hold(domain);
        *((this + CODE_OFFSET) as *mut isize) = code;
        *((this + USER_INFO_OFFSET) as *mut Id) = self_counted::hold(info);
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

// What the methods below read is asked for by message: Swift's own errors are a subclass that
// keeps its parts in another order and answers for them itself.

fn domain_of(error: Id) -> String {
    string::get(runtime::send(error, "domain", &[]))
}

fn code_of(error: Id) -> isize {
    runtime::send(error, "code", &[]) as isize
}

/// A userInfo string (the reason, the suggestion), nil when the error has none.
fn info_text(error: Id, key: &str) -> Id {
    collections::dictionary_get(runtime::send(error, "userInfo", &[]), string::make(key))
}

/// The text for the player: the error's own, or Apple's standard sentence with the reason or the code.
extern "C" fn error_localized_description(this: Id, _: Sel) -> Id {
    let text = info_text(this, "NSLocalizedDescription");
    if text != 0 {
        return text;
    }
    let reason = runtime::send(this, "localizedFailureReason", &[]);
    let detail = if reason == 0 {
        format!("({} error {}.)", domain_of(this), code_of(this))
    } else {
        string::get(reason)
    };
    string::make(&format!("The operation couldn\u{2019}t be completed. {detail}"))
}

/// The text for logs: `Error Domain=... Code=... "..." UserInfo={...}`.
extern "C" fn error_description(this: Id, _: Sel) -> Id {
    let described = |object: Id| string::get(runtime::send(object, "description", &[]));
    let text = match info_text(this, "NSLocalizedDescription") {
        0 => "(null)".to_string(),
        text => described(text),
    };
    let entries: Vec<String> = collections::dictionary_pairs(runtime::send(this, "userInfo", &[]))
        .into_iter()
        .map(|(key, value)| format!("{}={}", described(key), described(value)))
        .collect();
    let info = if entries.is_empty() {
        String::new()
    } else {
        format!(" UserInfo={{{}}}", entries.join(", "))
    };
    string::make(&format!(
        "Error Domain={} Code={} \"{text}\"{info}",
        domain_of(this),
        code_of(this)
    ))
}

extern "C" fn error_failure_reason(this: Id, _: Sel) -> Id {
    info_text(this, "NSLocalizedFailureReason")
}

extern "C" fn error_recovery_suggestion(this: Id, _: Sel) -> Id {
    info_text(this, "NSLocalizedRecoverySuggestion")
}
