//! `os_activity`: names for pieces of work, which only Apple's logging tools show.
//!
//! There is one activity object here, and entering it changes nothing. What matters is that the
//! work handed over runs, at once and on the same thread, as on an iPhone.
//!
//! `register` and `define_class` are called by `super`. Uses `crate::apple_system::mach` to run
//! blocks, `crate::apple::shared::object` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the object, `register`, and the C entry points.

use std::sync::OnceLock;

use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::call_block;
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 16;

static ACTIVITY: OnceLock<Id> = OnceLock::new();

/// Defines the class and its object, which stands for "none" and "the current one" too.
pub(super) fn define_activity_class(registry: &mut Registry) {
    let class = define_class("OS_os_activity", "NSObject", INSTANCE_SIZE);
    let activity = *ACTIVITY.get_or_init(|| runtime::alloc_instance(class));
    registry.data("_os_activity_none", activity);
    registry.data("_os_activity_current", activity);
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("_os_activity_create", create as usize);
    registry.function("os_activity_apply", apply as usize);
    registry.function("os_activity_apply_f", apply_function as usize);
    registry.function("_os_activity_initiate", initiate as usize);
    registry.function("_os_activity_initiate_f", initiate_function as usize);
    registry.function("os_activity_scope_enter", nothing as usize);
    registry.function("os_activity_scope_leave", nothing as usize);
    registry.function("_os_activity_label_useraction", nothing as usize);
    registry.function("_os_activity_set_breadcrumb", nothing as usize);
    registry.function("os_activity_get_identifier", identifier as usize);
}

extern "C" fn create(_image: usize, _description: usize, _parent: Id, _flags: u32) -> Id {
    ACTIVITY.get().copied().unwrap_or(0)
}

unsafe extern "C" fn apply(_activity: Id, block: usize) {
    call_block(block);
}

unsafe extern "C" fn apply_function(_activity: Id, context: usize, function: extern "C" fn(usize)) {
    function(context);
}

unsafe extern "C" fn initiate(_image: usize, _description: usize, _flags: u32, block: usize) {
    call_block(block);
}

unsafe extern "C" fn initiate_function(
    _image: usize,
    _description: usize,
    _flags: u32,
    context: usize,
    function: extern "C" fn(usize),
) {
    function(context);
}

extern "C" fn nothing() {}

/// 0 means that no activity is going on.
unsafe extern "C" fn identifier(_activity: Id, parent: *mut u64) -> u64 {
    if !parent.is_null() {
        *parent = 0;
    }
    0
}
