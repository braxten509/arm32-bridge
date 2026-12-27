//! What a program asks about one Mach port name: its reference counts and which rights it holds.
//!
//! Used by `super` (`ports`), which registers these calls. Uses the port table and names of `super` and
//! `super::super::kernel`'s success code.
//!
//! Main parts, in order: the right-type bits, `mach_port_get_refs`, then `mach_port_type`.

use super::{
    port_hub, KERN_INVALID_ARGUMENT, KERN_INVALID_NAME, KERN_INVALID_VALUE, MACH_PORT_DEAD, MACH_PORT_NULL,
    MACH_PORT_RIGHT_DEAD_NAME, MACH_PORT_RIGHT_PORT_SET, MACH_PORT_RIGHT_RECEIVE, MACH_PORT_RIGHT_SEND,
    MACH_PORT_RIGHT_SEND_ONCE,
};
use crate::apple_system::mach::kernel::KERN_SUCCESS;

const MACH_PORT_TYPE_SEND: u32 = 1 << 16;
const MACH_PORT_TYPE_RECEIVE: u32 = 1 << 17;
const MACH_PORT_TYPE_SEND_ONCE: u32 = 1 << 18;
const MACH_PORT_TYPE_PORT_SET: u32 = 1 << 19;
const MACH_PORT_TYPE_DEAD_NAME: u32 = 1 << 20;

pub(super) extern "C" fn mach_port_get_references(_task: u32, name: u32, right: u32, references_out: *mut u32) -> i32 {
    if references_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let hub = port_hub();
    let table = hub.lock();
    let count = if let Some(record) = table.entries.get(&name) {
        match right {
            MACH_PORT_RIGHT_SEND => record.send_references,
            MACH_PORT_RIGHT_RECEIVE => u32::from(record.receive),
            MACH_PORT_RIGHT_SEND_ONCE => record.send_once_references,
            MACH_PORT_RIGHT_PORT_SET => u32::from(record.port_set),
            MACH_PORT_RIGHT_DEAD_NAME => record.dead_references,
            _ => return KERN_INVALID_VALUE,
        }
    } else if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    } else if right == MACH_PORT_RIGHT_SEND {
        1
    } else {
        0
    };
    unsafe { *references_out = count };
    KERN_SUCCESS
}

pub(super) extern "C" fn mach_port_type(_task: u32, name: u32, type_out: *mut u32) -> i32 {
    if type_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    if name == MACH_PORT_NULL {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let table = hub.lock();
    let mut mask = 0u32;
    if let Some(record) = table.entries.get(&name) {
        if record.send_references > 0 {
            mask |= MACH_PORT_TYPE_SEND;
        }
        if record.receive {
            mask |= MACH_PORT_TYPE_RECEIVE;
        }
        if record.send_once_references > 0 {
            mask |= MACH_PORT_TYPE_SEND_ONCE;
        }
        if record.port_set {
            mask |= MACH_PORT_TYPE_PORT_SET;
        }
        if record.dead_references > 0 {
            mask |= MACH_PORT_TYPE_DEAD_NAME;
        }
    } else if name == MACH_PORT_DEAD {
        mask = MACH_PORT_TYPE_DEAD_NAME;
    } else {
        mask = MACH_PORT_TYPE_SEND;
    }
    unsafe { *type_out = mask };
    KERN_SUCCESS
}
