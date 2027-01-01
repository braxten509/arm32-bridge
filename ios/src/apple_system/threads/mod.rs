//! Apple threads, locks, per-thread data, semaphores, deferred cancellation, atomics, jumps.
//!
//! Used by `crate::apple_system::{io, mod, net}`, `crate::loader::run`, `crate::apple::core_data::run_loop`,
//! and `threads_tests`. Uses `crate::apple_system::{host, host_errno, suspend}`,
//! `crate::apple::graphics::pictures`, and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: job submodules (`address_waits`, `atomics_and_jumps`, `call_stack`, `cancellation`, `lifecycle`,
//! `locks`, and the files for each newer family), public re-exports for cancellation points and thread tracking, tests, and `register`.

mod address_waits;
mod atomics_and_jumps;
mod attributes;
mod call_stack;
mod cancellation;
pub mod lasting;
pub mod lifecycle;
mod locks;
mod named_semaphores;
mod names;
mod once;
mod plain_atomics;
mod reader_writer_locks;
mod scheduling;
mod settings;
mod specific_data;
pub(crate) mod storage_table;
mod unfair_lock;

#[cfg(feature = "own_tests")]
mod threads_tests;

use crate::loader::symbols::Registry;

pub(crate) use cancellation::leave_this_thread;
pub use cancellation::{blocking, cancel_point, cancel_waiting, ios_fsync, ios_read, ios_write, waiting};
pub(crate) use lifecycle::main_stack;
pub use lifecycle::note_this_thread;

/// Registers all Apple thread, lock, cancellation, atomic, jump, and signal stand-ins.
pub fn register(registry: &mut Registry) {
    locks::register(registry);
    lifecycle::register(registry);
    cancellation::register(registry);
    atomics_and_jumps::register(registry);
    call_stack::register(registry);
    plain_atomics::register(registry);
    settings::register(registry);
    attributes::register(registry);
    named_semaphores::register(registry);
    names::register(registry);
    once::register(registry);
    reader_writer_locks::register(registry);
    scheduling::register(registry);
    specific_data::register(registry);
    unfair_lock::register(registry);
    address_waits::register(registry);
}
