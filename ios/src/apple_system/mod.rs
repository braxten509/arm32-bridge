//! Apple's low-level C system layer (`libSystem`) for 64-bit and 32-bit iPhone games.
//!
//! Used by `crate::loader::run` during startup registration, `crate::apple_objects`,
//! `crate::fw`, and `crate::iphone_32bit`. Uses `crate::loader::symbols::Registry` and host `libc`.
//!
//! Main parts, in order: public submodules for each system area, `register` to bind all
//! exported symbols, `host_errno` for host error access, and raw `host` C declarations.

pub mod command_options;
pub mod darwin_notices;
pub mod extra;
pub mod file_calls;
pub mod file_control;
pub mod file_systems;
pub mod foreign_calls;
mod foreign_closures;
mod free_runs;
pub mod groups;
pub mod heap;
pub mod io;
#[cfg(target_os = "android")]
pub(crate) mod java_bytes;
pub mod kernel_queue;
pub(crate) mod key_engine;
pub mod libc;
pub mod logging;
pub mod mach;
pub mod memory_advice;
pub(crate) mod memory_maps;
pub mod near;
pub mod net;
pub mod notifications;
pub mod phone_models;
pub mod priority;
pub mod processes;
pub mod program_arguments;
pub(crate) mod secret_bytes;
pub mod secure_channel;
mod signal_calls;
pub mod signal_sets;
pub mod signals;
pub mod source_monitors;
pub mod sources;
pub mod suspend;
pub mod system_information;
pub mod threads;
pub mod timers;
pub mod user_accounts;

use crate::loader::symbols::Registry;

pub fn register(registry: &mut Registry) {
    libc::register(registry);
    heap::register(registry);
    io::register(registry);
    kernel_queue::register(registry);
    system_information::register(registry);
    file_systems::register(registry);
    threads::register(registry);
    mach::register(registry);
    extra::register(registry);
    libc::register_other_names(registry);
    net::register(registry);
    timers::register(registry);
    groups::register(registry);
    logging::register(registry);
    notifications::register(registry);
    memory_advice::register(registry);
    priority::register(registry);
    signals::register(registry);
    signal_calls::register(registry);
    signal_sets::register(registry);
    processes::register(registry);
    command_options::register(registry);
    file_calls::register(registry);
    foreign_calls::register(registry);
    program_arguments::register(registry);
    user_accounts::register(registry);
}

/// The system's own error number for this thread (named differently on Android).
pub fn host_errno() -> *mut i32 {
    #[cfg(target_os = "android")]
    unsafe {
        ::libc::__errno()
    }
    #[cfg(not(target_os = "android"))]
    unsafe {
        ::libc::__errno_location()
    }
}

pub(crate) fn set_host_errno(linux: i32) {
    unsafe { *host_errno() = linux };
}

/// System functions the libc crate doesn't declare on every system.
pub mod host {
    extern "C" {
        pub fn pthread_attr_setschedparam(attr: *mut ::libc::pthread_attr_t, param: *const ::libc::sched_param) -> i32;
        pub fn pthread_attr_getschedparam(attr: *const ::libc::pthread_attr_t, param: *mut ::libc::sched_param) -> i32;
        pub fn pthread_attr_getschedpolicy(attr: *const ::libc::pthread_attr_t, policy: *mut i32) -> i32;
    }
}
