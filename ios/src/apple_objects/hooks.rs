//! Where a program may put its own code into the Objective-C runtime.
//!
//! Also here: the two runtime calls that undo what the runtime keeps.
//!
//! Used by `apple_objects::register`, `loader::cxx` (the C++ side of exceptions), `apple::core_data::exception`
//! (uncaught exceptions), `apple_objects` (enumeration mutation) and `message_forward`. Uses `super::runtime`.
//!
//! As on Apple's runtime, each "set" call hands back what was there before, so the new code can pass on to it.
//!
//! Main parts, in order: `register`, exceptions (preprocessor, matcher, uncaught handler), enumeration
//! mutation, message forwarding, associated objects and caches.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::loader::symbols::Registry;

use super::runtime::{lock, Class, Id};

/// The game's own code; 0 while the runtime's own answer stands.
static PREPROCESSOR: AtomicUsize = AtomicUsize::new(0);
static MATCHER: AtomicUsize = AtomicUsize::new(0);
static UNCAUGHT_HANDLER: AtomicUsize = AtomicUsize::new(0);
static MUTATION_HANDLER: AtomicUsize = AtomicUsize::new(0);
static FORWARD_HANDLER: AtomicUsize = AtomicUsize::new(0);

pub(super) fn register(registry: &mut Registry) {
    registry.function("objc_setExceptionPreprocessor", set_preprocessor as usize);
    registry.function("objc_setExceptionMatcher", set_matcher as usize);
    registry.function("objc_setUncaughtExceptionHandler", set_uncaught_handler as usize);
    registry.function("objc_setEnumerationMutationHandler", set_mutation_handler as usize);
    registry.function("objc_setForwardHandler", set_forward_handler as usize);
    registry.function("objc_removeAssociatedObjects", remove_all_associated as usize);
    registry.function("_objc_flush_caches", flush_caches as usize);
}

/// Stores the game's code in `place` and gives what was there, `usual` if that was the runtime's own.
fn swap(place: &AtomicUsize, code: usize, usual: usize) -> usize {
    match place.swap(code, Ordering::AcqRel) {
        0 => usual,
        previous => previous,
    }
}

// ----- Exceptions -----

extern "C" fn usual_preprocessor(exception: Id) -> Id {
    exception
}

extern "C" fn usual_matcher(catch_class: Class, exception: Id) -> i32 {
    let runtime = lock();
    i32::from(exception != 0 && runtime.is_subclass(runtime.class_of(exception), catch_class))
}

extern "C" fn set_preprocessor(code: usize) -> usize {
    swap(&PREPROCESSOR, code, usual_preprocessor as usize)
}

extern "C" fn set_matcher(code: usize) -> usize {
    swap(&MATCHER, code, usual_matcher as usize)
}

extern "C" fn set_uncaught_handler(code: usize) -> usize {
    swap(
        &UNCAUGHT_HANDLER,
        code,
        crate::apple::core_data::exception::tell_uncaught_handler as usize,
    )
}

/// What `objc_exception_throw` throws for `exception`.
pub fn preprocess(exception: Id) -> Id {
    match PREPROCESSOR.load(Ordering::Acquire) {
        0 => exception,
        code => {
            // SAFETY: a `id (*)(id)` of the game.
            let code: extern "C-unwind" fn(Id) -> Id = unsafe { std::mem::transmute(code) };
            code(exception)
        }
    }
}

/// Whether a `@catch` of `catch_class` takes `exception`.
pub fn catches(catch_class: Class, exception: Id) -> bool {
    match MATCHER.load(Ordering::Acquire) {
        0 => usual_matcher(catch_class, exception) != 0,
        code => {
            // SAFETY: an `int (*)(Class, id)` of the game.
            let code: extern "C" fn(Class, Id) -> i32 = unsafe { std::mem::transmute(code) };
            code(catch_class, exception) != 0
        }
    }
}

/// The handler the game set with `objc_setUncaughtExceptionHandler`, if any.
pub fn uncaught_handler() -> Option<extern "C" fn(Id)> {
    let code = UNCAUGHT_HANDLER.load(Ordering::Acquire);
    // SAFETY: a `void (*)(id)` of the game.
    (code != 0).then(|| unsafe { std::mem::transmute::<usize, extern "C" fn(Id)>(code) })
}

// ----- Enumeration mutation and forwarding -----

extern "C" fn set_mutation_handler(code: usize) {
    MUTATION_HANDLER.store(code, Ordering::Release);
}

/// The handler that takes the place of the exception for a collection changed while walked.
pub fn mutation_handler() -> Option<extern "C-unwind" fn(Id)> {
    let code = MUTATION_HANDLER.load(Ordering::Acquire);
    // SAFETY: a `void (*)(id)` of the game.
    (code != 0).then(|| unsafe { std::mem::transmute::<usize, extern "C-unwind" fn(Id)>(code) })
}

/// The second code is for structures returned in memory, which an arm64 iPhone has no separate call for.
extern "C" fn set_forward_handler(code: usize, _structure_code: usize) {
    FORWARD_HANDLER.store(code, Ordering::Release);
}

/// The game's code for `_objc_msgForward`, or 0.
pub fn forward_handler() -> usize {
    FORWARD_HANDLER.load(Ordering::Acquire)
}

// ----- What the runtime keeps -----

extern "C" fn remove_all_associated(object: Id) {
    if object != 0 {
        super::remove_associated(object);
    }
}

/// Forgets remembered method lookups: of `class` and its metaclass, or all of them for Nil.
extern "C" fn flush_caches(class: Class) {
    let mut runtime = lock();
    let meta = runtime.classes.get(&class).map_or(0, |record| record.partner);
    runtime.invalidate_caches(class, meta);
}
