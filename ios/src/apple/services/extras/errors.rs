//! Foundation `NSError` stand-in and Rust constructors for framework error reporting.
//!
//! Used by `super::register` and across Apple framework modules (`audio`, `media`, `services`,
//! and `fw`) via `error` and `error_in`.
//!
//! Uses `super::error_texts`, `crate::apple::shared::{object, self_counted}`, `crate::apple_objects::runtime`, and
//! `crate::fw::{collections, string}`.
//!
//! Main parts, in order: instance field offsets, public `error` and `error_in` constructors,
//! `register`, and Objective-C `NSError` methods.

use std::sync::OnceLock;

use super::error_providers;
use super::error_texts::{words_for, words_for_file, words_for_value, FileDetails, Words};
use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::self_counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DOMAIN_OFFSET: usize = 8;
const CODE_OFFSET: usize = 16;
const USER_INFO_OFFSET: usize = 24;
const UNDERLYING_ERROR: &str = "NSUnderlyingError";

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
            ("localizedRecoveryOptions", error_recovery_options as usize),
            ("recoveryAttempter", error_recovery_attempter as usize),
            ("helpAnchor", error_help_anchor as usize),
            ("description", error_description as usize),
        ],
    );
    error_providers::register(error_class);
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

/// An error made without details answers with an empty dictionary.
extern "C" fn error_user_info(this: Id, _: Sel) -> Id {
    match unsafe { *((this + USER_INFO_OFFSET) as *const Id) } {
        0 => {
            static EMPTY: OnceLock<Id> = OnceLock::new();
            *EMPTY.get_or_init(|| self_counted::hold(collections::dictionary_from(&[])))
        }
        info => info,
    }
}

// What the methods below read is asked for by message: Swift's own errors are a subclass that
// keeps its parts in another order and answers for them itself.

fn domain_of(error: Id) -> String {
    string::get(runtime::send(error, "domain", &[]))
}

fn code_of(error: Id) -> isize {
    runtime::send(error, "code", &[]) as isize
}

/// An entry of userInfo (the reason, the suggestion), else its domain's provider's, else nil.
fn info_text(error: Id, key: &str) -> Id {
    match collections::dictionary_named(runtime::send(error, "userInfo", &[]), key) {
        0 => error_providers::provided(error, &domain_of(error), key),
        own => own,
    }
}

/// Apple's words for an error that carries none of its own.
fn words_of(error: Id) -> Words {
    let (domain, code) = (domain_of(error), code_of(error));
    if domain != "NSCocoaErrorDomain" {
        return words_for(&domain, code);
    }
    let value = info_text(error, "NSInvalidValue");
    if value != 0 {
        if let Some(words) = words_for_value(code, &string::describe(value)) {
            return words;
        }
    }
    let address = match info_text(error, "NSURL") {
        address if address != 0 && runtime::is_kind_of(address, runtime::class_named("NSURL")) => address,
        _ => 0,
    };
    let path = match info_text(error, "NSFilePath") {
        0 if address != 0 => runtime::send(address, "path", &[]),
        path => path,
    };
    if path != 0 {
        let text = |object: Id| (object != 0).then(|| string::get(object));
        let encoding = info_text(error, "NSStringEncoding");
        let details = FileDetails {
            path: string::get(path),
            destination: text(info_text(error, "NSDestinationFilePath")),
            variant: text(match info_text(error, "NSUserStringVariant") {
                0 => 0,
                variants => runtime::send(variants, "firstObject", &[]),
            }),
            encoding: text(match encoding {
                0 => 0,
                number => runtime::send(
                    runtime::class_named("NSString"),
                    "localizedNameOfStringEncoding:",
                    &[collections::number_as_i64(number) as usize],
                ),
            }),
            scheme: text(match address {
                0 => 0,
                address => runtime::send(address, "scheme", &[]),
            }),
        };
        if let Some(words) = words_for_file(code, &details) {
            return words;
        }
    }
    words_for(&domain, code)
}

/// The text for the player: the error's own, or Apple's standard sentence with the reason or the code.
extern "C" fn error_localized_description(this: Id, _: Sel) -> Id {
    let text = info_text(this, "NSLocalizedDescription");
    if text != 0 {
        return text;
    }
    let reason = info_text(this, "NSLocalizedFailureReason");
    if reason != 0 {
        return string::make(&format!("The operation couldn’t be completed. {}", string::get(reason)));
    }
    string::make(&words_of(this).sentence)
}

/// The text for logs: `Error Domain=... Code=... "..." UserInfo={...}`.
extern "C" fn error_description(this: Id, _: Sel) -> Id {
    let described = |object: Id| string::get(runtime::send(object, "description", &[]));
    let (domain, code) = (domain_of(this), code_of(this));
    let given = [
        "NSDescription",
        "NSLocalizedDescription",
        "NSLocalizedFailureReason",
        "NSDebugDescription",
    ]
    .into_iter()
    .map(|key| info_text(this, key))
    .find(|&text| text != 0);
    let text = match given {
        Some(text) => described(text),
        None => words_of(this).quoted.unwrap_or_else(|| "(null)".into()),
    };
    // An error with words for logs of its own adds what a programmer should know after them.
    let details = match info_text(this, "NSDescription") {
        0 => 0,
        _ => info_text(this, "NSDebugDescription"),
    };
    let details = match details {
        0 => String::new(),
        details => format!(" ({})", described(details)),
    };
    let entries: Vec<String> = collections::dictionary_pairs(runtime::send(this, "userInfo", &[]))
        .into_iter()
        .map(|(key, value)| {
            let name = described(key);
            if name == UNDERLYING_ERROR {
                format!("{name}={value:#x} {{{}}}", described(value))
            } else {
                format!("{name}={}", described(value))
            }
        })
        .collect();
    let info = if entries.is_empty() {
        String::new()
    } else {
        format!(" UserInfo={{{}}}", entries.join(", "))
    };
    string::make(&format!("Error Domain={domain} Code={code} \"{text}\"{details}{info}"))
}

extern "C" fn error_failure_reason(this: Id, _: Sel) -> Id {
    match info_text(this, "NSLocalizedFailureReason") {
        0 => words_of(this).reason.map_or(0, |reason| string::make(&reason)),
        reason => reason,
    }
}

extern "C" fn error_recovery_suggestion(this: Id, _: Sel) -> Id {
    match info_text(this, "NSLocalizedRecoverySuggestion") {
        0 => words_of(this).advice.map_or(0, |advice| string::make(&advice)),
        own => own,
    }
}

extern "C" fn error_recovery_options(this: Id, _: Sel) -> Id {
    info_text(this, "NSLocalizedRecoveryOptions")
}

extern "C" fn error_recovery_attempter(this: Id, _: Sel) -> Id {
    info_text(this, "NSRecoveryAttempter")
}

extern "C" fn error_help_anchor(this: Id, _: Sel) -> Id {
    info_text(this, "NSHelpAnchor")
}
