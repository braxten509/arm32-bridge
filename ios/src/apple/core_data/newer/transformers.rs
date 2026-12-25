//! `NSValueTransformer`: turning one value into another, with the list of transformers by name.
//!
//! Used by `super::register` and `core_data::saved_objects::cells` (`unpacks`). Uses
//! `core_data::{collections, data, string}`, `shared::{counted, object, properties}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the list of names, the usual answers, and the transformers Apple has.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const CLASS: &str = "NSValueTransformer";
/// The class games derive their own from, for values that are saved as data.
const UNPACKER: &str = "NSSecureUnarchiveFromDataTransformer";

/// Apple's transformers: the names they are asked for by, and their classes.
const BUILT_IN: [(&str, &str); 6] = [
    ("NSNegateBoolean", "NSNegateBooleanTransformer"),
    ("NSIsNil", "NSIsNilTransformer"),
    ("NSIsNotNil", "NSIsNotNilTransformer"),
    ("NSUnarchiveFromData", UNPACKER),
    ("NSKeyedUnarchiveFromData", UNPACKER),
    ("NSSecureUnarchiveFromData", UNPACKER),
];

pub(super) fn register() {
    let transformer = define_class(CLASS, "NSObject", INSTANCE_SIZE);
    class_methods(
        transformer,
        &[
            ("setValueTransformer:forName:", keep_transformer as usize),
            ("valueTransformerForName:", transformer_named as usize),
            ("valueTransformerNames", transformer_names as usize),
            ("transformedValueClass", transformed_class as usize),
            ("allowsReverseTransformation", yes as usize),
        ],
    );
    methods(
        transformer,
        &[
            ("transformedValue:", same_value as usize),
            ("reverseTransformedValue:", reversed as usize),
        ],
    );
    for (name, answer, reverses) in [
        ("NSNegateBooleanTransformer", opposite as usize, yes as usize),
        ("NSIsNilTransformer", is_nil as usize, no as usize),
        ("NSIsNotNilTransformer", is_not_nil as usize, no as usize),
        (UNPACKER, unpacked as usize, yes as usize),
    ] {
        let class = define_class(name, CLASS, INSTANCE_SIZE);
        class_methods(class, &[("allowsReverseTransformation", reverses)]);
        methods(class, &[("transformedValue:", answer)]);
    }
    let unpacker = runtime::class_named(UNPACKER);
    class_methods(unpacker, &[("allowedTopLevelClasses", usual_classes as usize)]);
    methods(unpacker, &[("reverseTransformedValue:", packed as usize)]);
}

// ----- names -----

/// The transformers with a name, held.
static NAMED: Mutex<BTreeMap<String, Id>> = Mutex::new(BTreeMap::new());

extern "C" fn keep_transformer(_class: Class, _: Sel, transformer: Id, name: Id) {
    if name == 0 {
        return;
    }
    let name = string::get(name);
    if transformer != 0 {
        counted::retain(transformer);
    }
    let mut known = NAMED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = match transformer {
        0 => known.remove(&name),
        _ => known.insert(name, transformer),
    };
    drop(known);
    if let Some(old) = old {
        counted::autorelease(old);
    }
}

/// The one kept under a name, or else a new one of the class with that name.
extern "C" fn transformer_named(class: Class, selector: Sel, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let text = string::get(name);
    let known = {
        let known = NAMED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        known.get(&text).copied()
    };
    if let Some(known) = known {
        return known;
    }
    let built_in = BUILT_IN.iter().find(|(name, _)| *name == text);
    let class_name = built_in.map_or(text.as_str(), |(_, class)| class);
    let Some(found) = runtime::existing_class(class_name, false) else {
        return 0;
    };
    let parent = runtime::class_named(CLASS);
    let is_one = runtime::lock().is_subclass(found, parent);
    if !is_one {
        return 0;
    }
    let made = runtime::send(runtime::send(found, "alloc", &[]), "init", &[]);
    keep_transformer(class, selector, made, name);
    counted::release(made);
    made
}

extern "C" fn transformer_names(_class: Class, _: Sel) -> Id {
    let own: Vec<String> = {
        let known = NAMED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        known.keys().cloned().collect()
    };
    let built_in = BUILT_IN.iter().map(|(name, _)| (*name).to_string());
    let others = built_in.filter(|name| !own.contains(name));
    let names: Vec<Id> = others
        .chain(own.iter().cloned())
        .map(|name| counted::autorelease(string::make(&name)))
        .collect();
    counted::autorelease(collections::array_from(&names))
}

// ----- the usual answers -----

extern "C" fn transformed_class(_class: Class, _: Sel) -> Class {
    runtime::class_named("NSObject")
}

extern "C" fn yes(_class: Class, _: Sel) -> bool {
    true
}

extern "C" fn no(_class: Class, _: Sel) -> bool {
    false
}

extern "C" fn same_value(_this: Id, _: Sel, value: Id) -> Id {
    value
}

/// Without a way back of its own, a transformer goes the same way again.
extern "C" fn reversed(this: Id, _: Sel, value: Id) -> Id {
    let class = runtime::lock().class_of(this);
    if runtime::send(class, "allowsReverseTransformation", &[]) & 0xFF == 0 {
        let name = runtime::lock().class_name(class);
        collections::raise_named(
            "NSInternalInconsistencyException",
            format!("{name} doesn't transform values back"),
        );
        return 0;
    }
    runtime::send(this, "transformedValue:", &[value])
}

// ----- Apple's own -----

/// Whether a transformer makes objects of data, so that values are saved the other way round.
pub(crate) fn unpacks(transformer: Id) -> bool {
    let class = runtime::class_named(UNPACKER);
    let known = runtime::lock();
    known.is_subclass(known.class_of(transformer), class)
}

extern "C" fn opposite(_this: Id, _: Sel, value: Id) -> Id {
    let is_true = value != 0 && runtime::send(value, "boolValue", &[]) & 0xFF != 0;
    collections::number_bool(!is_true)
}

extern "C" fn is_nil(_this: Id, _: Sel, value: Id) -> Id {
    collections::number_bool(value == 0)
}

extern "C" fn is_not_nil(_this: Id, _: Sel, value: Id) -> Id {
    collections::number_bool(value != 0)
}

extern "C" fn usual_classes(_class: Class, _: Sel) -> Id {
    let names = [
        "NSArray",
        "NSDictionary",
        "NSSet",
        "NSString",
        "NSNumber",
        "NSDate",
        "NSData",
        "NSURL",
        "NSUUID",
        "NSNull",
    ];
    let classes = names.map(runtime::class_named);
    collections::array_from_raw(&classes)
}

extern "C" fn unpacked(_this: Id, _: Sel, value: Id) -> Id {
    if value == 0 || !data::is_data(value) {
        return 0;
    }
    let reader = runtime::class_named("NSKeyedUnarchiver");
    runtime::send(reader, "unarchiveObjectWithData:", &[value])
}

extern "C" fn packed(_this: Id, _: Sel, value: Id) -> Id {
    if value == 0 {
        return 0;
    }
    let writer = runtime::class_named("NSKeyedArchiver");
    runtime::send(writer, "archivedDataWithRootObject:", &[value])
}
