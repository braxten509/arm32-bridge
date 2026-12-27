//! `NSDataDetector`: an `NSRegularExpression` that finds links, phone numbers, dates, addresses and flights.
//!
//! Used by `super::register`. Uses `super::detector` for the searching, the methods of `NSRegularExpression` for
//! everything a program asks it, and `shared::object`.
//!
//! Main parts, in order: `register`, making one, its kinds, and keeping one in an archive.

use super::{detector, payload, set_payload, Expression, LooksFor, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TYPES_KEY: &str = "NSTypes";

pub(super) fn register() {
    let class = define_class("NSDataDetector", "NSRegularExpression", OBJECT_INSTANCE_SIZE);
    class_methods(class, &[("dataDetectorWithTypes:error:", with_types as usize)]);
    methods(
        class,
        &[
            ("initWithTypes:error:", init_with_types as usize),
            ("checkingTypes", checking_types as usize),
            ("pattern", no_pattern as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
}

extern "C-unwind" fn with_types(class: Class, selector: Sel, types: u64, error: *mut Id) -> Id {
    init_with_types(runtime::alloc_instance(class), selector, types, error)
}

/// Kinds it can't find are left out; with none left Apple raises.
extern "C-unwind" fn init_with_types(this: Id, _: Sel, types: u64, _error: *mut Id) -> Id {
    let kinds = types & detector::ALL;
    if kinds == 0 {
        let reason = "*** -[NSDataDetector initWithTypes:error:]: no data detector types specified";
        collections::raise_named("NSInvalidArgumentException", reason.into());
        return 0;
    }
    let expression = Expression {
        looks_for: LooksFor::Kinds(kinds),
        pattern: String::new(),
        options: 0,
    };
    set_payload(this, expression);
    this
}

extern "C" fn checking_types(this: Id, _: Sel) -> u64 {
    payload::<Expression>(this).map_or(0, Expression::kinds)
}

extern "C" fn no_pattern(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn encode(this: Id, selector: Sel, coder: Id) {
    let kinds = checking_types(this, selector) as usize;
    runtime::send(coder, "encodeInt64:forKey:", &[kinds, string::make(TYPES_KEY)]);
}

extern "C" fn init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    let types = runtime::send(coder, "decodeInt64ForKey:", &[string::make(TYPES_KEY)]) as u64;
    match types & detector::ALL {
        0 => 0,
        kinds => init_with_types(this, selector, kinds, std::ptr::null_mut()),
    }
}
