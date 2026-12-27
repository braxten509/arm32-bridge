//! Extended Mach port operations: attributes, make-send counts, right extraction, and guards.
//!
//! Used by `super::register`. Uses `super::ports` for the shared port table and `super::kernel`
//! for `KERN_SUCCESS`, and registers `mach_port_get_attributes`, `mach_port_set_mscount`,
//! `mach_port_extract_right`, `mach_port_guard`, and `mach_port_unguard`.
//!
//! Main parts, in order: Mach constants and status structs, `register`, and the five C entry points.

use super::kernel::KERN_SUCCESS;
use super::ports::{
    port_hub, MACH_MESSAGE_TYPE_COPY_SEND, MACH_MESSAGE_TYPE_MAKE_SEND, MACH_MESSAGE_TYPE_MAKE_SEND_ONCE,
    MACH_MESSAGE_TYPE_MOVE_RECEIVE, MACH_MESSAGE_TYPE_MOVE_SEND, MACH_MESSAGE_TYPE_MOVE_SEND_ONCE, MACH_PORT_DEAD,
    MACH_PORT_NULL, MACH_PORT_QLIMIT_DEFAULT, MACH_PORT_RIGHT_DEAD_NAME, MACH_PORT_RIGHT_PORT_SET,
    MACH_PORT_RIGHT_RECEIVE, MACH_PORT_RIGHT_SEND, MACH_PORT_RIGHT_SEND_ONCE, PORT_NAME_BASE,
};
use crate::loader::symbols::Registry;

const MACH_PORT_TYPE_SEND: u32 = 1 << 16;
const MACH_PORT_TYPE_RECEIVE: u32 = 1 << 17;
const MACH_PORT_TYPE_SEND_ONCE: u32 = 1 << 18;
const MACH_PORT_TYPE_PORT_SET: u32 = 1 << 19;
const MACH_PORT_TYPE_DEAD_NAME: u32 = 1 << 20;

const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_FAILURE: i32 = 5;
const KERN_INVALID_NAME: i32 = 15;
const KERN_INVALID_RIGHT: i32 = 17;
const KERN_INVALID_VALUE: i32 = 18;

const MACH_PORT_LIMITS_INFO: i32 = 1;
const MACH_PORT_RECEIVE_STATUS: i32 = 2;
const MACH_PORT_DNREQUESTS_SIZE: i32 = 3;
const MACH_PORT_IMPORTANCE_RECEIVER: i32 = 5;
const MACH_PORT_DENAP_RECEIVER: i32 = 6;
const MACH_PORT_INFO_EXT: i32 = 7;

const MACH_PORT_LIMITS_INFO_COUNT: u32 = 1;
const MACH_PORT_RECEIVE_STATUS_COUNT: u32 = 10;
const MACH_PORT_DNREQUESTS_SIZE_COUNT: u32 = 1;
const MACH_PORT_INFO_EXT_COUNT: u32 = 17;

/// `MACH_NOTIFY_PORT_DESTROYED` and `MACH_NOTIFY_NO_SENDERS`.
const MACH_NOTIFY_PORT_DESTROYED: i32 = 69;
const MACH_NOTIFY_NO_SENDERS: i32 = 70;

/// Registers the extended Mach port C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("mach_port_get_refs", mach_port_get_references as usize);
    registry.function("mach_port_type", mach_port_type as usize);
    registry.function("mach_port_get_attributes", mach_port_get_attributes as usize);
    registry.function("mach_port_set_mscount", mach_port_set_mscount as usize);
    registry.function("mach_port_extract_right", mach_port_extract_right as usize);
    registry.function("mach_port_guard", mach_port_guard as usize);
    registry.function("mach_port_unguard", mach_port_unguard as usize);
}

extern "C" fn mach_port_get_attributes(
    _task: u32,
    name: u32,
    flavor: i32,
    info_out: *mut u32,
    count_in_out: *mut u32,
) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    if info_out.is_null() || count_in_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let hub = port_hub();
    let table = hub.lock();
    let Some(record) = table.entries.get(&name) else {
        return KERN_INVALID_NAME;
    };
    if !record.receive || !record.alive {
        return KERN_INVALID_RIGHT;
    }
    let available = unsafe { *count_in_out };
    let queue_limit = if record.queue_limit == 0 {
        MACH_PORT_QLIMIT_DEFAULT
    } else {
        record.queue_limit
    };
    match flavor {
        MACH_PORT_LIMITS_INFO => {
            if available < MACH_PORT_LIMITS_INFO_COUNT {
                return KERN_FAILURE;
            }
            unsafe {
                *info_out = queue_limit;
                *count_in_out = MACH_PORT_LIMITS_INFO_COUNT;
            }
            KERN_SUCCESS
        }
        MACH_PORT_RECEIVE_STATUS => {
            if available < MACH_PORT_RECEIVE_STATUS_COUNT {
                return KERN_FAILURE;
            }
            let set_count = table
                .entries
                .values()
                .filter(|other| other.port_set && other.members.contains(&name))
                .count() as u32;
            let status_words = build_receive_status_words(record, set_count, queue_limit);
            unsafe {
                std::ptr::copy_nonoverlapping(status_words.as_ptr(), info_out, status_words.len());
                *count_in_out = MACH_PORT_RECEIVE_STATUS_COUNT;
            }
            KERN_SUCCESS
        }
        MACH_PORT_DNREQUESTS_SIZE | MACH_PORT_IMPORTANCE_RECEIVER | MACH_PORT_DENAP_RECEIVER => {
            if available < MACH_PORT_DNREQUESTS_SIZE_COUNT {
                return KERN_FAILURE;
            }
            unsafe {
                *info_out = 0;
                *count_in_out = MACH_PORT_DNREQUESTS_SIZE_COUNT;
            }
            KERN_SUCCESS
        }
        MACH_PORT_INFO_EXT => {
            if available < MACH_PORT_INFO_EXT_COUNT {
                return KERN_FAILURE;
            }
            let set_count = table
                .entries
                .values()
                .filter(|other| other.port_set && other.members.contains(&name))
                .count() as u32;
            let status_words = build_receive_status_words(record, set_count, queue_limit);
            unsafe {
                std::ptr::write_bytes(info_out, 0, MACH_PORT_INFO_EXT_COUNT as usize);
                std::ptr::copy_nonoverlapping(status_words.as_ptr(), info_out, status_words.len());
                *count_in_out = MACH_PORT_INFO_EXT_COUNT;
            }
            KERN_SUCCESS
        }
        _ => KERN_INVALID_ARGUMENT,
    }
}

extern "C" fn mach_port_set_mscount(_task: u32, name: u32, make_send_count: u32) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&name) else {
        return KERN_INVALID_NAME;
    };
    if !record.receive || !record.alive {
        return KERN_INVALID_RIGHT;
    }
    record.make_send_count = make_send_count;
    KERN_SUCCESS
}

extern "C" fn mach_port_extract_right(
    _task: u32,
    name: u32,
    disposition: u32,
    extracted_out: *mut u32,
    extracted_type_out: *mut u32,
) -> i32 {
    if extracted_out.is_null() || extracted_type_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&name) else {
        if name < PORT_NAME_BASE && matches!(disposition, MACH_MESSAGE_TYPE_COPY_SEND | MACH_MESSAGE_TYPE_MOVE_SEND) {
            unsafe {
                *extracted_out = name;
                *extracted_type_out = MACH_MESSAGE_TYPE_MOVE_SEND;
            }
            return KERN_SUCCESS;
        }
        return KERN_INVALID_NAME;
    };
    let result_type = match disposition {
        MACH_MESSAGE_TYPE_MAKE_SEND => {
            if !record.receive || !record.alive {
                return KERN_INVALID_RIGHT;
            }
            record.send_references = record.send_references.saturating_add(1);
            record.make_send_count = record.make_send_count.saturating_add(1);
            MACH_MESSAGE_TYPE_MOVE_SEND
        }
        MACH_MESSAGE_TYPE_COPY_SEND => {
            if record.send_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            record.send_references = record.send_references.saturating_add(1);
            MACH_MESSAGE_TYPE_MOVE_SEND
        }
        MACH_MESSAGE_TYPE_MOVE_SEND => {
            if record.send_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            MACH_MESSAGE_TYPE_MOVE_SEND
        }
        MACH_MESSAGE_TYPE_MAKE_SEND_ONCE => {
            if !record.receive || !record.alive {
                return KERN_INVALID_RIGHT;
            }
            record.send_once_references = record.send_once_references.saturating_add(1);
            MACH_MESSAGE_TYPE_MOVE_SEND_ONCE
        }
        MACH_MESSAGE_TYPE_MOVE_SEND_ONCE => {
            if record.send_once_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            MACH_MESSAGE_TYPE_MOVE_SEND_ONCE
        }
        MACH_MESSAGE_TYPE_MOVE_RECEIVE => {
            if !record.receive || !record.alive {
                return KERN_INVALID_RIGHT;
            }
            MACH_MESSAGE_TYPE_MOVE_RECEIVE
        }
        _ => return KERN_INVALID_VALUE,
    };
    unsafe {
        *extracted_out = name;
        *extracted_type_out = result_type;
    }
    KERN_SUCCESS
}

extern "C" fn mach_port_guard(_task: u32, name: u32, guard: u64, strict: i32) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&name) else {
        return KERN_INVALID_NAME;
    };
    if !record.receive || !record.alive {
        return KERN_INVALID_RIGHT;
    }
    if record.guard.is_some() {
        return KERN_INVALID_ARGUMENT;
    }
    record.guard = Some((guard, strict != 0));
    KERN_SUCCESS
}

extern "C" fn mach_port_unguard(_task: u32, name: u32, guard: u64) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&name) else {
        return KERN_INVALID_NAME;
    };
    if !record.receive || !record.alive {
        return KERN_INVALID_RIGHT;
    }
    if let Err(error) = super::ports::verify_port_guard(name, record.guard, Some(guard), true, "mach_port_unguard") {
        return error;
    }
    record.guard = None;
    KERN_SUCCESS
}

fn build_receive_status_words(record: &super::ports::PortRecord, set_count: u32, queue_limit: u32) -> [u32; 10] {
    [
        set_count,
        0,
        record.make_send_count,
        queue_limit,
        record.queue.len() as u32,
        record.send_once_references,
        u32::from(record.send_references > 0),
        u32::from(record.notifications.contains_key(&MACH_NOTIFY_PORT_DESTROYED)),
        u32::from(record.notifications.contains_key(&MACH_NOTIFY_NO_SENDERS)),
        0,
    ]
}

extern "C" fn mach_port_get_references(_task: u32, name: u32, right: u32, references_out: *mut u32) -> i32 {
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

extern "C" fn mach_port_type(_task: u32, name: u32, type_out: *mut u32) -> i32 {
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
