//! `NSException` stand-in, throwing, uncaught-handler dispatch, and 32-bit deferred raising.
//!
//! Used by `crate::apple::register`, `crate::apple_objects::runtime::dispatch`, `crate::loader::cxx`,
//! `super::predicate`, and the 32-bit guest bridge. `-raise` throws through `objc_exception_throw`
//! so Objective-C `@catch` and C++ `catch (...)` blocks see it as on iOS.
//!
//! Uses `crate::apple::shared::object`, `super::{collections, string}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::libc::variadic`, and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: exception name constants, thread-local 32-bit raise state, public raise
//! and summary entry points, `NSException` Objective-C methods, and unit tests.

use std::cell::Cell;

use super::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::report;
use crate::loader::symbols::{leak, lookup, Registry};

/// The value of Foundation's `NSUndefinedKeyException` (used by key-value coding).
pub const UNDEFINED_KEY: &str = "NSUnknownKeyException";

const EXCEPTION_INSTANCE_SIZE: usize = 32;
const FIELDS_OFFSET: usize = 8;
const NAME_FIELD: usize = 0;
const REASON_FIELD: usize = 1;
const USER_INFO_FIELD: usize = 2;

/// Foundation's exception names; each is a string with its own name (except
/// `NSUndefinedKeyException`, which is [`UNDEFINED_KEY`]).
const NAMES: [&str; 16] = [
    "NSGenericException",
    "NSRangeException",
    "NSInvalidArgumentException",
    "NSInternalInconsistencyException",
    "NSMallocException",
    "NSObjectInaccessibleException",
    "NSObjectNotAvailableException",
    "NSDestinationInvalidException",
    "NSPortTimeoutException",
    "NSInvalidSendPortException",
    "NSInvalidReceivePortException",
    "NSPortSendException",
    "NSPortReceiveException",
    "NSCharacterConversionException",
    "NSFileHandleOperationException",
    "NSParseErrorException",
];

thread_local! {
    /// How many 32-bit game messages this thread's host code is answering.
    static GAME_CALLS: Cell<usize> = const { Cell::new(0) };
    /// The exception host code raised for the innermost 32-bit game message.
    static RAISED: Cell<Id> = const { Cell::new(0) };
}

/// Registers `NSException` and Foundation's standard exception name constants.
pub fn register(registry: &mut Registry) {
    for name in NAMES {
        registry.data(name, leak(string::make(name)));
    }
    registry.data("NSUndefinedKeyException", leak(string::make(UNDEFINED_KEY)));
    registry.data(
        "NSInconsistentArchiveException",
        leak(string::make("NSArchiverArchiveInconsistency")),
    );
    let class = define_class("NSException", "NSObject", EXCEPTION_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("exceptionWithName:reason:userInfo:", exception_with_name as usize),
            ("raise:format:", ios_exception_raise_format as usize),
            ("raise:format:arguments:", exception_raise_format_arguments as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithName:reason:userInfo:", exception_init as usize),
            ("name", exception_name as usize),
            ("reason", exception_reason as usize),
            ("userInfo", exception_user_info as usize),
            ("description", exception_description as usize),
            ("callStackSymbols", exception_call_stack as usize),
            ("callStackReturnAddresses", exception_call_stack as usize),
            ("copyWithZone:", exception_copy as usize),
            ("raise", exception_raise as usize),
        ],
    );
}

/// Runs host work, returning any exception it raised (see [`raise`]) instead of throwing it.
///
/// The bridge throws that exception inside the 32-bit game whose message was being answered so
/// the game's own `@catch` handlers can catch it.
pub fn catching<R>(work: impl FnOnce() -> R) -> (R, Option<Id>) {
    let outer = RAISED.with(|raised_cell| raised_cell.replace(0));
    GAME_CALLS.with(|depth_cell| depth_cell.set(depth_cell.get() + 1));
    let result = work();
    GAME_CALLS.with(|depth_cell| depth_cell.set(depth_cell.get() - 1));
    let raised = RAISED.with(|raised_cell| raised_cell.replace(outer));
    (result, (raised != 0).then_some(raised))
}

/// Reports whether this thread's host code is answering a 32-bit game's message.
pub fn answering_game() -> bool {
    GAME_CALLS.with(|depth_cell| depth_cell.get()) > 0
}

/// Reports whether host code answering a 32-bit game's message has already raised.
///
/// Rust frames cannot unwind like guest frames, so subsequent messages sent by host code do
/// nothing and return 0 until the bridge throws the exception in the guest.
pub fn pending() -> bool {
    answering_game() && RAISED.with(|raised_cell| raised_cell.get()) != 0
}

/// Raises `exception` from host code, deferring for 32-bit game calls or throwing immediately.
pub fn raise(exception: Id) {
    if answering_game() {
        RAISED.with(|raised_cell| {
            if raised_cell.get() == 0 {
                raised_cell.set(exception);
            }
        });
        return;
    }
    throw(exception)
}

/// Throws `exception` through `objc_exception_throw`, or stops via [`uncaught`] if unavailable.
pub fn throw(exception: Id) -> ! {
    match lookup("objc_exception_throw") {
        Some((address, _)) => {
            let throw_function: extern "C-unwind" fn(Id) -> ! = unsafe { std::mem::transmute(address) };
            throw_function(exception)
        }
        None => uncaught(exception),
    }
}

/// Formats an exception as `"Name: reason"` for `STOP` log lines.
pub fn summary(exception: Id) -> String {
    if exception == 0 {
        return "nil".into();
    }
    // `class_named` takes the runtime lock itself, so call it before locking.
    let exception_class = runtime::class_named("NSException");
    let is_exception = {
        let runtime_state = runtime::lock();
        runtime_state.is_subclass(runtime_state.class_of(exception), exception_class)
    };
    if !is_exception {
        return format!(
            "{} ({})",
            string::describe(exception),
            string::describe_class_of(exception)
        );
    }
    let name = string::get(runtime::send(exception, "name", &[]));
    let reason = runtime::send(exception, "reason", &[]);
    if reason == 0 {
        name
    } else {
        format!("{name}: {}", string::get(reason))
    }
}

/// Handles an uncaught Objective-C exception: runs the handler, logs the summary, and exits.
///
/// The handler is the one set with `objc_setUncaughtExceptionHandler`, else Foundation's
/// [`tell_uncaught_handler`].
pub fn uncaught(exception: Id) -> ! {
    match crate::apple_objects::hooks::uncaught_handler() {
        Some(handler) => handler(exception),
        None => tell_uncaught_handler(exception),
    }
    crate::log!("STOP: uncaught Objective-C exception: {}", summary(exception));
    report::finish(1);
}

/// Foundation's own uncaught handler: calls the one registered with `NSSetUncaughtExceptionHandler`,
/// read via `NSGetUncaughtExceptionHandler`.
pub extern "C" fn tell_uncaught_handler(exception: Id) {
    let handler = lookup("NSGetUncaughtExceptionHandler")
        .map(|(address, _)| {
            let getter: extern "C" fn() -> usize = unsafe { std::mem::transmute(address) };
            getter()
        })
        .unwrap_or(0);
    if handler != 0 {
        // Log before invoking: the game's handler often terminates the process itself.
        crate::log!(
            "uncaught Objective-C exception: {}; calling the game's uncaught exception handler",
            summary(exception)
        );
        let handler_function: extern "C" fn(Id) = unsafe { std::mem::transmute(handler) };
        handler_function(exception);
    }
}

// ----- NSException: { isa, name, reason, userInfo } -----

fn fields(object: Id) -> *mut [Id; 3] {
    (object + FIELDS_OFFSET) as *mut [Id; 3]
}

fn field(object: Id, index: usize) -> Id {
    unsafe { (*fields(object))[index] }
}

fn copied(object: Id) -> Id {
    if object == 0 {
        0
    } else {
        runtime::send(object, "copy", &[])
    }
}

fn raise_new(class: Class, name: Id, reason: Id) {
    let exception = runtime::send(class, "exceptionWithName:reason:userInfo:", &[name, reason, 0]);
    runtime::send(exception, "raise", &[]);
    // If a subclass overrides `-raise` and returns, Apple throws the exception anyway.
    raise(exception)
}

extern "C" fn exception_init(this: Id, _: Sel, name: Id, reason: Id, user_info: Id) -> Id {
    unsafe { *fields(this) = [copied(name), copied(reason), copied(user_info)] };
    this
}

extern "C" fn exception_with_name(class: Class, _: Sel, name: Id, reason: Id, user_info: Id) -> Id {
    let object = runtime::send(class, "alloc", &[]);
    runtime::send(object, "initWithName:reason:userInfo:", &[name, reason, user_info])
}

extern "C" fn exception_name(this: Id, _: Sel) -> Id {
    field(this, NAME_FIELD)
}

extern "C" fn exception_reason(this: Id, _: Sel) -> Id {
    field(this, REASON_FIELD)
}

extern "C" fn exception_user_info(this: Id, _: Sel) -> Id {
    field(this, USER_INFO_FIELD)
}

/// Describes an exception by its reason, falling back to its name as on Apple.
extern "C" fn exception_description(this: Id, _: Sel) -> Id {
    match field(this, REASON_FIELD) {
        0 => runtime::send(this, "name", &[]),
        reason => reason,
    }
}

/// Returns an empty call stack list (stack capture is not recorded).
extern "C" fn exception_call_stack(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn exception_copy(this: Id, _: Sel, _zone: usize) -> Id {
    crate::apple::shared::counted::retain(this)
}

/// Throws the exception the same way Objective-C `@throw` does.
extern "C-unwind" fn exception_raise(this: Id, _: Sel) {
    raise(this);
}

crate::apple_system::libc::variadic!(ios_exception_raise_format, 4, ios_exception_raise_format_impl);

/// `+[NSException raise:format:]`, reading variadic format arguments from 8-byte stack slots.
#[no_mangle]
extern "C" fn ios_exception_raise_format_impl(class: Class, _: Sel, name: Id, format: Id, varargs: *const u64) {
    let reason = if format == 0 {
        0
    } else {
        string::make(&string::format_object(format, varargs))
    };
    raise_new(class, name, reason);
}

/// `+[NSException raise:format:arguments:]` (an ARM64 `va_list` points at the same 8-byte slots).
extern "C" fn exception_raise_format_arguments(class: Class, _: Sel, name: Id, format: Id, varargs: *const u64) {
    let reason = if format == 0 {
        0
    } else {
        string::make(&string::format_object(format, varargs))
    };
    raise_new(class, name, reason);
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// `summary()` must not hold the runtime lock while looking up `NSException`.
    ///
    /// That lock is non-reentrant, so holding it would freeze the app on an uncaught exception
    /// instead of printing a `STOP` line and exiting.
    #[own_test]
    fn an_exception_summary_does_not_lock_itself() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(crate::loader::run::setup);
        let make_string = string::make;
        let exception = runtime::send(
            runtime::class_named("NSException"),
            "exceptionWithName:reason:userInfo:",
            &[make_string("Name"), make_string("why"), 0],
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || sender.send(summary(exception)).unwrap());
        assert_eq!(
            receiver
                .recv_timeout(crate::apple::shared::test_gate::HANG_LIMIT)
                .as_deref(),
            Ok("Name: why")
        );
    }
}
