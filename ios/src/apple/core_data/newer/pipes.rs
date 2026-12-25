//! `NSPipe`, and `NSValueTransformer` with its list of names.
//!
//! Used by `super::register`. Uses `core_data::{collections, string}`, `shared::{counted, object, properties}`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, pipes, and transformers.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

pub(super) fn register() {
    let pipe = define_class("NSPipe", "NSObject", INSTANCE_SIZE);
    class_methods(pipe, &[("pipe", new_pipe as usize)]);
    methods(
        pipe,
        &[
            ("init", open as usize),
            ("fileHandleForReading", reading_end as usize),
            ("fileHandleForWriting", writing_end as usize),
        ],
    );
    let transformer = define_class("NSValueTransformer", "NSObject", INSTANCE_SIZE);
    class_methods(
        transformer,
        &[
            ("setValueTransformer:forName:", keep_transformer as usize),
            ("valueTransformerForName:", transformer_named as usize),
            ("valueTransformerNames", transformer_names as usize),
            ("transformedValueClass", transformed_class as usize),
            ("allowsReverseTransformation", allows_reverse as usize),
        ],
    );
    methods(
        transformer,
        &[
            ("transformedValue:", same_value as usize),
            ("reverseTransformedValue:", reversed as usize),
        ],
    );
}

// ----- pipes -----

extern "C" fn new_pipe(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}

extern "C" fn open(this: Id, _: Sel) -> Id {
    let mut ends = [-1i32; 2];
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return 0;
    }
    for (key, end) in [("fileHandleForReading", ends[0]), ("fileHandleForWriting", ends[1])] {
        let handle = runtime::send(runtime::class_named("NSFileHandle"), "alloc", &[]);
        let handle = runtime::send(handle, "initWithFileDescriptor:closeOnDealloc:", &[end as usize, 1]);
        property_set_object(this, key, handle);
        counted::release(handle);
    }
    this
}

extern "C" fn reading_end(this: Id, _: Sel) -> Id {
    property_get(this, "fileHandleForReading").unwrap_or(0) as Id
}

extern "C" fn writing_end(this: Id, _: Sel) -> Id {
    property_get(this, "fileHandleForWriting").unwrap_or(0) as Id
}

// ----- transformers -----

/// The transformers with a name, held.
static NAMED: Mutex<BTreeMap<String, Id>> = Mutex::new(BTreeMap::new());

fn named(name: &str) -> Id {
    let known = NAMED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    known.get(name).copied().unwrap_or(0)
}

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
        counted::release(old);
    }
}

/// The one kept under a name, or else a new one of the class with that name.
extern "C" fn transformer_named(_class: Class, _: Sel, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let text = string::get(name);
    let known = named(&text);
    if known != 0 {
        return known;
    }
    let Some(class) = runtime::existing_class(&text, false) else {
        return 0;
    };
    let parent = runtime::class_named("NSValueTransformer");
    let is_one = runtime::lock().is_subclass(class, parent);
    if !is_one {
        return 0;
    }
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    keep_transformer(class, 0, made, name);
    counted::release(made);
    made
}

extern "C" fn transformer_names(_class: Class, _: Sel) -> Id {
    let names: Vec<String> = {
        let known = NAMED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        known.keys().cloned().collect()
    };
    let names: Vec<Id> = names
        .iter()
        .map(|name| counted::autorelease(string::make(name)))
        .collect();
    collections::array_from(&names)
}

extern "C" fn transformed_class(_class: Class, _: Sel) -> Class {
    runtime::class_named("NSObject")
}

extern "C" fn allows_reverse(_class: Class, _: Sel) -> bool {
    false
}

extern "C" fn same_value(_this: Id, _: Sel, value: Id) -> Id {
    value
}

/// Without a way back of its own, a transformer goes the same way again.
extern "C" fn reversed(this: Id, _: Sel, value: Id) -> Id {
    runtime::send(this, "transformedValue:", &[value])
}
