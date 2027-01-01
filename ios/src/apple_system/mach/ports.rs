//! Mach port rights, port sets, reference counts, and memory-entry port storage.
//!
//! Used by `super::register`, `super::messages` (message queues and wakeups),
//! `super::exception_delivery` (temporary reply ports), `super::memory_mapping` (backing ports),
//! and `super::thread_state` (`thread_abort`). Uses `super::kernel` and `crate::loader::symbols`.
//!
//! Port names start at `0x2000_0003` and step by `0x100` so they never collide with task,
//! host, clock, semaphore, or Linux thread IDs. Built-in send-only ports stay valid for
//! deallocation and send-right adjustments.
//!
//! Main parts, in order: Mach port constants, `MemoryEntry`/`PortRecord`/`PortHub`/`LockedPorts` types,
//! `register`, internal port-table helpers, C entry points, and private table helpers. The calls that
//! only ask about a name are in `ports/queries.rs`.

use super::kernel::KERN_SUCCESS;
use crate::apple_system::near::Quiet;
use crate::apple_system::suspend;
use crate::loader::symbols::Registry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

mod queries;

pub(super) const MACH_PORT_NULL: u32 = 0;
pub(super) const MACH_PORT_DEAD: u32 = u32::MAX;

pub(super) const MACH_PORT_RIGHT_SEND: u32 = 0;
pub(super) const MACH_PORT_RIGHT_RECEIVE: u32 = 1;
pub(super) const MACH_PORT_RIGHT_SEND_ONCE: u32 = 2;
pub(super) const MACH_PORT_RIGHT_PORT_SET: u32 = 3;
pub(super) const MACH_PORT_RIGHT_DEAD_NAME: u32 = 4;

pub(super) const MACH_MESSAGE_TYPE_MOVE_RECEIVE: u32 = 16;
pub(super) const MACH_MESSAGE_TYPE_MOVE_SEND: u32 = 17;
pub(super) const MACH_MESSAGE_TYPE_MOVE_SEND_ONCE: u32 = 18;
pub(super) const MACH_MESSAGE_TYPE_COPY_SEND: u32 = 19;
pub(super) const MACH_MESSAGE_TYPE_MAKE_SEND: u32 = 20;
pub(super) const MACH_MESSAGE_TYPE_MAKE_SEND_ONCE: u32 = 21;

const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_NAME_EXISTS: i32 = 13;
const KERN_INVALID_NAME: i32 = 15;
const KERN_INVALID_RIGHT: i32 = 17;
const KERN_INVALID_VALUE: i32 = 18;

/// Default Mach port message queue limit (`MACH_PORT_QLIMIT_DEFAULT`).
pub(super) const MACH_PORT_QLIMIT_DEFAULT: u32 = 5;

/// `mach_port_options_t` flags.
const PORT_OPTION_CONTEXT_AS_GUARD: u32 = 0x01;
const PORT_OPTION_STRICT: u32 = 0x02;
const PORT_OPTION_INSERT_SEND_RIGHT: u32 = 0x10;

pub(super) const PORT_NAME_BASE: u32 = 0x2000_0003;
const PORT_NAME_STEP: u32 = 0x100;

/// Shared memory backing held by a `mach_make_memory_entry_64` port handle.
pub(super) struct MemoryEntry {
    pub descriptor: OwnedFd,
    pub size: usize,
    pub maximum_protection: i32,
}

#[derive(Default)]
pub(super) struct PortRecord {
    pub receive: bool,
    pub port_set: bool,
    pub send_references: u32,
    pub send_once_references: u32,
    pub dead_references: u32,
    pub make_send_count: u32,
    pub queue_limit: u32,
    pub guard: Option<(u64, bool)>,
    pub alive: bool,
    pub queue: VecDeque<Vec<u8>>,
    pub members: HashSet<u32>,
    pub notifications: HashMap<i32, u32>,
    pub memory_entry: Option<Arc<MemoryEntry>>,
    /// Callbacks notified outside the port lock when a message is enqueued on this port.
    pub watchers: Vec<(u64, Arc<dyn Fn() + Send + Sync>)>,
}

pub(super) struct PortTable {
    pub next_name: u32,
    pub entries: HashMap<u32, PortRecord>,
    /// Threads inside a `mach_msg` receive: only these can be interrupted by `thread_abort`.
    pub receiving_threads: HashSet<u32>,
    pub aborted_threads: HashSet<u32>,
}

pub(super) struct PortHub {
    table: Mutex<PortTable>,
    /// Counts what receivers may have waited for.
    changes: AtomicU32,
}

/// The locked port table. The thread can't be stopped by `thread_suspend` while it has it: a garbage
/// collector gives thread ports back while it has the others stopped.
pub(super) struct LockedPorts<'hub> {
    // Dropped first: the lock must be free again before a stop can come in.
    table: MutexGuard<'hub, PortTable>,
    _quiet: Quiet,
}

impl std::ops::Deref for LockedPorts<'_> {
    type Target = PortTable;

    fn deref(&self) -> &PortTable {
        &self.table
    }
}

impl std::ops::DerefMut for LockedPorts<'_> {
    fn deref_mut(&mut self) -> &mut PortTable {
        &mut self.table
    }
}

impl PortHub {
    pub(super) fn lock(&self) -> LockedPorts<'_> {
        let quiet = Quiet::new();
        LockedPorts {
            table: self.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
            _quiet: quiet,
        }
    }

    /// Lets every waiting receiver look again. Called with the table locked.
    pub(super) fn announce(&self) {
        self.changes.fetch_add(1, Ordering::Release);
        suspend::wake(&self.changes);
    }

    /// Unlocks the table until something in it changes, or for `longest`.
    pub(super) fn wait<'hub>(&'hub self, table: LockedPorts<'hub>, longest: Option<Duration>) -> LockedPorts<'hub> {
        let seen = self.changes.load(Ordering::Acquire);
        drop(table);
        let longest = longest.map(|time| libc::timespec {
            tv_sec: time.as_secs() as _,
            tv_nsec: time.subsec_nanos() as _,
        });
        suspend::wait_while(&self.changes, seen, longest.as_ref());
        self.lock()
    }
}

/// Registers Mach port management symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("mach_port_allocate", mach_port_allocate as usize);
    registry.function("mach_port_insert_right", mach_port_insert_right as usize);
    registry.function("mach_port_move_member", mach_port_move_member as usize);
    registry.function(
        "mach_port_request_notification",
        mach_port_request_notification as usize,
    );
    registry.function("mach_port_deallocate", mach_port_deallocate as usize);
    registry.function("mach_port_destroy", mach_port_destroy as usize);
    registry.function("mach_port_destruct", mach_port_destruct as usize);
    registry.function("mach_port_construct", mach_port_construct as usize);
    registry.function("mach_port_mod_refs", mach_port_modify_references as usize);
    registry.function("mach_port_get_refs", queries::mach_port_get_references as usize);
    registry.function("mach_port_type", queries::mach_port_type as usize);
}

/// Returns the shared port table and condition variable.
pub(super) fn port_hub() -> &'static PortHub {
    static HUB: OnceLock<PortHub> = OnceLock::new();
    HUB.get_or_init(|| PortHub {
        table: Mutex::new(PortTable {
            next_name: PORT_NAME_BASE,
            entries: HashMap::new(),
            receiving_threads: HashSet::new(),
            aborted_threads: HashSet::new(),
        }),
        changes: AtomicU32::new(0),
    })
}

/// Allocates a temporary receive port (with one send-once right) for internal RPC replies.
pub(super) fn allocate_reply_port() -> u32 {
    let hub = port_hub();
    let mut table = hub.lock();
    let name = next_port_name(&mut table);
    table.entries.insert(
        name,
        PortRecord {
            receive: true,
            send_once_references: 1,
            alive: true,
            ..Default::default()
        },
    );
    name
}

/// `mig_get_reply_port`: one port per thread, made the first time it is asked for.
pub(super) extern "C" fn own_reply_port() -> u32 {
    thread_local! {
        static PORT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    if PORT.get() == 0 {
        PORT.set(allocate_reply_port());
    }
    PORT.get()
}

/// Destroys an internal port and wakes any sleeping receivers.
pub(super) fn destroy_internal_port(name: u32) {
    let hub = port_hub();
    let mut table = hub.lock();
    if destroy_port_locked(&mut table, name) {
        hub.announce();
    }
}

/// Registers a `MemoryEntry` behind a fresh Mach send-right port handle.
pub(super) fn register_memory_entry(entry: Arc<MemoryEntry>) -> u32 {
    let hub = port_hub();
    let mut table = hub.lock();
    let name = next_port_name(&mut table);
    table.entries.insert(
        name,
        PortRecord {
            send_references: 1,
            alive: true,
            memory_entry: Some(entry),
            ..Default::default()
        },
    );
    name
}

/// Looks up the `MemoryEntry` attached to `port`, if any.
pub(super) fn memory_entry(port: u32) -> Option<Arc<MemoryEntry>> {
    let hub = port_hub();
    let table = hub.lock();
    table.entries.get(&port).and_then(|record| record.memory_entry.clone())
}

/// Returns whether `port` currently has an active receive right.
pub(super) fn is_live_receive_port(port: u32) -> bool {
    let hub = port_hub();
    let table = hub.lock();
    table
        .entries
        .get(&port)
        .is_some_and(|record| record.alive && record.receive)
}

/// Wakes `thread_id` out of the `mach_msg` receive it is waiting in, if any.
pub(super) fn abort_thread_waits(thread_id: u32) {
    let hub = port_hub();
    let mut table = hub.lock();
    if table.receiving_threads.contains(&thread_id) {
        table.aborted_threads.insert(thread_id);
        hub.announce();
    }
}

extern "C" fn mach_port_allocate(_task: u32, right: u32, name_out: *mut u32) -> i32 {
    if name_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let record = match right {
        MACH_PORT_RIGHT_RECEIVE => PortRecord {
            receive: true,
            queue_limit: MACH_PORT_QLIMIT_DEFAULT,
            alive: true,
            ..Default::default()
        },
        MACH_PORT_RIGHT_PORT_SET => PortRecord {
            port_set: true,
            alive: true,
            ..Default::default()
        },
        MACH_PORT_RIGHT_DEAD_NAME => PortRecord {
            dead_references: 1,
            alive: false,
            ..Default::default()
        },
        _ => return KERN_INVALID_VALUE,
    };
    let hub = port_hub();
    let mut table = hub.lock();
    let name = next_port_name(&mut table);
    table.entries.insert(name, record);
    unsafe { *name_out = name };
    KERN_SUCCESS
}

/// `options` starts with `mach_port_options_t`'s 32-bit flags.
extern "C" fn mach_port_construct(_task: u32, options: *const u32, context: u64, name_out: *mut u32) -> i32 {
    let status = mach_port_allocate(0, MACH_PORT_RIGHT_RECEIVE, name_out);
    if status != KERN_SUCCESS || options.is_null() {
        return status;
    }
    let flags = unsafe { options.read_unaligned() };
    let name = unsafe { *name_out };
    if flags & PORT_OPTION_CONTEXT_AS_GUARD != 0 {
        let hub = port_hub();
        let mut table = hub.lock();
        if let Some(record) = table.entries.get_mut(&name) {
            record.guard = Some((context, flags & PORT_OPTION_STRICT != 0));
        }
    }
    if flags & PORT_OPTION_INSERT_SEND_RIGHT != 0 {
        return mach_port_insert_right(0, name, name, MACH_MESSAGE_TYPE_MAKE_SEND);
    }
    status
}

extern "C" fn mach_port_insert_right(_task: u32, name: u32, source: u32, disposition: u32) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD || source == MACH_PORT_NULL || source == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    if name != source && table.entries.contains_key(&name) {
        return KERN_NAME_EXISTS;
    }
    let Some(record) = table.entries.get_mut(&source) else {
        // Built-in send-only ports (task, host, threads) accept send-right copies cleanly.
        return match disposition {
            MACH_MESSAGE_TYPE_COPY_SEND | MACH_MESSAGE_TYPE_MOVE_SEND => KERN_SUCCESS,
            _ => KERN_INVALID_RIGHT,
        };
    };
    match disposition {
        MACH_MESSAGE_TYPE_MAKE_SEND => {
            if !record.receive || !record.alive {
                return KERN_INVALID_RIGHT;
            }
            record.send_references = record.send_references.saturating_add(1);
            record.make_send_count = record.make_send_count.saturating_add(1);
            KERN_SUCCESS
        }
        MACH_MESSAGE_TYPE_COPY_SEND | MACH_MESSAGE_TYPE_MOVE_SEND => {
            if record.send_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            record.send_references = record.send_references.saturating_add(1);
            KERN_SUCCESS
        }
        MACH_MESSAGE_TYPE_MAKE_SEND_ONCE => {
            if !record.receive || !record.alive {
                return KERN_INVALID_RIGHT;
            }
            record.send_once_references = record.send_once_references.saturating_add(1);
            KERN_SUCCESS
        }
        MACH_MESSAGE_TYPE_MOVE_SEND_ONCE => {
            if record.send_once_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            record.send_once_references = record.send_once_references.saturating_add(1);
            KERN_SUCCESS
        }
        MACH_MESSAGE_TYPE_MOVE_RECEIVE => {
            if !record.receive {
                return KERN_INVALID_RIGHT;
            }
            KERN_SUCCESS
        }
        _ => KERN_INVALID_VALUE,
    }
}

extern "C" fn mach_port_move_member(_task: u32, member: u32, set_name: u32) -> i32 {
    let hub = port_hub();
    let mut table = hub.lock();
    if !table
        .entries
        .get(&member)
        .is_some_and(|record| record.receive && record.alive)
    {
        return KERN_INVALID_RIGHT;
    }
    if set_name != MACH_PORT_NULL
        && !table
            .entries
            .get(&set_name)
            .is_some_and(|record| record.port_set && record.alive)
    {
        return KERN_INVALID_RIGHT;
    }
    for record in table.entries.values_mut() {
        if record.port_set {
            record.members.remove(&member);
        }
    }
    if set_name != MACH_PORT_NULL {
        if let Some(target_set) = table.entries.get_mut(&set_name) {
            target_set.members.insert(member);
        }
        hub.announce();
    }
    KERN_SUCCESS
}

extern "C" fn mach_port_request_notification(
    _task: u32,
    name: u32,
    message_identifier: i32,
    _sync: u32,
    notify: u32,
    _notify_disposition: u32,
    previous_out: *mut u32,
) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let previous = if let Some(record) = table.entries.get_mut(&name) {
        if notify == MACH_PORT_NULL {
            record
                .notifications
                .remove(&message_identifier)
                .unwrap_or(MACH_PORT_NULL)
        } else {
            record
                .notifications
                .insert(message_identifier, notify)
                .unwrap_or(MACH_PORT_NULL)
        }
    } else {
        MACH_PORT_NULL
    };
    if !previous_out.is_null() {
        unsafe { *previous_out = previous };
    }
    KERN_SUCCESS
}

/// Allocates a real Mach port holding one receive right and one send right for internal handles.
pub fn allocate_send_port() -> u32 {
    let mut name = MACH_PORT_NULL;
    let options = PORT_OPTION_INSERT_SEND_RIGHT;
    if mach_port_construct(0, &options, 0, &mut name) == KERN_SUCCESS {
        name
    } else {
        MACH_PORT_NULL
    }
}

/// Drops one send, send-once, or dead-name user reference; built-in ports always succeed.
extern "C" fn mach_port_deallocate(_task: u32, name: u32) -> i32 {
    if name < PORT_NAME_BASE || name == MACH_PORT_DEAD {
        return KERN_SUCCESS;
    }
    let dropped_send = {
        let mut table = port_hub().lock();
        let Some(record) = table.entries.get_mut(&name) else {
            return KERN_SUCCESS;
        };
        if record.send_references > 0 {
            record.send_references -= 1;
        } else if record.send_once_references > 0 {
            record.send_once_references -= 1;
        } else if record.dead_references > 0 {
            record.dead_references -= 1;
        } else {
            return KERN_INVALID_RIGHT;
        }
        let empty = record.send_references == 0;
        prune_empty_port(&mut table, name);
        empty
    };
    if dropped_send {
        super::work_groups::forget_port(name);
    }
    KERN_SUCCESS
}

/// Shared guard check used by `mach_port_destroy`, `mach_port_destruct`, `mach_port_unguard`, and
/// receive-right removal. Apple's kernel raises `EXC_GUARD`; we log one line and return `KERN_INVALID_ARGUMENT`.
pub(super) fn verify_port_guard(
    name: u32,
    stored: Option<(u64, bool)>,
    supplied: Option<u64>,
    require_guarded: bool,
    operation: &str,
) -> Result<(), i32> {
    let matches = match (stored, supplied) {
        (Some((expected, _)), Some(given)) => expected == given,
        (Some(_), None) => false,
        (None, Some(0)) => !require_guarded,
        (None, Some(_)) => false,
        (None, None) => !require_guarded,
    };
    if !matches {
        crate::log!("{operation}: guard mismatch on Mach port {name:#x}; returning KERN_INVALID_ARGUMENT");
        return Err(KERN_INVALID_ARGUMENT);
    }
    Ok(())
}

extern "C" fn mach_port_destroy(_task: u32, name: u32) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_SUCCESS;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    if let Some(record) = table.entries.get(&name) {
        if record.receive {
            if let Err(error) = verify_port_guard(name, record.guard, None, false, "mach_port_destroy") {
                return error;
            }
        }
    }
    if destroy_port_locked(&mut table, name) {
        hub.announce();
    }
    KERN_SUCCESS
}

extern "C" fn mach_port_destruct(_task: u32, name: u32, send_delta: i32, guard: u64) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&name) else {
        return KERN_INVALID_NAME;
    };
    if !record.receive {
        return KERN_INVALID_RIGHT;
    }
    if let Err(error) = verify_port_guard(name, record.guard, Some(guard), false, "mach_port_destruct") {
        return error;
    }
    if !adjust_count(&mut record.send_references, send_delta) {
        return KERN_INVALID_VALUE;
    }
    record.receive = false;
    record.alive = false;
    record.guard = None;
    record.queue.clear();
    remove_from_all_sets(&mut table, name);
    prune_empty_port(&mut table, name);
    hub.announce();
    KERN_SUCCESS
}

/// Adjusts user reference counts for managed ports and keeps built-in send-only port behavior.
extern "C" fn mach_port_modify_references(_task: u32, name: u32, right: u32, delta: i32) -> i32 {
    if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
        return KERN_INVALID_NAME;
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&name) else {
        return match right {
            MACH_PORT_RIGHT_SEND | MACH_PORT_RIGHT_DEAD_NAME => KERN_SUCCESS,
            _ => KERN_INVALID_RIGHT,
        };
    };
    let mut notify_waiters = false;
    match right {
        MACH_PORT_RIGHT_SEND => {
            if record.send_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            if !adjust_count(&mut record.send_references, delta) {
                return KERN_INVALID_VALUE;
            }
        }
        MACH_PORT_RIGHT_RECEIVE => {
            if !record.receive {
                return KERN_INVALID_RIGHT;
            }
            if delta == -1 {
                if let Err(error) = verify_port_guard(name, record.guard, None, false, "mach_port_mod_refs") {
                    return error;
                }
                record.receive = false;
                record.alive = false;
                record.queue.clear();
                notify_waiters = true;
            } else if delta != 0 {
                return KERN_INVALID_VALUE;
            }
        }
        MACH_PORT_RIGHT_SEND_ONCE => {
            if record.send_once_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            if !adjust_count(&mut record.send_once_references, delta) {
                return KERN_INVALID_VALUE;
            }
        }
        MACH_PORT_RIGHT_PORT_SET => {
            if !record.port_set {
                return KERN_INVALID_RIGHT;
            }
            if delta == -1 {
                record.port_set = false;
                record.alive = false;
                record.members.clear();
                notify_waiters = true;
            } else if delta != 0 {
                return KERN_INVALID_VALUE;
            }
        }
        MACH_PORT_RIGHT_DEAD_NAME => {
            if record.dead_references == 0 {
                return KERN_INVALID_RIGHT;
            }
            if !adjust_count(&mut record.dead_references, delta) {
                return KERN_INVALID_VALUE;
            }
        }
        _ => return KERN_INVALID_VALUE,
    }
    if notify_waiters {
        remove_from_all_sets(&mut table, name);
    }
    prune_empty_port(&mut table, name);
    if notify_waiters {
        hub.announce();
    }
    KERN_SUCCESS
}

fn next_port_name(table: &mut PortTable) -> u32 {
    loop {
        let candidate = table.next_name;
        table.next_name = table.next_name.wrapping_add(PORT_NAME_STEP);
        if table.next_name < PORT_NAME_BASE {
            table.next_name = PORT_NAME_BASE;
        }
        if !table.entries.contains_key(&candidate) {
            return candidate;
        }
    }
}

fn adjust_count(current: &mut u32, delta: i32) -> bool {
    let next = i64::from(*current) + i64::from(delta);
    if next < 0 || next > i64::from(u32::MAX) {
        return false;
    }
    *current = next as u32;
    true
}

fn remove_from_all_sets(table: &mut PortTable, member: u32) {
    for record in table.entries.values_mut() {
        if record.port_set {
            record.members.remove(&member);
        }
    }
}

fn prune_empty_port(table: &mut PortTable, name: u32) {
    let remove = table.entries.get(&name).is_some_and(|record| {
        !record.receive
            && !record.port_set
            && record.send_references == 0
            && record.send_once_references == 0
            && record.dead_references == 0
    });
    if remove {
        table.entries.remove(&name);
    }
}

fn destroy_port_locked(table: &mut PortTable, name: u32) -> bool {
    let Some(record) = table.entries.get_mut(&name) else {
        return false;
    };
    record.alive = false;
    record.receive = false;
    record.port_set = false;
    record.queue.clear();
    record.members.clear();
    remove_from_all_sets(table, name);
    table.entries.remove(&name);
    true
}
