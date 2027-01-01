//! Apple Mach kernel calls, Apple Blocks, Grand Central Dispatch, and dynamic loading.
//!
//! Used by `crate::apple_system` (registration, `groups`, `timers`, `sources`, `suspend`),
//! `crate::loader::crash`, `heap`, `apple_objects`, and the framework stand-ins. Uses
//! `crate::loader::symbols`, `crate::apple_system::{io, near, sources, suspend}`, and
//! `crate::apple`.
//!
//! Main parts, in order: job submodules (blocks, dynamic loading, loaded images, errors,
//! exceptions, host, internal threads, kernel, memory mapping and regions, ports, thread state, then dispatch
//! queues, blocks, data, channels and objects), re-exports, test support modules, and `register`.

pub mod blocks;
mod channel_transfers;
mod channels;
pub mod data_objects;
mod dispatch;
mod dispatch_blocks;
mod dynamic_loader;
mod errors;
mod exception_delivery;
mod exception_messages;
mod exception_server;
mod exceptions;
pub mod host;
mod internal_threads;
pub mod kernel;
mod legacy_loader;
mod loaded_images;
mod loader_facts;
mod macho_slices;
mod memory_mapping;
mod memory_regions;
mod messages;
pub mod object_classes;
pub(crate) mod object_contexts;
mod port_attributes;
mod ports;
pub mod queue_context;
pub mod queue_functions;
pub mod queue_records;
pub mod queues;
pub(crate) mod register_state;
mod remaining_calls;
mod sync_turns;
mod thread_state;
mod user_contexts;
mod work_groups;

#[cfg(feature = "own_tests")]
pub mod test_blocks;

#[cfg(feature = "own_tests")]
mod mach_tests;

use crate::loader::symbols::Registry;

pub use blocks::BLOCK_HAS_COPY_DISPOSE;
pub use blocks::{
    block_copy, block_drop, block_is_deallocating, block_is_heap, block_release, block_retain, block_retain_count,
    block_retain_weakly, call_block, global_block_class, stack_block_class, BlockHeader, GLOBAL_BLOCK_CLASS,
    MALLOC_BLOCK_CLASS, STACK_BLOCK_CLASS,
};
pub(crate) use channels::{resume_channel, suspend_channel};
pub use data_objects::nsdata_contents as dispatch_data_contents;
pub(crate) use dispatch::TIMED_OUT;
pub use dynamic_loader::find_symbol;
pub(crate) use dynamic_loader::image_of_handle;
pub(crate) use exception_delivery::{get_faulting_thread_state, set_faulting_thread_state, try_handle_mach_exception};
pub use host::{host_clock, host_nanoseconds, MachTimespec};
pub use kernel::{deadline_nanos, now_nanos, wall_nanos, wall_time};
pub use messages::{port_has_messages, send_port_message, try_receive_port_message, unwatch_port, watch_port};
pub(crate) use object_classes::ObjectKind;
pub use ports::allocate_send_port;
pub use queue_context::is_in_turn_of;
pub use queue_functions::{closure_block, function_block, object_function_block, HEAP_BLOCK_FLAGS};
pub use queue_records::{
    activate as activate_queue, dispatch_get_global_queue, resume as resume_game_queue, suspend as suspend_game_queue,
};
pub use queues::{dispatch_async, send_copied};

#[cfg(feature = "own_tests")]
pub(crate) use dispatch::Workers;
#[cfg(feature = "own_tests")]
pub(crate) use kernel::vm_allocate;
pub(crate) use kernel::APPLE_PAGE_SIZE;
pub use queue_records::dispatch_queue_create;
#[cfg(feature = "own_tests")]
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
    legacy_loader::register(registry);
    macho_slices::register(registry);
    remaining_calls::register(registry);
    user_contexts::register(registry);
    work_groups::register(registry);
    errors::register(registry);
    ports::register(registry);
    port_attributes::register(registry);
    messages::register(registry);
    exceptions::register(registry);
    exception_messages::register(registry);
    exception_server::register(registry);
    thread_state::register(registry);
    host::register(registry);
    memory_regions::register(registry);
    memory_mapping::register(registry);
}
