//! The capture manager and its scopes. Traces for Apple's developer tools cannot be written here.
//!
//! Used by `super::register`. Uses `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the manager's methods, and the scope's methods.

use super::super::{alloc_tracked, define_metal_class, write_error};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ERROR_DOMAIN: &str = "MTLCaptureError";
/// `MTLCaptureErrorNotSupported`.
const ERROR_NOT_SUPPORTED: isize = 1;

pub(super) fn register() {
    let manager = define_metal_class("MTLCaptureManager", "NSObject", &[]);
    class_methods(manager, &[("sharedCaptureManager", shared_manager as usize)]);
    methods(
        manager,
        &[
            ("newCaptureScopeWithDevice:", scope_with_device as usize),
            ("newCaptureScopeWithCommandQueue:", scope_with_queue as usize),
            ("newCaptureScopeWithMTL4CommandQueue:", scope_with_queue as usize),
            ("supportsDestination:", supports_destination as usize),
            ("startCaptureWithDescriptor:error:", start_with_descriptor as usize),
            ("startCaptureWithDevice:", start as usize),
            ("startCaptureWithCommandQueue:", start as usize),
            ("startCaptureWithScope:", start as usize),
            ("stopCapture", stop as usize),
            ("isCapturing", is_capturing as usize),
            ("defaultCaptureScope", default_scope as usize),
            ("setDefaultCaptureScope:", set_default_scope as usize),
        ],
    );
    let scope = define_metal_class("MTLCaptureScope", "NSObject", &["MTLCaptureScope"]);
    methods(
        scope,
        &[
            ("beginScope", begin_scope as usize),
            ("endScope", end_scope as usize),
            ("label", scope_label as usize),
            ("setLabel:", set_scope_label as usize),
            ("device", scope_device as usize),
            ("commandQueue", scope_queue as usize),
            ("mtl4CommandQueue", scope_queue as usize),
        ],
    );
}

extern "C" fn shared_manager(class: Class, _: Sel) -> Id {
    crate::apple::shared::described::shared(class)
}

fn new_scope(device: Id, queue: Id) -> Id {
    let scope = alloc_tracked("MTLCaptureScope");
    properties::property_set_object(scope, "device", device);
    properties::property_set_object(scope, "queue", queue);
    scope
}

extern "C" fn scope_with_device(_: Id, _: Sel, device: Id) -> Id {
    new_scope(device, 0)
}

extern "C" fn scope_with_queue(_: Id, _: Sel, queue: Id) -> Id {
    let device = runtime::send(queue, "device", &[]);
    new_scope(device, queue)
}

/// No destination can be written: a trace file has Apple's private layout and no tools are attached.
extern "C" fn supports_destination(_: Id, _: Sel, _destination: isize) -> bool {
    false
}

extern "C" fn start_with_descriptor(_: Id, _: Sel, _descriptor: Id, out_error: *mut Id) -> bool {
    write_error(
        out_error,
        ERROR_DOMAIN,
        ERROR_NOT_SUPPORTED,
        "Capturing to this destination is not supported",
    );
    false
}

extern "C" fn start(this: Id, _: Sel, _what: Id) {
    properties::property_set(this, "capturing", 1);
}

extern "C" fn stop(this: Id, _: Sel) {
    properties::property_set(this, "capturing", 0);
}

extern "C" fn is_capturing(this: Id, _: Sel) -> bool {
    properties::property_get(this, "capturing").unwrap_or(0) != 0
}

extern "C" fn default_scope(this: Id, _: Sel) -> Id {
    properties::property_get(this, "defaultScope").unwrap_or(0) as Id
}

extern "C" fn set_default_scope(this: Id, _: Sel, scope: Id) {
    properties::property_set_object(this, "defaultScope", scope);
}

extern "C" fn begin_scope(this: Id, _: Sel) {
    properties::property_set(this, "open", 1);
}

extern "C" fn end_scope(this: Id, _: Sel) {
    properties::property_set(this, "open", 0);
}

extern "C" fn scope_label(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_scope_label(this: Id, _: Sel, label: Id) {
    let copy = if label == 0 {
        0
    } else {
        runtime::send(label, "copy", &[])
    };
    properties::property_set_object(this, "label", copy);
    counted::release(copy);
}

extern "C" fn scope_device(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn scope_queue(this: Id, _: Sel) -> Id {
    properties::property_get(this, "queue").unwrap_or(0) as Id
}
