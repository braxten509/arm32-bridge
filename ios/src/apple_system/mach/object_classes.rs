//! The Objective-C classes of dispatch objects, their reference counting, `os_retain`, `os_release` and vouchers.
//!
//! Games built with ARC treat queues, sources, data and channels as Objective-C objects: they retain,
//! release and print them. Used by `super::{queue_records, data_objects, channels}` and
//! `crate::apple_system::sources`. Uses `crate::apple::shared::{counted, object}` and the runtime.
//!
//! Main parts, in order: the object kinds, `register`, `class_of_kind` and `new_object`, then the
//! class definitions, the message and C entry points, and the voucher of the current thread.

use super::queue_records;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;
use std::cell::Cell;

/// Bytes of an object that is only an `isa` pointer.
const PLAIN_INSTANCE_SIZE: usize = 8;
/// Bytes of a dispatch object that holds an `isa` pointer and one host payload pointer.
const HANDLE_INSTANCE_SIZE: usize = 16;
/// Words kept for each queue, source and channel object (the game only sees their address).
const OBJECT_WORDS: usize = 16;
/// Instance size of `OS_dispatch_data`: `isa`, the `NSData` storage slot and our record.
pub(super) const DATA_INSTANCE_SIZE: usize = 24;

/// Which dispatch class an object belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    SerialQueue,
    ConcurrentQueue,
    GlobalQueue,
    MainQueue,
    QueueAttribute,
    Group,
    Semaphore,
    Source,
    Data,
    Channel,
    WorkGroup,
}

thread_local! {
    /// The voucher this thread adopted (0: none, as for a thread that never adopted one).
    static VOUCHER: Cell<usize> = const { Cell::new(0) };
}

/// Defines the classes and registers retain, release and voucher functions.
pub(super) fn register(registry: &mut Registry) {
    class_of_kind(ObjectKind::Source);
    class_of_kind(ObjectKind::Data);
    registry.function("dispatch_retain", object_retain as usize);
    registry.function("dispatch_release", object_release as usize);
    registry.function("os_retain", object_retain as usize);
    registry.function("os_release", object_release as usize);
    registry.function("voucher_copy", voucher_copy as usize);
    registry.function("voucher_adopt", voucher_adopt as usize);
}

/// The class for a kind of object, or 0 while the Objective-C root classes are not there yet.
pub fn class_of_kind(kind: ObjectKind) -> Class {
    let name = match kind {
        ObjectKind::SerialQueue => "OS_dispatch_queue_serial",
        ObjectKind::ConcurrentQueue => "OS_dispatch_queue_concurrent",
        ObjectKind::GlobalQueue => "OS_dispatch_queue_global",
        ObjectKind::MainQueue => "OS_dispatch_queue_main",
        ObjectKind::QueueAttribute => "OS_dispatch_queue_attr",
        ObjectKind::Group => "OS_dispatch_group",
        ObjectKind::Semaphore => "OS_dispatch_semaphore",
        ObjectKind::Source => "OS_dispatch_source",
        ObjectKind::Data => "OS_dispatch_data",
        ObjectKind::Channel => "OS_dispatch_io",
        ObjectKind::WorkGroup => "OS_os_workgroup",
    };
    let existing = runtime::class_named(name);
    if existing != 0 || runtime::class_named("NSObject") == 0 {
        return existing;
    }
    define_classes();
    runtime::class_named(name)
}

/// A new object of `kind` that stays in memory for the rest of the run.
pub(crate) fn new_object(kind: ObjectKind) -> usize {
    let mut words = [0usize; OBJECT_WORDS];
    words[0] = class_of_kind(kind);
    crate::loader::symbols::leak(words)
}

fn define_classes() {
    if runtime::class_named("OS_object") == 0 {
        let root = define_class("OS_object", "NSObject", PLAIN_INSTANCE_SIZE);
        methods(
            root,
            &[
                ("retain", message_retain as usize),
                ("release", message_release as usize),
                ("autorelease", message_autorelease as usize),
                ("retainCount", message_retain_count as usize),
            ],
        );
        define_class("OS_dispatch_object", "OS_object", PLAIN_INSTANCE_SIZE);
        let queue = define_class("OS_dispatch_queue", "OS_dispatch_object", PLAIN_INSTANCE_SIZE);
        methods(
            queue,
            &[
                ("description", queue_description as usize),
                ("debugDescription", queue_description as usize),
            ],
        );
        let serial = define_class("OS_dispatch_queue_serial", "OS_dispatch_queue", PLAIN_INSTANCE_SIZE);
        let concurrent = define_class("OS_dispatch_queue_concurrent", "OS_dispatch_queue", PLAIN_INSTANCE_SIZE);
        define_class("OS_dispatch_queue_global", "OS_dispatch_queue", PLAIN_INSTANCE_SIZE);
        define_class(
            "OS_dispatch_queue_main",
            "OS_dispatch_queue_serial",
            PLAIN_INSTANCE_SIZE,
        );
        define_class("OS_dispatch_queue_attr", "OS_dispatch_object", PLAIN_INSTANCE_SIZE);
        let group = define_class("OS_dispatch_group", "OS_dispatch_object", HANDLE_INSTANCE_SIZE);
        let semaphore = define_class("OS_dispatch_semaphore", "OS_dispatch_object", HANDLE_INSTANCE_SIZE);
        let source = define_class("OS_dispatch_source", "OS_dispatch_object", PLAIN_INSTANCE_SIZE);
        let channel = define_class("OS_dispatch_io", "OS_dispatch_object", PLAIN_INSTANCE_SIZE);
        let work_group = define_class("OS_os_workgroup", "OS_object", PLAIN_INSTANCE_SIZE);
        for class in [serial, concurrent, group, semaphore, source, channel, work_group] {
            counted::count_class(class);
        }
    }
    // On 64-bit iPhones dispatch data is an NSData, so it can be handed to any NSData reader.
    if runtime::class_named("OS_dispatch_data") == 0 && runtime::class_named("NSData") != 0 {
        let data = define_class("OS_dispatch_data", "NSData", DATA_INSTANCE_SIZE);
        counted::count_class(data);
        super::data_objects::add_methods(data);
    }
}

/// `dispatch_retain` answers nothing, `os_retain` the object: this serves both.
extern "C" fn object_retain(object: Id) -> Id {
    counted::retain(object)
}

extern "C" fn object_release(object: Id) {
    counted::release(object);
}

extern "C" fn message_retain(this: Id, _: Sel) -> Id {
    counted::retain(this)
}

extern "C" fn message_release(this: Id, _: Sel) {
    counted::release(this)
}

extern "C" fn message_autorelease(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn message_retain_count(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

extern "C" fn queue_description(this: Id, _: Sel) -> Id {
    let class = {
        let state = runtime::lock();
        let class = state.class_of(this);
        state.class_name(class)
    };
    let label = queue_records::label_text(this);
    crate::apple::core_data::string::make(&format!("<{class}: {label}[{this:#x}]>"))
}

/// The thread's voucher with one reference for the caller.
extern "C" fn voucher_copy() -> usize {
    VOUCHER.with(|cell| counted::retain(cell.get()))
}

/// Adopts `voucher` and hands the caller the one held before, with its reference.
extern "C" fn voucher_adopt(voucher: usize) -> usize {
    counted::retain(voucher);
    VOUCHER.with(|cell| cell.replace(voucher))
}
