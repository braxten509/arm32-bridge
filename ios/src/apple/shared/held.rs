//! Simple counted objects that hold one Rust value behind their class pointer.
//!
//! Used by the plain-C object kinds of GLKit, Core Media, and Core Video whose games only see an
//! opaque pointer. Uses `super::{counted, object, type_ids}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Kind` with `define`, `make`, `adopt`, and `value`, and the clean-up.

use std::marker::PhantomData;

use super::object::define_class;
use super::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};

/// The class pointer, then the pointer to the value.
const OBJECT_SIZE: usize = 16;
const VALUE_OFFSET: usize = 8;

/// A class of objects that each hold one `Value`.
pub struct Kind<Value> {
    name: &'static str,
    value: PhantomData<fn() -> Value>,
}

impl<Value: Sync + 'static> Kind<Value> {
    pub const fn new(name: &'static str) -> Self {
        Kind {
            name,
            value: PhantomData,
        }
    }

    /// Makes the class; needed once before `make`.
    pub fn define(&self) {
        type_ids::bind_counted_class(define_class(self.name, "NSObject", OBJECT_SIZE));
    }

    /// The class of these objects.
    pub fn class(&self) -> usize {
        runtime::class_named(self.name)
    }

    /// A new object with one reference; the value goes when the last reference does.
    pub fn make(&self, value: Value) -> Id {
        let object = runtime::alloc_instance(self.class());
        unsafe { *((object + VALUE_OFFSET) as *mut *mut Value) = Box::into_raw(Box::new(value)) };
        counted::track(object, clean_up::<Value>);
        object
    }

    /// For `init` methods: gives an object made by `alloc` its value, once.
    pub fn adopt(&self, object: Id, value: Value) -> Id {
        if object != 0 && self.value(object).is_none() {
            unsafe { *((object + VALUE_OFFSET) as *mut *mut Value) = Box::into_raw(Box::new(value)) };
            counted::track(object, clean_up::<Value>);
        }
        object
    }

    /// The value of a living object of this kind; `None` for anything else.
    pub fn value(&self, object: Id) -> Option<&'static Value> {
        if object == 0 || !runtime::is_kind_of(object, self.class()) {
            return None;
        }
        unsafe { (*((object + VALUE_OFFSET) as *const *const Value)).as_ref() }
    }
}

fn clean_up<Value>(object: Id) {
    let place = (object + VALUE_OFFSET) as *mut *mut Value;
    let value = unsafe { std::mem::replace(&mut *place, std::ptr::null_mut()) };
    if !value.is_null() {
        drop(unsafe { Box::from_raw(value) });
    }
    runtime::object_finished(object);
}
