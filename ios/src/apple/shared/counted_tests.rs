//! Unit tests for host reference counting, autorelease pools, weak slots, and pointer checks.
//!
//! Covers `super::counted` single-threaded lifecycle, multi-threaded retain/release balance, and
//! ARM64 top-byte heap tag filtering used on Android devices.
//!
//! Main parts, in order: test constants and cleanup recorder, lifecycle test, stress test, and
//! plausible-pointer filter test.

use std::sync::Mutex;

use super::counted::{
    autorelease, count, count_class, is_plausible_object, keep, load_weak_retained, pool_drain, pool_mark, pool_pop,
    pool_push, release, retain, root_is_deallocating, root_try_retain, store_weak, track, POINTER_ALIGNMENT_MASK,
};
use crate::apple_objects::runtime::Id;

const FAKE_COUNTED_CLASS: usize = 0x7000_0000;
const FAKE_UNCOUNTED_CLASS: usize = 0x1234;
const STRESS_THREADS: usize = 8;
const STRESS_ITERATIONS: usize = 2000;

static CLEANED: Mutex<Vec<Id>> = Mutex::new(Vec::new());

fn note(object: Id) {
    CLEANED.lock().unwrap().push(object);
}

fn cleaned(object: Id) -> usize {
    CLEANED.lock().unwrap().iter().filter(|&&entry| entry == object).count()
}

/// Allocates a fake object of a counted class (only its leading class pointer is read).
fn fake_object() -> Id {
    count_class(FAKE_COUNTED_CLASS);
    Box::leak(Box::new(FAKE_COUNTED_CLASS)) as *mut usize as Id
}

#[own_test]
fn counts_pools_and_holders_free_once_at_the_right_time() {
    let (image, kept) = (fake_object(), fake_object());
    let other = Box::leak(Box::new(FAKE_UNCOUNTED_CLASS)) as *mut usize as Id;
    track(image, note);
    // A factory's result: +1 and autoreleased, then retained by its user.
    let mark = pool_mark();
    autorelease(image);
    retain(image);
    pool_drain(mark);
    assert_eq!(count(image), Some(1));
    release(image);
    assert_eq!(cleaned(image), 1);
    release(image); // extra releases do nothing more
    assert_eq!(cleaned(image), 1);
    // Kept by a holder: survives its creator's release and the pool.
    track(kept, note);
    let token = pool_push();
    autorelease(kept);
    keep(kept);
    pool_pop(token);
    assert_eq!((count(kept), cleaned(kept)), (Some(1), 0));
    // Objects that are not listed are left alone.
    retain(other);
    release(other);
    assert_eq!(count(other), None);
    // A weak reference: loading it gives +1; once the object goes it reads nil.
    let weak_target = fake_object();
    track(weak_target, note);
    let mut slot: Id = 0;
    store_weak(&mut slot, weak_target);
    assert_eq!(load_weak_retained(&slot), weak_target);
    assert_eq!(count(weak_target), Some(2));
    release(weak_target);
    release(weak_target);
    assert_eq!((slot, load_weak_retained(&slot)), (0, 0));
    store_weak(&mut slot, 0);
}

#[own_test]
fn counting_from_many_threads_frees_exactly_once() {
    let object = fake_object();
    track(object, note);
    let threads: Vec<_> = (0..STRESS_THREADS)
        .map(|_| {
            std::thread::spawn(move || {
                for _ in 0..STRESS_ITERATIONS {
                    retain(object);
                    release(object);
                }
            })
        })
        .collect();
    for handle in threads {
        handle.join().unwrap();
    }
    assert_eq!((count(object), cleaned(object)), (Some(1), 0));
    release(object);
    assert_eq!(cleaned(object), 1);
}

#[own_test]
fn plausible_object_accepts_android_top_byte_tags_and_rejects_sentinels() {
    assert!(is_plausible_object(0x0000_7fff_1234_5678));
    assert!(is_plausible_object(0xb400_d9d1_2102_d300));
    assert!(is_plausible_object(0x0f00_d9d1_2102_d300));
    assert!(!is_plausible_object(0));
    assert!(!is_plausible_object(0xb400_0000_0000_0000));
    assert!(!is_plausible_object(0x8000_0000_0000_0008));
    assert!(!is_plausible_object(0x0000_7fff_1234_5679));
    assert!(!is_plausible_object(usize::MAX));
    assert!(!is_plausible_object(!POINTER_ALIGNMENT_MASK));
}

#[own_test]
fn root_try_retain_and_deallocating_follow_object_lifecycle() {
    let target = fake_object();
    track(target, note);
    assert!(!root_is_deallocating(target));
    assert!(root_try_retain(target));
    assert_eq!(count(target), Some(2));
    release(target);
    release(target);
    assert_eq!(cleaned(target), 1);
}
