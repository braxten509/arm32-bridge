//! Workloops, `dispatch_block_perform`, and `os_workgroup` membership, arenas, and intervals.
//!
//! Used by `super::register`. Uses `super::{blocks, object_classes, queue_records}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Tracks real workgroup membership tokens, stable per-thread worker indices, shared group copies,
//! cancellation, working arenas with destructor calls and busy checks, and interval deadlines.
//!
//! Main parts, in order: `register`, workloop and block helpers, workgroup shared state and arena
//! cleanup, creation/membership/cancellation C calls, and interval start/update/finish calls.

use super::blocks::call_block;
use super::object_classes::{self, ObjectKind};
use super::queue_records::{dispatch_queue_create, initially_inactive};
use crate::apple::shared::counted;
use crate::apple_objects::runtime;
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const DARWIN_EPERM: i32 = 1;
const DARWIN_EAGAIN: i32 = 35;
const DARWIN_EBUSY: i32 = 16;
const DARWIN_EINVAL: i32 = 22;
const DARWIN_EALREADY: i32 = 37;
const DARWIN_ECANCELED: i32 = 89;

type ArenaDestructor = unsafe extern "C" fn(*mut libc::c_void);

#[derive(Clone, Copy)]
struct JoinedMember {
    token_id: u64,
    thread_id: u64,
    worker_index: u32,
}

#[derive(Clone, Copy)]
struct ActiveInterval {
    owner_thread: u64,
    start_time: u64,
    deadline: u64,
}

struct ArenaRecord {
    pointer: usize,
    max_workers: u32,
    destructor: Option<ArenaDestructor>,
}

struct WorkGroupInner {
    cancelled: bool,
    arena: Option<ArenaRecord>,
    joined: Vec<JoinedMember>,
    interval: Option<ActiveInterval>,
}

struct SharedWorkGroup {
    inner: Mutex<WorkGroupInner>,
}

impl Drop for SharedWorkGroup {
    fn drop(&mut self) {
        let arena = self.inner.get_mut().ok().and_then(|state| state.arena.take());
        if let Some(record) = arena {
            destroy_arena(record);
        }
    }
}

fn destroy_arena(record: ArenaRecord) {
    if let Some(destructor) = record.destructor {
        unsafe { destructor(record.pointer as *mut libc::c_void) };
    }
}

fn workgroup_table() -> &'static Mutex<HashMap<usize, Arc<SharedWorkGroup>>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, Arc<SharedWorkGroup>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn workgroup_ports() -> &'static Mutex<HashMap<u32, Arc<SharedWorkGroup>>> {
    static PORTS: OnceLock<Mutex<HashMap<u32, Arc<SharedWorkGroup>>>> = OnceLock::new();
    PORTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Drops the workgroup association for a Mach port whose last send right was deallocated.
pub(super) fn forget_port(port: u32) {
    let removed = workgroup_ports().lock().unwrap().remove(&port);
    drop(removed);
}

static NEXT_TOKEN_ID: AtomicU64 = AtomicU64::new(1);

/// Registers workloop, `dispatch_block_perform`, and `os_workgroup*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "dispatch_workloop_create": workloop,
        "dispatch_workloop_create_inactive": inactive_workloop,
        "dispatch_block_perform": perform_block,
        "os_workgroup_parallel_create": parallel_create,
        "os_workgroup_create_with_port": create_with_port,
        "os_workgroup_create_with_workgroup": create_with_workgroup,
        "AudioWorkIntervalCreate": audio_interval_create,
        "os_workgroup_max_parallel_threads": most_threads,
        "os_workgroup_set_working_arena": set_working_arena,
        "os_workgroup_get_working_arena": get_working_arena,
        "os_workgroup_join": join_group,
        "os_workgroup_leave": leave_group,
        "os_workgroup_cancel": cancel_group,
        "os_workgroup_testcancel": test_cancel_group,
        "os_workgroup_interval_start": interval_start,
        "os_workgroup_interval_update": interval_update,
        "os_workgroup_interval_finish": interval_finish,
        "os_workgroup_attr_set_flags": attribute_ok,
        "os_workgroup_attr_set_interval_type": attribute_ok,
        "os_workgroup_copy_port": copy_port,
    );
}

extern "C" fn workloop(label: usize) -> usize {
    dispatch_queue_create(label, 0)
}

extern "C" fn inactive_workloop(label: usize) -> usize {
    dispatch_queue_create(label, initially_inactive())
}

/// `dispatch_block_perform`: runs `block` immediately on the calling thread.
unsafe extern "C" fn perform_block(_flags: u64, block: usize) {
    call_block(block);
}

fn current_thread_id() -> u64 {
    unsafe { libc::pthread_self() as u64 }
}

fn allocate_workgroup(shared: Arc<SharedWorkGroup>) -> usize {
    let class = object_classes::class_of_kind(ObjectKind::WorkGroup);
    let object = if class != 0 {
        let instance = runtime::alloc_instance(class);
        counted::track(instance, |gone| {
            let removed = workgroup_table().lock().unwrap().remove(&gone);
            drop(removed);
        });
        instance
    } else {
        object_classes::new_object(ObjectKind::WorkGroup)
    };
    workgroup_table().lock().unwrap().insert(object, shared);
    object
}

fn new_shared_group() -> Arc<SharedWorkGroup> {
    Arc::new(SharedWorkGroup {
        inner: Mutex::new(WorkGroupInner {
            cancelled: false,
            arena: None,
            joined: Vec::new(),
            interval: None,
        }),
    })
}

fn lookup_group(handle: usize) -> Option<Arc<SharedWorkGroup>> {
    workgroup_table().lock().unwrap().get(&handle).cloned()
}

extern "C" fn parallel_create(_name: *const libc::c_char, _attributes: usize) -> usize {
    allocate_workgroup(new_shared_group())
}

extern "C" fn create_with_port(_name: *const libc::c_char, port: u32) -> usize {
    if port == 0 {
        return 0;
    }
    let shared = workgroup_ports().lock().unwrap().get(&port).cloned();
    shared.map_or(0, allocate_workgroup)
}

extern "C" fn audio_interval_create(_name: *const libc::c_char, _clock: u32, _attributes: usize) -> usize {
    allocate_workgroup(new_shared_group())
}

extern "C" fn create_with_workgroup(_name: *const libc::c_char, source: usize) -> usize {
    let Some(shared) = lookup_group(source) else {
        return 0;
    };
    allocate_workgroup(shared)
}

extern "C" fn most_threads(group: usize, _attributes: usize) -> i32 {
    let host_max = std::thread::available_parallelism().map_or(1, |count| count.get() as i32);
    if let Some(shared) = lookup_group(group) {
        let state = shared.inner.lock().unwrap();
        if let Some(arena) = &state.arena {
            if arena.max_workers > 0 {
                return host_max.min(arena.max_workers as i32).max(1);
            }
        }
    }
    host_max
}

extern "C" fn set_working_arena(
    group: usize,
    arena: *mut libc::c_void,
    max_workers: u32,
    destructor: Option<ArenaDestructor>,
) -> i32 {
    let Some(shared) = lookup_group(group) else {
        return DARWIN_EINVAL;
    };
    let replaced = {
        let mut state = shared.inner.lock().unwrap();
        if !state.joined.is_empty() {
            return DARWIN_EBUSY;
        }
        let next = if arena.is_null() && max_workers == 0 && destructor.is_none() {
            None
        } else {
            Some(ArenaRecord {
                pointer: arena as usize,
                max_workers,
                destructor,
            })
        };
        std::mem::replace(&mut state.arena, next)
    };
    if let Some(previous) = replaced {
        destroy_arena(previous);
    }
    0
}

unsafe extern "C" fn get_working_arena(group: usize, index_out: *mut u32) -> *mut libc::c_void {
    if !index_out.is_null() {
        *index_out = 0;
    }
    let Some(shared) = lookup_group(group) else {
        return std::ptr::null_mut();
    };
    let thread_id = current_thread_id();
    let state = shared.inner.lock().unwrap();
    let Some(member) = state.joined.iter().rev().find(|entry| entry.thread_id == thread_id) else {
        return std::ptr::null_mut();
    };
    if !index_out.is_null() {
        *index_out = member.worker_index;
    }
    state
        .arena
        .as_ref()
        .map_or(std::ptr::null_mut(), |record| record.pointer as *mut libc::c_void)
}

unsafe extern "C" fn join_group(group: usize, token_out: *mut u64) -> i32 {
    if token_out.is_null() {
        return DARWIN_EINVAL;
    }
    let Some(shared) = lookup_group(group) else {
        return DARWIN_EINVAL;
    };
    let thread_id = current_thread_id();
    let mut state = shared.inner.lock().unwrap();
    if state.cancelled {
        return DARWIN_ECANCELED;
    }
    let worker_limit = state.arena.as_ref().map_or(0, |record| record.max_workers);
    let mut worker_index = 0u32;
    while state.joined.iter().any(|entry| entry.worker_index == worker_index) {
        worker_index = worker_index.saturating_add(1);
    }
    if worker_limit > 0 && worker_index >= worker_limit {
        return DARWIN_EAGAIN;
    }
    let token_id = NEXT_TOKEN_ID.fetch_add(1, Ordering::Relaxed);
    state.joined.push(JoinedMember {
        token_id,
        thread_id,
        worker_index,
    });
    token_out.write_unaligned(token_id);
    token_out.add(1).write_unaligned(thread_id);
    token_out.add(2).write_unaligned(group as u64);
    0
}

unsafe extern "C" fn leave_group(group: usize, token_in: *mut u64) {
    if token_in.is_null() {
        return;
    }
    let Some(shared) = lookup_group(group) else {
        return;
    };
    let token_id = token_in.read_unaligned();
    let thread_id = current_thread_id();
    let mut state = shared.inner.lock().unwrap();
    if let Some(position) = state
        .joined
        .iter()
        .rposition(|entry| entry.token_id == token_id && entry.thread_id == thread_id)
    {
        state.joined.remove(position);
        token_in.write_unaligned(0);
    }
}

extern "C" fn cancel_group(group: usize) {
    if let Some(shared) = lookup_group(group) {
        shared.inner.lock().unwrap().cancelled = true;
    }
}

extern "C" fn test_cancel_group(group: usize) -> bool {
    lookup_group(group).is_some_and(|shared| shared.inner.lock().unwrap().cancelled)
}

extern "C" fn interval_start(group: usize, start_time: u64, deadline: u64, _data: usize) -> i32 {
    let Some(shared) = lookup_group(group) else {
        return DARWIN_EINVAL;
    };
    if deadline < start_time {
        return DARWIN_EINVAL;
    }
    let mut state = shared.inner.lock().unwrap();
    if state.cancelled {
        return DARWIN_ECANCELED;
    }
    if state.interval.is_some() {
        return DARWIN_EALREADY;
    }
    state.interval = Some(ActiveInterval {
        owner_thread: current_thread_id(),
        start_time,
        deadline,
    });
    0
}

extern "C" fn interval_update(group: usize, deadline: u64, _data: usize) -> i32 {
    let Some(shared) = lookup_group(group) else {
        return DARWIN_EINVAL;
    };
    let mut state = shared.inner.lock().unwrap();
    if state.cancelled {
        return DARWIN_ECANCELED;
    }
    let Some(active) = state.interval.as_mut() else {
        return DARWIN_EINVAL;
    };
    if active.owner_thread != current_thread_id() {
        return DARWIN_EPERM;
    }
    if deadline < active.start_time {
        return DARWIN_EINVAL;
    }
    active.deadline = deadline;
    0
}

extern "C" fn interval_finish(group: usize, _data: usize) -> i32 {
    let Some(shared) = lookup_group(group) else {
        return DARWIN_EINVAL;
    };
    let mut state = shared.inner.lock().unwrap();
    let Some(active) = state.interval else {
        return DARWIN_EINVAL;
    };
    if active.owner_thread != current_thread_id() {
        return DARWIN_EPERM;
    }
    state.interval = None;
    0
}

extern "C" fn attribute_ok() -> i32 {
    0
}

unsafe extern "C" fn copy_port(group: usize, port_out: *mut u32) -> i32 {
    if port_out.is_null() {
        return DARWIN_EINVAL;
    }
    let Some(shared) = lookup_group(group) else {
        *port_out = 0;
        return DARWIN_EINVAL;
    };
    if shared.inner.lock().unwrap().cancelled {
        *port_out = 0;
        return DARWIN_ECANCELED;
    }
    let port = super::ports::allocate_send_port();
    workgroup_ports().lock().unwrap().insert(port, shared);
    *port_out = port;
    0
}
