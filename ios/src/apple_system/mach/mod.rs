//! Apple Mach kernel calls, Apple Blocks, Grand Central Dispatch, and dynamic loading.
//!
//! Used by `crate::apple_system` (registration, `groups`, `timers`, `sources`), `heap`,
//! `apple_objects`, and the framework stand-ins. Uses `crate::loader::symbols`,
//! `crate::apple_system::{io, near, sources}`, `crate::apple_objects`, and `crate::apple`.
//!
//! Main parts, in order: job submodules (blocks, dynamic loading, loaded images, errors, host,
//! kernel, memory regions, then the dispatch queues, blocks, data, channels and objects),
//! re-exports, test support modules, and `register`.

mod blocks;
mod channel_transfers;
mod channels;
mod data_objects;
mod dispatch;
mod dispatch_blocks;
mod dynamic_loader;
mod errors;
mod host;
mod kernel;
mod loaded_images;
mod memory_regions;
pub(crate) mod object_classes;
pub(crate) mod object_contexts;
mod queue_context;
mod queue_functions;
mod queue_records;
mod queues;
mod sync_turns;

#[cfg(test)]
pub(crate) mod test_blocks;

#[cfg(test)]
mod mach_tests;

use crate::loader::symbols::Registry;

pub(crate) use blocks::BLOCK_HAS_COPY_DISPOSE;
pub use blocks::{block_copy, block_release, call_block, BlockHeader, MALLOC_BLOCK_CLASS};
pub(crate) use channels::{resume_channel, suspend_channel};
pub(crate) use data_objects::nsdata_contents as dispatch_data_contents;
pub(crate) use dispatch::TIMED_OUT;
pub(crate) use dynamic_loader::find_symbol;
pub(crate) use host::MachTimespec;
pub(crate) use kernel::{deadline_nanos, now_nanos, wall_nanos, wall_time};
pub(crate) use object_classes::ObjectKind;
pub(crate) use queue_functions::{closure_block, function_block, object_function_block};
pub(crate) use queue_records::{
    activate as activate_queue, dispatch_get_global_queue, resume as resume_game_queue, suspend as suspend_game_queue,
};
pub(crate) use queues::{dispatch_async, send_copied};

#[cfg(test)]
pub(crate) use dispatch::Workers;
#[cfg(test)]
pub(crate) use kernel::vm_allocate;
pub(crate) use kernel::APPLE_PAGE_SIZE;
#[cfg(test)]
pub(crate) use queue_records::dispatch_queue_create;
#[cfg(test)]
pub(crate) use queues::{resume_queue, suspend_queue};

/// Registers all Mach kernel, block runtime, Grand Central Dispatch, and dynamic-loader stand-ins.
pub fn register(registry: &mut Registry) {
    kernel::register(registry);
    blocks::register(registry);
    // The dispatch classes come first: the queues made below are instances of them.
    object_classes::register(registry);
    queue_records::register(registry);
    queues::register(registry);
    queue_context::register(registry);
    queue_functions::register(registry);
    object_contexts::register(registry);
    dispatch::register(registry);
    dispatch_blocks::register(registry);
    data_objects::register(registry);
    channels::register(registry);
    dynamic_loader::register(registry);
    loaded_images::register(registry);
    errors::register(registry);
    host::register(registry);
    memory_regions::register(registry);
}
