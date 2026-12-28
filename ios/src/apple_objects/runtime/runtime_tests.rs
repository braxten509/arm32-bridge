//! Unit tests for Objective-C message-trace limits, per-thread lookup cache invalidation and messages with many values.
//!
//! Run by `cargo test` as a companion module of `apple_objects::runtime`. Uses `super`
//! (`runtime::lock`, `alloc_instance`, `imp_for`) and `super::diagnostics` (`trace_wants`,
//! `TRACE_LIMIT`).
//!
//! Main parts, in order: test implementation constants, message-trace throttling test,
//! per-thread lookup-cache invalidation test, swizzled ARC methods, and a message with eight values.

use super::diagnostics::{trace_wants, TRACE_LIMIT};
use super::{alloc_instance, imp_for, lock, Imp};

// Code addresses only compared, never called.
const FIRST: Imp = 0x1000_1110;
const SECOND: Imp = 0x1000_2220;
const TEST_INSTANCE_SIZE: usize = 16;

#[own_test]
fn traced_message_is_logged_up_to_limit() {
    let pattern = regex::Regex::new(r"^-\[CDAudioManager ").unwrap();
    let wanted = "-[CDAudioManager playBackgroundMusic:loop:]";
    let logged = (1..=TRACE_LIMIT + 5)
        .filter(|_| trace_wants(&pattern, TRACE_LIMIT, wanted))
        .count();
    assert_eq!(logged, TRACE_LIMIT as usize, "one message logged {logged} times");
    assert!(
        !trace_wants(&pattern, TRACE_LIMIT, "-[CCDirector run]"),
        "a message the pattern does not name"
    );
}

/// Found methods are kept per thread; a method added later still wins.
#[own_test]
fn method_added_after_lookup_is_used() {
    let (class, spin) = {
        let mut runtime = lock();
        let class = runtime.define_class("LookupTestSpinner", 0, TEST_INSTANCE_SIZE);
        let spin = runtime.sel("lookupTestSpin");
        runtime.add_method(class, spin, FIRST);
        (class, spin)
    };
    let object = alloc_instance(class);
    // The second lookup finds the class initialized and keeps the answer.
    assert_eq!(imp_for(object, spin), Some(FIRST));
    assert_eq!(imp_for(object, spin), Some(FIRST));
    lock().add_method(class, spin, SECOND);
    assert_eq!(imp_for(object, spin), Some(SECOND));
}

/// A late change reaches existing descendants and survives reading the Method first.
#[own_test]
fn arc_uses_swizzled_methods_on_existing_subclasses() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::apple_objects::{arc_autorelease, arc_release, arc_retain, reflect};

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn retain(object: usize, _: usize) -> usize {
        CALLS.fetch_or(1, Ordering::Relaxed);
        object
    }
    extern "C" fn release(_: usize, _: usize) {
        CALLS.fetch_or(2, Ordering::Relaxed);
    }
    extern "C" fn autorelease(object: usize, _: usize) -> usize {
        CALLS.fetch_or(4, Ordering::Relaxed);
        object
    }
    extern "C" fn previous(object: usize, _: usize) -> usize {
        object
    }

    let (parent, child) = {
        let mut state = lock();
        let parent = state.define_class("ArcSwizzleParent", 0, TEST_INSTANCE_SIZE);
        let child = state.define_class("ArcSwizzleChild", parent, TEST_INSTANCE_SIZE);
        (parent, child)
    };
    let object = alloc_instance(child);
    let retain_selector = super::sel("retain");
    let release_selector = super::sel("release");
    let autorelease_selector = super::sel("autorelease");
    assert!(reflect::add_method(parent, retain_selector, previous as usize, 0));
    assert!(reflect::add_method(parent, release_selector, release as usize, 0));
    reflect::replace_method(parent, autorelease_selector, autorelease as usize, 0);
    let method = reflect::get_instance_method(child, retain_selector);
    assert_eq!(
        reflect::method_set_implementation(method, retain as usize),
        previous as usize
    );

    arc_retain(object);
    arc_release(object);
    arc_autorelease(object);
    assert_eq!(CALLS.load(Ordering::Relaxed), 7);
}

/// Values past the sixth travel in memory; every one has to arrive in its own place.
#[own_test]
fn message_with_eight_values_keeps_their_order() {
    type Word = usize;
    extern "C" fn joined(
        _: Word,
        _: Word,
        first: Word,
        second: Word,
        third: Word,
        fourth: Word,
        fifth: Word,
        sixth: Word,
        seventh: Word,
        eighth: Word,
    ) -> Word {
        [first, second, third, fourth, fifth, sixth, seventh, eighth]
            .iter()
            .fold(0, |number, digit| number * 10 + digit)
    }

    let class = {
        let mut state = lock();
        let class = state.define_class("EightValuesTest", 0, TEST_INSTANCE_SIZE);
        let selector = state.sel("eightValues::::::::");
        state.add_method(class, selector, joined as usize);
        class
    };
    let object = alloc_instance(class);
    let answer = super::send(object, "eightValues::::::::", &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(answer, 12_345_678);
}
