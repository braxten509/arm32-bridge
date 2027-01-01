//! Foundation `NSPort` and `NSMachPort`, and adding them to an `NSRunLoop`.
//!
//! Used by `super::register`. Games mostly add a port to a run loop to keep a thread's loop
//! alive, so a loop only counts its ports.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::{counted, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: property keys and the table of Mach port names, `register`, `NSPort`,
//! `NSMachPort`, and the run-loop methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use super::loop_core::loop_of;
use super::mode_name;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const MACH_PORT: &str = "machPort";
const DELEGATE: &str = "portDelegate";
const INVALID: &str = "portInvalid";
/// Names we make up, kept clear of the ones `CFMachPort` hands out.
const FIRST_MACH_PORT: u32 = 0x10_0000;

static NEXT_MACH_PORT: AtomicU32 = AtomicU32::new(FIRST_MACH_PORT);
/// The one `NSMachPort` standing for each Mach port name.
static PORTS: Mutex<Option<HashMap<u32, Id>>> = Mutex::new(None);

/// Registers `NSPort`, `NSMachPort`, and `-[NSRunLoop addPort:forMode:]` with its opposite.
pub(super) fn register() {
    let port = define_class("NSPort", "NSObject", INSTANCE_SIZE);
    class_methods(port, &[("port", new_port as usize)]);
    methods(
        port,
        &[
            ("invalidate", invalidate as usize),
            ("isValid", is_valid as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("scheduleInRunLoop:forMode:", schedule_in_loop as usize),
            ("removeFromRunLoop:forMode:", remove_from_loop as usize),
            ("copyWithZone:", same_port as usize),
        ],
    );

    let mach = define_class("NSMachPort", "NSPort", INSTANCE_SIZE);
    class_methods(
        mach,
        &[
            ("portWithMachPort:", with_name as usize),
            ("portWithMachPort:options:", with_name_options as usize),
        ],
    );
    methods(
        mach,
        &[
            ("init", init as usize),
            ("initWithMachPort:", init_with_name as usize),
            ("initWithMachPort:options:", init_with_name_options as usize),
            ("machPort", mach_port as usize),
        ],
    );

    methods(
        runtime::class_named("NSRunLoop"),
        &[
            ("addPort:forMode:", run_loop_add_port as usize),
            ("removePort:forMode:", run_loop_remove_port as usize),
        ],
    );
}

fn known() -> std::sync::MutexGuard<'static, Option<HashMap<u32, Id>>> {
    PORTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    let name = NEXT_MACH_PORT.fetch_add(1, Ordering::Relaxed);
    property_set(this, MACH_PORT, name as u64);
    known().get_or_insert_with(HashMap::new).insert(name, this);
    this
}

/// `+[NSPort port]` makes a Mach port, the only kind there is on iOS.
extern "C" fn new_port(class: Class, selector: Sel) -> Id {
    let class = if class == runtime::class_named("NSPort") {
        runtime::class_named("NSMachPort")
    } else {
        class
    };
    runtime::send(init(runtime::alloc_instance(class), selector), "autorelease", &[])
}

/// The port already standing for `name` wins over a second one.
extern "C" fn init_with_name(this: Id, _: Sel, name: u32) -> Id {
    let existing = known().as_ref().and_then(|ports| ports.get(&name).copied());
    if let Some(existing) = existing {
        return counted::retain(existing);
    }
    property_set(this, MACH_PORT, name as u64);
    known().get_or_insert_with(HashMap::new).insert(name, this);
    this
}

extern "C" fn init_with_name_options(this: Id, selector: Sel, name: u32, _options: usize) -> Id {
    init_with_name(this, selector, name)
}

extern "C" fn with_name(class: Class, selector: Sel, name: u32) -> Id {
    init_with_name(runtime::alloc_instance(class), selector, name)
}

extern "C" fn with_name_options(class: Class, selector: Sel, name: u32, _options: usize) -> Id {
    with_name(class, selector, name)
}

extern "C" fn mach_port(this: Id, _: Sel) -> u32 {
    property_get(this, MACH_PORT).unwrap_or(0) as u32
}

extern "C" fn is_valid(this: Id, _: Sel) -> bool {
    property_get(this, INVALID).is_none()
}

extern "C" fn invalidate(this: Id, selector: Sel) {
    if !is_valid(this, selector) {
        return;
    }
    property_set(this, INVALID, 1);
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    let name = string::make("NSPortDidBecomeInvalidNotification");
    runtime::send(center, "postNotificationName:object:", &[name, this]);
}

/// The delegate is not retained, as on Apple.
extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, DELEGATE).unwrap_or(0) as Id
}

extern "C" fn set_delegate(this: Id, _: Sel, object: Id) {
    property_set(this, DELEGATE, object as u64);
}

extern "C" fn schedule_in_loop(this: Id, _: Sel, run_loop: Id, mode: Id) {
    if run_loop != 0 {
        run_loop_add_port(run_loop, 0, this, mode);
    }
}

extern "C" fn remove_from_loop(this: Id, _: Sel, run_loop: Id, mode: Id) {
    if run_loop != 0 {
        run_loop_remove_port(run_loop, 0, this, mode);
    }
}

extern "C" fn same_port(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// A run loop keeps the ports added to it, per mode.
extern "C" fn run_loop_add_port(this: Id, _: Sel, port: Id, mode: Id) {
    if port == 0 {
        return;
    }
    loop_of(this).add_port(port, mode_name(mode));
    counted::keep(port);
}

extern "C" fn run_loop_remove_port(this: Id, _: Sel, port: Id, mode: Id) {
    if port == 0 {
        return;
    }
    if loop_of(this).remove_port(port, &mode_name(mode)) {
        counted::release(port);
    }
}
