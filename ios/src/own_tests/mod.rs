//! The iPhone layer's own tests, which the program itself runs: `ios-run own-tests [part of a name] [--ignored]`.
//!
//! Used by every file with something only tests need, and by `ios/src/main.rs`. One build holds the program
//! and its tests. A build without the feature `own_tests` (every phone app) holds no test and no runner.
//!
//! Main parts, in order: the runner, `OwnTest` and `running`.

#[cfg(feature = "own_tests")]
mod runner;
#[cfg(feature = "own_tests")]
pub use runner::run_all;

#[cfg(feature = "own_tests")]
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One test, as `#[own_test]` puts it on the list.
#[cfg(feature = "own_tests")]
pub struct OwnTest {
    pub name: &'static str,
    pub run: fn(),
    pub ignored: bool,
}

/// Whether the tests run now: a game in the same build must not get what only tests need.
#[cfg(feature = "own_tests")]
pub fn running() -> bool {
    RUNNING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the tests run now: never, for this build holds none.
#[cfg(not(feature = "own_tests"))]
pub const fn running() -> bool {
    false
}
