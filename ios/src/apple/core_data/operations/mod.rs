//! Apple `NSOperation`, `NSBlockOperation`, and `NSOperationQueue` stand-ins.
//!
//! Used by `crate::apple::register`, `super::foundation::notifications` (for queued block observers),
//! `crate::apple::media::web::session_delivery`, and games scheduling concurrent or main-thread work.
//!
//! Uses `crate::apple::shared::{counted, object, stubs}`, `super::{collections, run_loop, string}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: submodule declarations (`operation`, `queue`, and tests), shared timing
//! and layout constants, and `register`.

mod invocation_operation;
mod operation;
pub mod queue;

#[cfg(feature = "own_tests")]
mod operations_tests;

use std::time::Duration;

use crate::loader::symbols::Registry;

pub use queue::without_current_queue;

/// `NSOperationQueueDefaultMaxConcurrentOperationCount`.
pub(super) const NO_LIMIT: isize = -1;
pub(super) const POLL: Duration = Duration::from_millis(20);
pub(super) const INSTANCE_SIZE: usize = 16;
pub(super) const STATE_OFFSET: usize = 8;

/// Registers `NSOperation`, `NSBlockOperation`, `NSInvocationOperation`, and `NSOperationQueue`.
pub fn register(_registry: &mut Registry) {
    operation::register();
    invocation_operation::register();
    queue::register();
}
