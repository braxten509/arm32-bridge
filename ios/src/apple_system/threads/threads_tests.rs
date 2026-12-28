//! Unit tests for Apple thread creation, stack-size rules, cancellation, and Mach thread IDs.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::{cancellation, lifecycle, locks}`,
//! `crate::apple_system::host`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: shared test state and `Waiter` struct, unit tests covering real-time
//! scheduling fallback, Apple stack-size validation, deferred cancellation on conditions and
//! pipes, and `pthread_mach_thread_np`, followed by private C thread-entry helpers.

use super::cancellation::{ios_pthread_cancel, APPLE_PTHREAD_CANCELED};
use super::ios_read;
use super::lifecycle::{ios_pthread_create, ios_pthread_join, pthread_mach_thread_number};
use super::locks::{condition_wait, mutex_lock};
use super::scheduling::attributes_set_schedule_policy;
use crate::apple::shared::test_gate::{open_when_blocking, Gate};
use crate::apple_system::host;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

const APPLE_SCHED_FIFO: i32 = 4;

struct Waiter {
    mutex: libc::pthread_mutex_t,
    condition: libc::pthread_cond_t,
}

static CHILD_THREAD_ID: AtomicU64 = AtomicU64::new(0);
/// Opened by each thread below as it blocks, waiting to be cancelled.
static BLOCKING: LazyLock<Arc<Gate>> = LazyLock::new(Default::default);

/// A thread requesting real-time priority still starts and leaves the caller's attributes intact.
#[own_test]
fn real_time_thread_still_starts() {
    extern "C" fn body(argument: *mut libc::c_void) -> *mut libc::c_void {
        argument
    }
    unsafe {
        let mut attributes: libc::pthread_attr_t = std::mem::zeroed();
        libc::pthread_attr_init(&mut attributes);
        assert_eq!(attributes_set_schedule_policy(&mut attributes, APPLE_SCHED_FIFO), 0);
        let parameter = libc::sched_param { sched_priority: 50 };
        assert_eq!(host::pthread_attr_setschedparam(&mut attributes, &parameter), 0);
        let mut thread: libc::pthread_t = std::mem::zeroed();
        assert_eq!(
            ios_pthread_create(&mut thread, &attributes, body as usize, 7),
            0,
            "the thread was refused"
        );
        let mut output = std::ptr::null_mut();
        libc::pthread_join(thread, &mut output);
        assert_eq!(output as usize, 7);
        let mut policy = 0;
        host::pthread_attr_getschedpolicy(&attributes, &mut policy);
        assert_eq!(policy, libc::SCHED_FIFO);
    }
}

/// Stack sizes accept whole 16 KiB Apple pages from 16 KiB up and reject smaller or unaligned sizes.
#[own_test]
fn stack_sizes_follow_apple_rules() {
    let mut registry = Registry::default();
    crate::apple_system::register(&mut registry);
    let set_stack: extern "C" fn(*mut libc::pthread_attr_t, usize) -> i32 =
        unsafe { std::mem::transmute(registry.get("pthread_attr_setstacksize").unwrap().0) };
    let create: extern "C" fn(
        *mut libc::pthread_t,
        *const libc::pthread_attr_t,
        extern "C" fn(usize) -> usize,
        usize,
    ) -> i32 = unsafe { std::mem::transmute(registry.get("pthread_create").unwrap().0) };
    let mut attributes: libc::pthread_attr_t = unsafe { std::mem::zeroed() };
    unsafe { libc::pthread_attr_init(&mut attributes) };
    assert_eq!(set_stack(&mut attributes, 16384), 0, "a 16 KiB stack was refused");
    assert_eq!(set_stack(&mut attributes, 32768), 0);
    assert_eq!(
        set_stack(&mut attributes, 16383),
        libc::EINVAL,
        "a stack under 16 KiB was taken"
    );
    assert_eq!(
        set_stack(&mut attributes, 20000),
        libc::EINVAL,
        "a stack that isn't whole pages was taken"
    );
    static RAN: AtomicU64 = AtomicU64::new(0);
    extern "C" fn body(value: usize) -> usize {
        RAN.store(value as u64, Ordering::SeqCst);
        0
    }
    let mut thread: libc::pthread_t = 0;
    assert_eq!(create(&mut thread, &attributes, body, 7), 0);
    unsafe { libc::pthread_join(thread, std::ptr::null_mut()) };
    assert_eq!(RAN.load(Ordering::SeqCst), 7);
    unsafe { libc::pthread_attr_destroy(&mut attributes) };
}

/// Cancelling wakes condition and pipe-read waiters, returning `APPLE_PTHREAD_CANCELED` with mutex held.
#[own_test]
fn cancelled_condition_waiter_ends_cancelled() {
    let waiter = Box::leak(Box::new(Waiter {
        mutex: libc::PTHREAD_MUTEX_INITIALIZER,
        condition: libc::PTHREAD_COND_INITIALIZER,
    }));
    let mut thread: libc::pthread_t = 0;
    let argument = waiter as *mut Waiter as *mut libc::c_void;
    assert_eq!(
        unsafe { libc::pthread_create(&mut thread, std::ptr::null(), wait_forever, argument) },
        0
    );
    BLOCKING.wait();
    assert_eq!(ios_pthread_cancel(thread), 0);
    let mut value: *mut libc::c_void = std::ptr::null_mut();
    assert_eq!(unsafe { libc::pthread_join(thread, &mut value) }, 0);
    assert_eq!(value as usize, APPLE_PTHREAD_CANCELED);
    assert_eq!(
        unsafe { libc::pthread_mutex_trylock(&mut waiter.mutex) },
        libc::EBUSY,
        "mutex not held after the cancel"
    );

    // A thread blocked in read on an empty pipe ends too, and pthread_join hands back PTHREAD_CANCELED.
    let mut pipe_descriptors = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(pipe_descriptors.as_mut_ptr()) }, 0);
    let mut reader: libc::pthread_t = 0;
    assert_eq!(
        ios_pthread_create(
            &mut reader,
            std::ptr::null(),
            read_forever as usize,
            pipe_descriptors[0] as usize
        ),
        0
    );
    BLOCKING.wait_for_opens(2);
    assert_eq!(ios_pthread_cancel(reader), 0);
    let mut value: *mut libc::c_void = std::ptr::null_mut();
    assert_eq!(ios_pthread_join(reader, &mut value), 0);
    assert_eq!(value as usize, APPLE_PTHREAD_CANCELED, "the reader wasn't cancelled");
    unsafe {
        libc::close(pipe_descriptors[0]);
        libc::close(pipe_descriptors[1]);
    }
}

#[own_test]
fn mach_thread_numbers_belong_to_the_asked_thread() {
    let mut thread: libc::pthread_t = 0;
    assert_eq!(ios_pthread_create(&mut thread, std::ptr::null(), child as usize, 0), 0);
    let asked = pthread_mach_thread_number(thread);
    unsafe { libc::pthread_join(thread, std::ptr::null_mut()) };
    assert_eq!(asked as u64, CHILD_THREAD_ID.load(Ordering::SeqCst));
    assert_ne!(asked, unsafe { libc::gettid() } as u32);
    assert_eq!(
        pthread_mach_thread_number(unsafe { libc::pthread_self() }),
        unsafe { libc::gettid() } as u32
    );
}

extern "C" fn child(_: *mut libc::c_void) -> *mut libc::c_void {
    CHILD_THREAD_ID.store(unsafe { libc::gettid() } as u64, Ordering::SeqCst);
    std::ptr::null_mut()
}

extern "C" fn wait_forever(waiter: *mut libc::c_void) -> *mut libc::c_void {
    let waiter = waiter as *mut Waiter;
    unsafe {
        mutex_lock(&mut (*waiter).mutex);
        open_when_blocking(&BLOCKING);
        loop {
            condition_wait(&mut (*waiter).condition, &mut (*waiter).mutex);
        }
    }
}

extern "C" fn read_forever(descriptor: *mut libc::c_void) -> *mut libc::c_void {
    let mut byte = 0u8;
    open_when_blocking(&BLOCKING);
    ios_read(descriptor as usize as i32, &mut byte as *mut u8 as *mut _, 1);
    std::ptr::null_mut()
}
