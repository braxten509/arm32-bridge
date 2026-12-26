//! Texts these classes know twice: plain and styled, where setting one also changes the other.
//!
//! Used by `super::register` for charts and spoken details.
//! Uses `shared::properties`; whichever text was set last is kept, and the other is made from it.
//!
//! Main parts, in order: `register`, reading, setting, and saving spoken details.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Plain and styled names of the same text.
const TWINS: [(&str, &str); 4] = [
    ("title", "attributedTitle"),
    ("label", "attributedLabel"),
    ("value", "attributedValue"),
    ("name", "attributedName"),
];
/// The classes with such texts, and which they have.
const CLASSES: [(&str, &[usize]); 6] = [
    ("AXNumericDataAxisDescriptor", &[0]),
    ("AXCategoricalDataAxisDescriptor", &[0]),
    ("AXChartDescriptor", &[0]),
    ("AXDataPoint", &[1]),
    (SPOKEN_DETAIL, &[1, 2]),
    ("AXDataSeriesDescriptor", &[3]),
];
const SPOKEN_DETAIL: &str = "AXCustomContent";
const IMPORTANCE: &str = "importance";

pub(super) fn register() {
    for (class, twins) in CLASSES {
        let class = runtime::class_named(class);
        for &(plain, styled) in twins.iter().map(|&place| &TWINS[place]) {
            let [set_plain_name, set_styled_name] = [plain, styled].map(setter_name);
            methods(
                class,
                &[
                    (plain, plain_text as usize),
                    (styled, styled_text as usize),
                    (&set_plain_name, set_text as usize),
                    (&set_styled_name, set_text as usize),
                ],
            );
        }
    }
    let detail = runtime::class_named(SPOKEN_DETAIL);
    class_methods(detail, &[("supportsSecureCoding", yes as usize)]);
    methods(
        detail,
        &[
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
}

fn setter_name(name: &str) -> String {
    format!("set{}{}:", name[..1].to_uppercase(), &name[1..])
}

/// The pair a method belongs to, and whether it is about the plain text.
fn twin_of(selector: Sel) -> Option<(&'static (&'static str, &'static str), bool)> {
    let name = lock().sel_name(selector);
    TWINS.iter().find_map(|pair| {
        if name == pair.0 || name == setter_name(pair.0) {
            Some((pair, true))
        } else if name == pair.1 || name == setter_name(pair.1) {
            Some((pair, false))
        } else {
            None
        }
    })
}

fn kept(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

// ----- Reading -----

extern "C" fn plain_text(this: Id, selector: Sel) -> Id {
    let Some((&(plain, styled), _)) = twin_of(selector) else {
        return 0;
    };
    match (kept(this, plain), kept(this, styled)) {
        (0, 0) => 0,
        (0, styled) => runtime::send(styled, "string", &[]),
        (plain, _) => plain,
    }
}

extern "C" fn styled_text(this: Id, selector: Sel) -> Id {
    let Some((&(plain, styled), _)) = twin_of(selector) else {
        return 0;
    };
    match (kept(this, plain), kept(this, styled)) {
        (0, 0) => 0,
        (plain, 0) => {
            let empty = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
            counted::autorelease(runtime::send(empty, "initWithString:", &[plain]))
        }
        (_, styled) => styled,
    }
}

// ----- Setting -----

extern "C" fn set_text(this: Id, selector: Sel, text: Id) {
    let Some((&(plain, styled), is_plain)) = twin_of(selector) else {
        return;
    };
    let (own, other) = if is_plain { (plain, styled) } else { (styled, plain) };
    let copy = match text {
        0 => 0,
        text => runtime::send(text, "copy", &[]),
    };
    property_set_object(this, own, copy);
    property_set_object(this, other, 0);
    counted::release(copy);
}

// ----- Saving spoken details -----

/// Every text of a spoken detail, by its name in archives.
fn texts(this: Id) -> [(&'static str, Id); 4] {
    ["label", "attributedLabel", "value", "attributedValue"].map(|name| (name, runtime::send(this, name, &[])))
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for (name, text) in texts(this) {
        runtime::send(coder, "encodeObject:forKey:", &[text, string::hand_out(name)]);
    }
    let importance = property_get(this, IMPORTANCE).unwrap_or(0) as usize;
    let arguments = [importance, string::hand_out(IMPORTANCE)];
    runtime::send(coder, "encodeInteger:forKey:", &arguments);
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let class = runtime::class_named("NSAttributedString");
    for name in ["attributedLabel", "attributedValue"] {
        let arguments = [class, string::hand_out(name)];
        let text = runtime::send(coder, "decodeObjectOfClass:forKey:", &arguments);
        property_set_object(this, name, text);
    }
    let importance = runtime::send(coder, "decodeIntegerForKey:", &[string::hand_out(IMPORTANCE)]);
    property_set(this, IMPORTANCE, importance as u64);
    this
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named(SPOKEN_DETAIL)) {
        return false;
    }
    let same = |one: Id, two: Id| one == two || (one != 0 && runtime::send(one, "isEqual:", &[two]) & 0xFF != 0);
    let importance = |object: Id| property_get(object, IMPORTANCE).unwrap_or(0);
    let pairs = texts(this).into_iter().zip(texts(other));
    importance(this) == importance(other) && pairs.into_iter().all(|((_, one), (_, two))| same(one, two))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    match runtime::send(this, "label", &[]) {
        0 => 0,
        label => runtime::send(label, "hash", &[]),
    }
}
