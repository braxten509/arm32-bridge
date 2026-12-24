//! C++ instance variables of Objective-C objects: their hidden constructors and destructors.
//!
//! The compiler gives a class with C++ instance variables two methods of its own,
//! `.cxx_construct` and `.cxx_destruct`.
//!
//! Used by `runtime::alloc_instance`, `objc_constructInstance` and `class_createInstance`
//! (construct), and by `objc_destructInstance` and `object_dispose` (destruct). Uses the
//! parent module's class tables and `apple::shared::bridge_hooks`.
//!
//! Main parts, in order: the method names, `construct_members`, `destruct_members`, the walk up
//! the class chain, and `needs_construction` (the answer each class keeps).

use crate::apple::shared::bridge_hooks;

use super::{lock, Class, Id, Imp, Runtime, Sel};

pub(super) const CONSTRUCTOR_NAME: &str = ".cxx_construct";
const DESTRUCTOR_NAME: &str = ".cxx_destruct";

/// Runs each class's own `.cxx_construct` on a zeroed object, root class first.
///
/// False when one of them gave up (returned nil); what the superclasses had built is
/// destructed again, and the memory is left to the caller.
pub fn construct_members(class: Class, object: Id) -> bool {
    let Some((selector, constructors)) = own_methods(class, CONSTRUCTOR_NAME) else {
        return true;
    };
    for (superclass, implementation) in constructors.into_iter().rev() {
        let constructor: extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(implementation) };
        if constructor(object, selector) == 0 {
            destruct_from(superclass, object);
            return false;
        }
    }
    true
}

/// Runs each class's own `.cxx_destruct` on the object, its own class first.
///
/// This is also what releases the strong and weak instance variables of code built with ARC.
pub fn destruct_members(object: Id) {
    let class = lock().class_of(object);
    destruct_from(class, object);
}

/// The destructors of `class` and its superclasses.
fn destruct_from(class: Class, object: Id) {
    let Some((selector, destructors)) = own_methods(class, DESTRUCTOR_NAME) else {
        return;
    };
    for (_, implementation) in destructors {
        let destructor: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        destructor(object, selector);
    }
}

/// The selector `name` and `methods_up` for it. None when no code ever named such a method.
fn own_methods(class: Class, name: &str) -> Option<(Sel, Vec<(Class, Imp)>)> {
    let runtime = lock();
    let selector = runtime.selector(name)?;
    Some((selector, methods_up(&runtime, class, selector)))
}

/// Each class's own method up the chain, subclass first, with that class's superclass.
///
/// A 32-bit game's methods are left out: its bridge runs those itself.
fn methods_up(runtime: &Runtime, class: Class, selector: Sel) -> Vec<(Class, Imp)> {
    let mut methods = Vec::new();
    let mut current = class;
    while let Some(record) = runtime.classes.get(&current) {
        let own = record.methods.get(&selector).copied();
        let own = own.filter(|&implementation| !bridge_hooks::is_trampoline(implementation));
        methods.extend(own.map(|implementation| (record.superclass, implementation)));
        current = record.superclass;
    }
    methods
}

/// Whether `class` or a superclass has a constructor to run, worked out once per class.
pub(super) fn needs_construction(runtime: &mut Runtime, class: Class) -> bool {
    match runtime.classes.get(&class) {
        None => return false,
        Some(record) => {
            if let Some(known) = record.constructs {
                return known;
            }
        }
    }
    let found = runtime
        .selector(CONSTRUCTOR_NAME)
        .is_some_and(|selector| !methods_up(runtime, class, selector).is_empty());
    if let Some(record) = runtime.classes.get_mut(&class) {
        record.constructs = Some(found);
    }
    found
}
