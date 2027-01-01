//! CoreMotion `CMAltimeter` stand-in reporting no barometer hardware on this device.
//!
//! Used by `super::register`. Answers availability queries with `NO`, authorization status with
//! `CMAuthorizationStatusDenied`, and dispatches `CMErrorNotAvailable` asynchronously to the
//! caller's `NSOperationQueue` (or the main run loop if no queue was given).
//!
//! Uses `crate::apple::services::extras`, `crate::apple::screens::controls::call_block_later_releasing`,
//! `crate::apple::shared::{counted, object, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: CoreMotion error/authorization constants, queued error block layout,
//! `register`, Objective-C `CMAltimeter` methods, and queue dispatch helpers.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader, BLOCK_HAS_COPY_DISPOSE};

const MOTION_ERROR_DOMAIN: &str = "CMErrorDomain";
/// `CMErrorNotAvailable`: barometer / altitude data is unavailable.
const ERROR_NOT_AVAILABLE: isize = 109;
/// `CMAuthorizationStatusDenied`.
const AUTHORIZATION_DENIED: isize = 2;

#[repr(C)]
struct QueuedErrorBlock {
    header: BlockHeader,
    handler: AtomicUsize,
    error: AtomicUsize,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut BlockHeader, *const BlockHeader),
    dispose: extern "C" fn(*mut BlockHeader),
}

static QUEUED_ERROR_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<QueuedErrorBlock>(),
    copy: copy_queued_error,
    dispose: dispose_queued_error,
};

/// Registers `CMAltimeter` with relative and absolute altitude update methods.
pub(super) fn register() {
    let altimeter = define_class("CMAltimeter", "NSObject", 8);
    class_methods(
        altimeter,
        &[
            ("isRelativeAltitudeAvailable", stubs::class_return_false as usize),
            ("isAbsoluteAltitudeAvailable", stubs::class_return_false as usize),
            ("authorizationStatus", authorization_status as usize),
        ],
    );
    methods(
        altimeter,
        &[
            (
                "startRelativeAltitudeUpdatesToQueue:withHandler:",
                start_altitude_updates as usize,
            ),
            ("stopRelativeAltitudeUpdates", stubs::return_nothing as usize),
            (
                "startAbsoluteAltitudeUpdatesToQueue:withHandler:",
                start_altitude_updates as usize,
            ),
            ("stopAbsoluteAltitudeUpdates", stubs::return_nothing as usize),
        ],
    );
}

extern "C" fn authorization_status(_: Class, _: Sel) -> isize {
    AUTHORIZATION_DENIED
}

extern "C" fn start_altitude_updates(_this: Id, _: Sel, queue: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let error = extras::error(
        MOTION_ERROR_DOMAIN,
        ERROR_NOT_AVAILABLE,
        "Altitude updates are not available on this device.",
    );
    if queue == 0 {
        call_block_later_releasing(handler, [0, error, 0], vec![error]);
        return;
    }
    let copied_handler = block_copy(handler as *mut BlockHeader) as usize;
    let mut block = QueuedErrorBlock {
        header: BlockHeader {
            isa: crate::apple_system::mach::stack_block_class(),
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: run_queued_error as usize,
            descriptor: &QUEUED_ERROR_DESCRIPTOR as *const BlockDescriptor as *const [usize; 4],
        },
        handler: AtomicUsize::new(copied_handler),
        error: AtomicUsize::new(error),
    };
    runtime::send(
        queue,
        "addOperationWithBlock:",
        &[&mut block as *mut QueuedErrorBlock as usize],
    );
    block_release(copied_handler as *mut BlockHeader);
    counted::release(error);
}

extern "C" fn copy_queued_error(destination: *mut BlockHeader, source: *const BlockHeader) {
    unsafe {
        let source = &*(source as *const QueuedErrorBlock);
        let destination = &*(destination as *const QueuedErrorBlock);
        let handler = source.handler.load(Ordering::Acquire);
        let error = source.error.load(Ordering::Acquire);
        destination
            .handler
            .store(block_copy(handler as *mut BlockHeader) as usize, Ordering::Release);
        destination.error.store(counted::retain(error), Ordering::Release);
    }
}

extern "C" fn dispose_queued_error(block: *mut BlockHeader) {
    let queued = unsafe { &*(block as *const QueuedErrorBlock) };
    let handler = queued.handler.swap(0, Ordering::AcqRel);
    let error = queued.error.swap(0, Ordering::AcqRel);
    if handler != 0 {
        block_release(handler as *mut BlockHeader);
    }
    if error != 0 {
        counted::release(error);
    }
}

extern "C" fn run_queued_error(block: usize) {
    let queued = unsafe { &*(block as *const QueuedErrorBlock) };
    let handler = queued.handler.swap(0, Ordering::AcqRel);
    let error = queued.error.swap(0, Ordering::AcqRel);
    if handler != 0 {
        let pool = counted::pool_push();
        let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
        let callback: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
        callback(handler, 0, error);
        counted::pool_pop(pool);
        block_release(handler as *mut BlockHeader);
    }
    if error != 0 {
        counted::release(error);
    }
}
