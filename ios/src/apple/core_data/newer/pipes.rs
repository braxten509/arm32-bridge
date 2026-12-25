//! `NSPipe`: two file handles, where what is written to one is read from the other.
//!
//! Used by `super::register`. Uses `shared::{counted, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods.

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
}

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
