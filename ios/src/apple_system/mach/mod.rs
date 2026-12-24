//! Apple Mach kernel calls, Apple Blocks, Grand Central Dispatch, and dynamic loading.
//!
//! Used by `crate::apple_system::register`, `groups`, `timers`, `heap`, `apple_objects`, and
//! `fw/` framework stand-ins. Uses `crate::loader::symbols`, `crate::apple_system::{io, near,
//! timers}`, `crate::apple_objects`, and `crate::fw::{counted, paths, runloop}`.
//!
//! Main parts, in order: job submodules (`blocks`, `dispatch`, `dynamic_loader`, `kernel`,
//! `loaded_images`, `queues`, `errors`, `host`, `memory_regions`), public and crate-internal re-exports, test support modules, and `register`.

mod blocks;
mod dispatch;
mod dynamic_loader;
mod errors;
mod host;
mod kernel;
mod loaded_images;
mod memory_regions;
mod queues;

#[cfg(test)]
pub(crate) mod test_blocks;

#[cfg(test)]
mod mach_tests;

use crate::loader::symbols::Registry;

pub(crate) use blocks::BLOCK_HAS_COPY_DISPOSE;
pub use blocks::{block_copy, block_release, call_block, BlockHeader, MALLOC_BLOCK_CLASS};
pub(crate) use dispatch::TIMED_OUT;
pub(crate) use dynamic_loader::find_symbol;
pub(crate) use host::MachTimespec;
pub(crate) use kernel::{deadline_nanos, now_nanos, wall_nanos, wall_time};
pub(crate) use queues::{dispatch_async, dispatch_get_global_queue, resume_queue, send_copied, suspend_queue};

#[cfg(test)]
pub(crate) use dispatch::Workers;
#[cfg(test)]
pub(crate) use kernel::vm_allocate;
#[cfg(test)]
pub(crate) use queues::dispatch_queue_create;

/// Registers all Mach kernel, block runtime, dispatch queue, and dynamic-loader stand-ins.
pub fn register(registry: &mut Registry) {
    kernel::register(registry);
    blocks::register(registry);
    queues::register(registry);
    dispatch::register(registry);
    dynamic_loader::register(registry);
    loaded_images::register(registry);
    errors::register(registry);
    host::register(registry);
    memory_regions::register(registry);
}
