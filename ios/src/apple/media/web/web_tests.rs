//! Unit tests for offline `NSURLConnection` delegate lifetime and `NSURLCache` capacities.
//!
//! Compiled under `#[cfg(test)]` by `super::mod`. Uses `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::fw::{runloop, string}`, and `crate::loader::run`.
//!
//! Main parts, in order: shared retain-count tracking statics, delegate test methods, and tests
//! for `NSURLConnection` delegate lifetime and `NSURLCache` configuration.

use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;
use std::sync::{Mutex, Once};
use std::time::Instant;

const DEFAULT_CACHE_MEMORY_BYTES: usize = 512 * 1024;
const CALLBACK_WAIT_SECONDS: f64 = 5.0;

static COUNTS: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());
static COUNTS_IN_CALLBACK: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());

/// Verifies `NSURLConnection` retains its delegate until failure delivery or cancellation.
///
/// Matches Apple's `NSURLConnectionInternal` (`-initWithInfo:` retains the delegate, and
/// `_withConnectionDisconnectFromConnection` releases it after the last callback). A cancelled
/// connection tells its delegate nothing more and releases it immediately.
#[test]
fn connection_holds_its_delegate_until_its_last_callback() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("WebHeldDelegate", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("connection:didFailWithError:", failed as usize),
        ],
    );
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("http://example.com/")],
    );
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    let connect = |start: bool| {
        let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change_count(delegate, 1);
        let connection = runtime::send(runtime::class_named("NSURLConnection"), "alloc", &[]);
        runtime::send(
            connection,
            "initWithRequest:delegate:startImmediately:",
            &[request, delegate, start as usize],
        );
        runtime::send(delegate, "release", &[]);
        (delegate, connection)
    };
    // Started only after the test let go of its delegate: other tests' threads run the main loop
    // too, and one could deliver the failure between -init and the test's -release.
    let (failing, started) = connect(false);
    runtime::send(started, "start", &[]);
    let (cancelled, connection) = connect(false);
    // Cancelled before its start: other tests run the main loop too.
    runtime::send(connection, "cancel", &[]);
    runtime::send(connection, "start", &[]);
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < CALLBACK_WAIT_SECONDS {
        run_loop::run_main_loop_briefly();
        if COUNTS_IN_CALLBACK
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry.0 == failing)
        {
            break;
        }
    }
    let heard = COUNTS_IN_CALLBACK.lock().unwrap().clone();
    assert_eq!(
        heard
            .iter()
            .filter(|entry| entry.0 == failing)
            .map(|entry| entry.1)
            .collect::<Vec<_>>(),
        [1],
        "heard once, still held"
    );
    assert!(
        !heard.iter().any(|entry| entry.0 == cancelled),
        "a cancelled connection says nothing"
    );
    assert_eq!((count_of(failing), count_of(cancelled)), (0, 0), "both let go of");
}

#[test]
fn url_caches_keep_their_capacities_and_the_shared_one_can_change() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSURLCache");
    let shared = runtime::send(class, "sharedURLCache", &[]);
    assert_ne!(shared, 0);
    assert_eq!(
        runtime::send(shared, "memoryCapacity", &[]),
        DEFAULT_CACHE_MEMORY_BYTES,
        "iOS's default"
    );
    let path = string::make("Cache.db");
    let cache = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithMemoryCapacity:diskCapacity:diskPath:",
        &[4096, 1 << 20, path],
    );
    assert_eq!(
        (
            runtime::send(cache, "memoryCapacity", &[]),
            runtime::send(cache, "diskCapacity", &[])
        ),
        (4096, 1 << 20)
    );
    runtime::send(class, "setSharedURLCache:", &[cache]);
    assert_eq!(runtime::send(class, "sharedURLCache", &[]), cache);
    runtime::send(cache, "removeAllCachedResponses", &[]);
    assert_eq!(runtime::send(cache, "currentMemoryUsage", &[]), 0);
    runtime::send(class, "setSharedURLCache:", &[shared]);
}

fn count_of(object: Id) -> isize {
    COUNTS
        .lock()
        .unwrap()
        .iter()
        .find(|(tracked, _)| *tracked == object)
        .map_or(0, |entry| entry.1)
}

fn change_count(object: Id, delta: isize) {
    let mut counts = COUNTS.lock().unwrap();
    match counts.iter_mut().find(|(tracked, _)| *tracked == object) {
        Some(entry) => entry.1 += delta,
        None => counts.push((object, delta)),
    }
}

extern "C" fn counted_retain(this: Id, _selector: Sel) -> Id {
    change_count(this, 1);
    this
}

extern "C" fn counted_release(this: Id, _selector: Sel) {
    change_count(this, -1);
}

extern "C" fn failed(this: Id, _selector: Sel, _connection: Id, _error: Id) {
    COUNTS_IN_CALLBACK.lock().unwrap().push((this, count_of(this)));
}
