//! Workloops, a block run in place, and `os_workgroup`: threads that tell the system they work together.
//!
//! Used by `super::register`. Uses `super::{object_classes, queue_records}`, `super::blocks` and
//! `crate::loader::symbols`.
//!
//! A workloop is a serial queue here. A work group only helps Apple's scheduler, so joining one always
//! works and changes nothing.
//!
//! Main parts, in order: `register`, workloops and blocks, and work groups.

use super::blocks::call_block;
use super::object_classes::{self, ObjectKind};
use super::queue_records::{dispatch_queue_create, initially_inactive};
use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "dispatch_workloop_create": workloop, "dispatch_workloop_create_inactive": inactive_workloop,
        "dispatch_block_perform": perform_block,
        "os_workgroup_parallel_create": new_group, "os_workgroup_create_with_port": new_group,
        "os_workgroup_create_with_workgroup": new_group, "AudioWorkIntervalCreate": new_group,
        "os_workgroup_max_parallel_threads": most_threads, "os_workgroup_join": fine,
        "os_workgroup_interval_start": fine, "os_workgroup_interval_update": fine,
        "os_workgroup_interval_finish": fine, "os_workgroup_leave": fine, "os_workgroup_cancel": fine,
        "os_workgroup_testcancel": fine,
    );
}

extern "C" fn workloop(label: usize) -> usize {
    dispatch_queue_create(label, 0)
}

extern "C" fn inactive_workloop(label: usize) -> usize {
    dispatch_queue_create(label, initially_inactive())
}

/// `dispatch_block_perform`: the flags matter only to a block that is sent somewhere.
unsafe extern "C" fn perform_block(_flags: u64, block: usize) {
    call_block(block);
}

extern "C" fn new_group() -> usize {
    object_classes::new_object(ObjectKind::WorkGroup)
}

extern "C" fn most_threads() -> i32 {
    std::thread::available_parallelism().map_or(1, |count| count.get() as i32)
}

extern "C" fn fine() -> i32 {
    0
}
