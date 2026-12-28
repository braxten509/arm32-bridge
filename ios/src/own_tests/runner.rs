//! Runs the own tests and tells how each went.
//!
//! Used by `ios/src/main.rs` for `ios-run own-tests`. Uses the list of `super::OwnTest`s that `#[own_test]`
//! left in the finished program.
//!
//! Each test runs on a new thread of its own, several at a time, as Rust's own test runner does it.
//! While they run, everything the program writes goes to a file, so the results stay readable.
//!
//! Main parts, in order: `run_all`, the list, the place for output and the workers.

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use super::OwnTest;

/// What went wrong in each test that stopped, by its thread's name.
static FAULTS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Runs every test whose name holds `wanted`, and returns whether all passed.
pub fn run_all(wanted: &str, ignored: bool) -> bool {
    super::RUNNING.store(true, Ordering::Relaxed);
    let mut tests: Vec<&OwnTest> = list().iter().filter(|test| short_name(test).contains(wanted)).collect();
    tests.sort_by_key(|test| short_name(test));
    let all = tests.len();
    tests.retain(|test| test.ignored == ignored);
    let results = Mutex::new(set_output_aside());
    tell(&results, &format!("running {} tests", tests.len()));
    std::panic::set_hook(Box::new(|fault| {
        let name = std::thread::current()
            .name()
            .unwrap_or("a thread without a name")
            .to_string();
        eprintln!("{name}: {fault}");
        let mut faults = FAULTS.lock().unwrap_or_else(PoisonError::into_inner);
        faults
            .get_or_insert_with(HashMap::new)
            .entry(name)
            .or_insert(fault.to_string());
    }));
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(Vec::new());
    let started = std::time::Instant::now();
    let workers = std::thread::available_parallelism().map_or(4, |count| count.get());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(test) = tests.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = short_name(test);
                    let passed = passes(test);
                    tell(
                        &results,
                        &format!("test {name} ... {}", if passed { "ok" } else { "FAILED" }),
                    );
                    if !passed {
                        failed.lock().unwrap_or_else(PoisonError::into_inner).push(name);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap_or_else(PoisonError::into_inner);
    let faults = FAULTS.lock().unwrap_or_else(PoisonError::into_inner);
    for name in &failed {
        let fault = faults.as_ref().and_then(|faults| faults.get(*name));
        tell(
            &results,
            &format!("failed: {name}\n{}", fault.map_or("no message", String::as_str)),
        );
    }
    let outcome = if failed.is_empty() { "ok" } else { "FAILED" };
    let (passed, left_out) = (tests.len() - failed.len(), all - tests.len());
    let seconds = started.elapsed().as_secs_f64();
    tell(
        &results,
        &format!(
            "test result: {outcome}. {passed} passed; {} failed; {left_out} left out; finished in {seconds:.2}s",
            failed.len()
        ),
    );
    failed.is_empty()
}

/// The list the linker put together out of every `#[own_test]`.
fn list() -> &'static [OwnTest] {
    extern "C" {
        static __start_own_tests: u8;
        static __stop_own_tests: u8;
    }
    unsafe {
        let first = (&raw const __start_own_tests).cast::<OwnTest>();
        let count = (&raw const __stop_own_tests).cast::<OwnTest>().offset_from(first);
        std::slice::from_raw_parts(first, count as usize)
    }
}

/// The test's name without the part of the program it is in, as Rust's own runner writes it.
fn short_name(test: &OwnTest) -> &'static str {
    test.name.split_once("::").map_or(test.name, |(_, name)| name)
}

/// Sends all further output to `IOS_TESTS_OUTPUT` (or nowhere) and returns the real one, for the results.
fn set_output_aside() -> std::fs::File {
    let path = std::env::var_os("IOS_TESTS_OUTPUT").unwrap_or("/dev/null".into());
    let aside = std::fs::File::create(path).expect("the file for the tests' output can be made");
    unsafe {
        let real = libc::dup(1);
        libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&aside), 1);
        libc::dup2(1, 2);
        std::fs::File::from_raw_fd(real)
    }
}

fn tell(results: &Mutex<std::fs::File>, line: &str) {
    let mut results = results.lock().unwrap_or_else(PoisonError::into_inner);
    // A reader that has gone away is no reason to stop the tests.
    let _ = writeln!(results, "{line}");
}

fn passes(test: &OwnTest) -> bool {
    let thread = std::thread::Builder::new()
        .name(short_name(test).to_string())
        .spawn(test.run);
    thread.is_ok_and(|running| running.join().is_ok())
}
