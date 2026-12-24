//! Mach task and thread exception port tables (`task_*_exception_ports`, `thread_*_exception_ports`).
//!
//! Used by `super::register` and `super::exception_delivery` (lock-free signal-context lookup).
//! Uses `super::{exception_delivery, exception_messages, kernel, ports, register_state}`,
//! `crate::apple_system::suspend`, and `crate::loader::symbols`.
//!
//! Port tables are stored in fixed atomic arrays so `try_handle_mach_exception` can inspect
//! thread and task exception ports directly inside a signal handler without locking.
//!
//! Main parts, in order: Mach exception constants, atomic table types, `register` and lock-free
//! lookup, `task_*`/`thread_*` C entry points, and private table helpers.

use super::exception_delivery::ensure_relay_started;
use super::exception_messages::{EXCEPTION_DEFAULT, EXCEPTION_STATE, EXCEPTION_STATE_IDENTITY, MACH_EXCEPTION_CODES};
use super::kernel::KERN_SUCCESS;
use super::ports::MACH_PORT_NULL;
use super::register_state::THREAD_STATE_NONE;
use crate::apple_system::suspend;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;

const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_RESOURCE_SHORTAGE: i32 = 6;
const EXC_TYPES_COUNT: usize = 14;
const EXC_MASK_ALL: u32 = 0x3FFE;
const THREAD_TABLE_SLOTS: usize = 64;

struct AtomicExceptionEntry {
    port: AtomicU32,
    behavior: AtomicI32,
    flavor: AtomicI32,
}

/// Snapshot of one registered Mach exception handler port, behavior, and state flavor.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ExceptionEntry {
    pub port: u32,
    pub behavior: i32,
    pub flavor: i32,
}

struct ThreadExceptionSlot {
    thread_id: AtomicU32,
    entries: [AtomicExceptionEntry; EXC_TYPES_COUNT],
}

static PORT_LOCK: Mutex<()> = Mutex::new(());

static TASK_PORTS: [AtomicExceptionEntry; EXC_TYPES_COUNT] = [const {
    AtomicExceptionEntry {
        port: AtomicU32::new(MACH_PORT_NULL),
        behavior: AtomicI32::new(EXCEPTION_DEFAULT),
        flavor: AtomicI32::new(THREAD_STATE_NONE),
    }
}; EXC_TYPES_COUNT];

/// What a thread with no ports of its own reports.
static NO_PORTS: [AtomicExceptionEntry; EXC_TYPES_COUNT] = [const {
    AtomicExceptionEntry {
        port: AtomicU32::new(MACH_PORT_NULL),
        behavior: AtomicI32::new(EXCEPTION_DEFAULT),
        flavor: AtomicI32::new(THREAD_STATE_NONE),
    }
}; EXC_TYPES_COUNT];

static THREAD_PORTS: [ThreadExceptionSlot; THREAD_TABLE_SLOTS] = [const {
    ThreadExceptionSlot {
        thread_id: AtomicU32::new(0),
        entries: [const {
            AtomicExceptionEntry {
                port: AtomicU32::new(MACH_PORT_NULL),
                behavior: AtomicI32::new(EXCEPTION_DEFAULT),
                flavor: AtomicI32::new(THREAD_STATE_NONE),
            }
        }; EXC_TYPES_COUNT],
    }
}; THREAD_TABLE_SLOTS];

/// Registers task and thread Mach exception port functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("task_set_exception_ports", task_set_exception_ports as usize);
    registry.function("task_get_exception_ports", task_get_exception_ports as usize);
    registry.function("task_swap_exception_ports", task_swap_exception_ports as usize);
    registry.function("thread_set_exception_ports", thread_set_exception_ports as usize);
    registry.function("thread_get_exception_ports", thread_get_exception_ports as usize);
    registry.function("thread_swap_exception_ports", thread_swap_exception_ports as usize);
}

/// Lock-free lookup of the active exception port for `thread_id`, falling back to task ports.
pub(super) fn lookup_exception_port_lockfree(thread_id: u32, exception_type: i32) -> Option<ExceptionEntry> {
    let index = usize::try_from(exception_type).ok()?;
    if index == 0 || index >= EXC_TYPES_COUNT {
        return None;
    }
    for slot in &THREAD_PORTS {
        if slot.thread_id.load(Ordering::Acquire) == thread_id {
            let entry = &slot.entries[index];
            let port = entry.port.load(Ordering::Acquire);
            if port != MACH_PORT_NULL {
                return Some(ExceptionEntry {
                    port,
                    behavior: entry.behavior.load(Ordering::Relaxed),
                    flavor: entry.flavor.load(Ordering::Relaxed),
                });
            }
            break;
        }
    }
    let entry = &TASK_PORTS[index];
    let port = entry.port.load(Ordering::Acquire);
    (port != MACH_PORT_NULL).then(|| ExceptionEntry {
        port,
        behavior: entry.behavior.load(Ordering::Relaxed),
        flavor: entry.flavor.load(Ordering::Relaxed),
    })
}

extern "C" fn task_set_exception_ports(
    _task: u32,
    exception_mask: u32,
    new_port: u32,
    behavior: i32,
    new_flavor: i32,
) -> i32 {
    if !validate_exception_settings(exception_mask, new_port, behavior) {
        return KERN_INVALID_ARGUMENT;
    }
    let _guard = PORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if new_port != MACH_PORT_NULL {
        ensure_relay_started();
    }
    write_exception_entries(&TASK_PORTS, exception_mask, new_port, behavior, new_flavor);
    KERN_SUCCESS
}

extern "C" fn task_get_exception_ports(
    _task: u32,
    exception_mask: u32,
    masks_out: *mut u32,
    masks_count: *mut u32,
    old_handlers: *mut u32,
    old_behaviors: *mut i32,
    old_flavors: *mut i32,
) -> i32 {
    if exception_mask & !EXC_MASK_ALL != 0 || masks_count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let _guard = PORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    collect_exception_entries(
        &TASK_PORTS,
        exception_mask,
        masks_out,
        masks_count,
        old_handlers,
        old_behaviors,
        old_flavors,
    );
    KERN_SUCCESS
}

#[allow(clippy::too_many_arguments)]
extern "C" fn task_swap_exception_ports(
    _task: u32,
    exception_mask: u32,
    new_port: u32,
    behavior: i32,
    new_flavor: i32,
    masks_out: *mut u32,
    masks_count: *mut u32,
    old_handlers: *mut u32,
    old_behaviors: *mut i32,
    old_flavors: *mut i32,
) -> i32 {
    if !validate_exception_settings(exception_mask, new_port, behavior) || masks_count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let _guard = PORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    collect_exception_entries(
        &TASK_PORTS,
        exception_mask,
        masks_out,
        masks_count,
        old_handlers,
        old_behaviors,
        old_flavors,
    );
    if new_port != MACH_PORT_NULL {
        ensure_relay_started();
    }
    write_exception_entries(&TASK_PORTS, exception_mask, new_port, behavior, new_flavor);
    KERN_SUCCESS
}

extern "C" fn thread_set_exception_ports(
    thread_port: u32,
    exception_mask: u32,
    new_port: u32,
    behavior: i32,
    new_flavor: i32,
) -> i32 {
    if thread_port == MACH_PORT_NULL || !validate_exception_settings(exception_mask, new_port, behavior) {
        return KERN_INVALID_ARGUMENT;
    }
    let _guard = PORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if new_port != MACH_PORT_NULL {
        ensure_relay_started();
    }
    let Some(slot) = find_or_allocate_thread_slot(thread_port, new_port != MACH_PORT_NULL) else {
        return if new_port == MACH_PORT_NULL {
            KERN_SUCCESS
        } else {
            KERN_RESOURCE_SHORTAGE
        };
    };
    write_exception_entries(&slot.entries, exception_mask, new_port, behavior, new_flavor);
    release_thread_slot_if_empty(slot);
    KERN_SUCCESS
}

extern "C" fn thread_get_exception_ports(
    thread_port: u32,
    exception_mask: u32,
    masks_out: *mut u32,
    masks_count: *mut u32,
    old_handlers: *mut u32,
    old_behaviors: *mut i32,
    old_flavors: *mut i32,
) -> i32 {
    if thread_port == MACH_PORT_NULL || exception_mask & !EXC_MASK_ALL != 0 || masks_count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let _guard = PORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    collect_exception_entries(
        thread_entries(thread_port),
        exception_mask,
        masks_out,
        masks_count,
        old_handlers,
        old_behaviors,
        old_flavors,
    );
    KERN_SUCCESS
}

#[allow(clippy::too_many_arguments)]
extern "C" fn thread_swap_exception_ports(
    thread_port: u32,
    exception_mask: u32,
    new_port: u32,
    behavior: i32,
    new_flavor: i32,
    masks_out: *mut u32,
    masks_count: *mut u32,
    old_handlers: *mut u32,
    old_behaviors: *mut i32,
    old_flavors: *mut i32,
) -> i32 {
    if thread_port == MACH_PORT_NULL
        || !validate_exception_settings(exception_mask, new_port, behavior)
        || masks_count.is_null()
    {
        return KERN_INVALID_ARGUMENT;
    }
    let _guard = PORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    collect_exception_entries(
        thread_entries(thread_port),
        exception_mask,
        masks_out,
        masks_count,
        old_handlers,
        old_behaviors,
        old_flavors,
    );
    if new_port != MACH_PORT_NULL {
        ensure_relay_started();
    }
    let Some(slot) = find_or_allocate_thread_slot(thread_port, new_port != MACH_PORT_NULL) else {
        return if new_port == MACH_PORT_NULL {
            KERN_SUCCESS
        } else {
            KERN_RESOURCE_SHORTAGE
        };
    };
    write_exception_entries(&slot.entries, exception_mask, new_port, behavior, new_flavor);
    release_thread_slot_if_empty(slot);
    KERN_SUCCESS
}

fn validate_exception_settings(exception_mask: u32, new_port: u32, behavior: i32) -> bool {
    if exception_mask & !EXC_MASK_ALL != 0 {
        return false;
    }
    if new_port == MACH_PORT_NULL {
        return true;
    }
    let base = behavior & !MACH_EXCEPTION_CODES;
    matches!(base, EXCEPTION_DEFAULT | EXCEPTION_STATE | EXCEPTION_STATE_IDENTITY)
}

fn write_exception_entries(
    entries: &[AtomicExceptionEntry; EXC_TYPES_COUNT],
    exception_mask: u32,
    new_port: u32,
    behavior: i32,
    new_flavor: i32,
) {
    for (index, entry) in entries.iter().enumerate().skip(1) {
        if exception_mask & (1u32 << index) == 0 {
            continue;
        }
        if new_port == MACH_PORT_NULL {
            entry.port.store(MACH_PORT_NULL, Ordering::Release);
            entry.behavior.store(EXCEPTION_DEFAULT, Ordering::Relaxed);
            entry.flavor.store(THREAD_STATE_NONE, Ordering::Relaxed);
        } else {
            entry.behavior.store(behavior, Ordering::Relaxed);
            entry.flavor.store(new_flavor, Ordering::Relaxed);
            entry.port.store(new_port, Ordering::Release);
        }
    }
}

/// Lists the ports for `exception_mask` as XNU does: equal settings share one row, empty ones too.
///
/// `masks_count` is only written: Apple's arrays always have room for every exception type.
fn collect_exception_entries(
    entries: &[AtomicExceptionEntry; EXC_TYPES_COUNT],
    exception_mask: u32,
    masks_out: *mut u32,
    masks_count: *mut u32,
    old_handlers: *mut u32,
    old_behaviors: *mut i32,
    old_flavors: *mut i32,
) {
    let mut grouped: Vec<(u32, ExceptionEntry)> = Vec::new();
    for (index, entry) in entries.iter().enumerate().skip(1) {
        let bit = 1u32 << index;
        if exception_mask & bit == 0 {
            continue;
        }
        let value = ExceptionEntry {
            port: entry.port.load(Ordering::Acquire),
            behavior: entry.behavior.load(Ordering::Relaxed),
            flavor: entry.flavor.load(Ordering::Relaxed),
        };
        if let Some((mask, _)) = grouped.iter_mut().find(|(_, existing)| *existing == value) {
            *mask |= bit;
        } else {
            grouped.push((bit, value));
        }
    }
    unsafe {
        for (index, &(mask, value)) in grouped.iter().enumerate() {
            if !masks_out.is_null() {
                *masks_out.add(index) = mask;
            }
            if !old_handlers.is_null() {
                *old_handlers.add(index) = value.port;
            }
            if !old_behaviors.is_null() {
                *old_behaviors.add(index) = value.behavior;
            }
            if !old_flavors.is_null() {
                *old_flavors.add(index) = value.flavor;
            }
        }
        *masks_count = grouped.len() as u32;
    }
}

fn find_thread_slot(thread_id: u32) -> Option<&'static ThreadExceptionSlot> {
    THREAD_PORTS
        .iter()
        .find(|slot| slot.thread_id.load(Ordering::Acquire) == thread_id)
}

fn thread_entries(thread_id: u32) -> &'static [AtomicExceptionEntry; EXC_TYPES_COUNT] {
    find_thread_slot(thread_id).map_or(&NO_PORTS, |slot| &slot.entries)
}

fn find_or_allocate_thread_slot(thread_id: u32, create: bool) -> Option<&'static ThreadExceptionSlot> {
    if let Some(slot) = find_thread_slot(thread_id) {
        return Some(slot);
    }
    if !create {
        return None;
    }
    // A free slot, or one whose thread has ended without clearing its ports.
    let slot = THREAD_PORTS.iter().find(|slot| {
        let owner = slot.thread_id.load(Ordering::Acquire);
        owner == 0 || !suspend::alive(owner as i32)
    })?;
    slot.thread_id.store(0, Ordering::Release);
    write_exception_entries(&slot.entries, EXC_MASK_ALL, MACH_PORT_NULL, 0, 0);
    slot.thread_id.store(thread_id, Ordering::Release);
    Some(slot)
}

fn release_thread_slot_if_empty(slot: &ThreadExceptionSlot) {
    let any_active = slot
        .entries
        .iter()
        .skip(1)
        .any(|entry| entry.port.load(Ordering::Acquire) != MACH_PORT_NULL);
    if !any_active {
        slot.thread_id.store(0, Ordering::Release);
    }
}
