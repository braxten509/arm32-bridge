//! Unit tests for Objective-C message-trace limits and per-thread lookup cache invalidation.
//!
//! Run by `cargo test` as a companion module of `apple_objects::runtime`. Uses `super`
//! (`runtime::lock`, `alloc_instance`, `imp_for`) and `super::diagnostics` (`trace_wants`,
//! `TRACE_LIMIT`).
//!
//! Main parts, in order: test implementation constants, message-trace throttling test, and
//! per-thread lookup-cache invalidation test.

use super::diagnostics::{trace_wants, TRACE_LIMIT};
use super::{alloc_instance, imp_for, lock, Imp};

// Code addresses only compared, never called.
const FIRST: Imp = 0x1000_1110;
const SECOND: Imp = 0x1000_2220;
const TEST_INSTANCE_SIZE: usize = 16;

#[test]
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
#[test]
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
