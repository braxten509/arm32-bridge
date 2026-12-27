//! Apple's logging calls: `os_log`, activities, signposts, Apple System Log, and `syslog`.
//!
//! `register` is called by `crate::apple_system::register` and `define_log_class` by
//! `crate::apple::register`. Uses `crate::apple_system::io` for Apple's error number.
//!
//! Main parts, in order: the job files (`activities`, `message_format`, `os_log`, `signposts`, `system_log`),
//! `define_log_class`, `register`, and `keeping_errno`, which every logging call goes through.

mod activities;
mod log_messages;
mod message_format;
mod os_log;
mod signposts;
mod system_log;

use crate::loader::symbols::Registry;
pub(crate) use message_format::{RecordedArgument, RecordedComponent};
pub(crate) use os_log::{launch_epoch, snapshot_entries, StoredLogEntry};

/// Defines the log class and `_os_log_default`; `NSObject` must exist already.
pub fn define_log_class(registry: &mut Registry) {
    os_log::define_log_class(registry);
    activities::define_activity_class(registry);
}

pub(super) fn register(registry: &mut Registry) {
    os_log::register(registry);
    activities::register(registry);
    signposts::register(registry);
    system_log::register(registry);
    log_messages::register(registry);
}

/// Runs a logging call with Apple's error number, and leaves that number as it was: a game
/// may log first and look at `errno` afterwards.
fn keeping_errno(work: impl FnOnce(i32)) {
    let saved = unsafe { *super::io::error_location() };
    work(saved);
    super::io::set_apple_errno(saved);
}
