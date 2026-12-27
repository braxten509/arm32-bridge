//! Network framework paths (`nw_path_t`) and path monitors (`nw_path_monitor_t`).
//!
//! Used by `super::register`, `super::connections`, and games checking network reachability and
//! interface types. Reuses the shared connectivity source to stay consistent with
//! `SCNetworkReachabilityGetFlags`, and exposes the synthetic Wi-Fi (`en0`) and loopback (`lo0`)
//! interfaces from `super::endpoints`.
//!
//! Uses `super::{endpoints, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`,
//! `gamebridge_offline`, and `crate::loader::symbols`.
//!
//! Main parts, in order: path status constants, `PathState` and `MonitorState`, `register`,
//! internal path builder (`create_connection_path`), and all 16 `nw_path_*` / `nw_path_monitor_*`
//! C entry points.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

use super::endpoints::create_endpoint_from_socket_address;
use super::interfaces::{
    self, create_loopback_interface, create_wifi_interface, INTERFACE_TYPE_LOOPBACK, INTERFACE_TYPE_WIFI,
};
use super::support::{copy_block, define_network_class, dispatch_closure, release_block};
use crate::apple::services::connectivity::{self, Path};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

/// `nw_path_status_t` values matching `<Network/path.h>`.
pub(super) const PATH_STATUS_INVALID: i32 = 0;
pub(super) const PATH_STATUS_SATISFIED: i32 = 1;
pub(super) const PATH_STATUS_UNSATISFIED: i32 = 2;

#[derive(Clone, PartialEq, Eq)]
struct PathInterfaceEntry {
    index: u32,
    interface_type: i32,
}

struct PathState {
    status: i32,
    interfaces: Vec<PathInterfaceEntry>,
    has_ipv4: bool,
    has_ipv6: bool,
    has_dns: bool,
    is_expensive: bool,
    effective_local: Id,
    effective_remote: Id,
    local_address: Option<SocketAddr>,
    remote_address: Option<SocketAddr>,
}

struct MonitorState {
    required_interface_type: Option<i32>,
    queue: Option<Arc<Queue>>,
    update_handler: Option<Arc<Handler>>,
    last: Option<Path>,
    started: bool,
    cancelled: bool,
}

struct Queue(Id);

impl Drop for Queue {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

struct Handler(usize);

impl Drop for Handler {
    fn drop(&mut self) {
        release_block(self.0);
    }
}

fn interface_type(path: Path) -> i32 {
    match path {
        Path::Wifi => INTERFACE_TYPE_WIFI,
        Path::Cellular => 2,
        #[cfg(target_os = "android")]
        Path::Wired => 3,
        _ => 0,
    }
}

static PATH_CLASS: OnceLock<Class> = OnceLock::new();
static MONITOR_CLASS: OnceLock<Class> = OnceLock::new();

fn paths() -> &'static Mutex<HashMap<Id, PathState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, PathState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn monitors() -> &'static Mutex<HashMap<Id, MonitorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, MonitorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 16 `nw_path_*` and `nw_path_monitor_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    PATH_CLASS.set(define_network_class("OS_nw_path")).ok();
    MONITOR_CLASS.set(define_network_class("OS_nw_path_monitor")).ok();

    registry.function("nw_path_get_status", path_get_status as usize);
    registry.function("nw_path_enumerate_interfaces", path_enumerate_interfaces as usize);
    registry.function("nw_path_uses_interface_type", path_uses_interface_type as usize);
    registry.function("nw_path_is_expensive", path_is_expensive as usize);
    registry.function("nw_path_is_constrained", path_is_constrained as usize);
    registry.function("nw_path_is_ultra_constrained", path_is_constrained as usize);
    registry.function("nw_path_get_unsatisfied_reason", unsatisfied_reason as usize);
    registry.function("nw_path_has_ipv4", path_has_ipv4 as usize);
    registry.function("nw_path_has_ipv6", path_has_ipv6 as usize);
    registry.function("nw_path_has_dns", path_has_dns as usize);
    registry.function("nw_path_is_equal", path_is_equal as usize);
    registry.function(
        "nw_path_copy_effective_local_endpoint",
        path_copy_effective_local_endpoint as usize,
    );
    registry.function(
        "nw_path_copy_effective_remote_endpoint",
        path_copy_effective_remote_endpoint as usize,
    );

    registry.function("nw_path_monitor_create", path_monitor_create as usize);
    registry.function(
        "nw_path_monitor_create_with_type",
        path_monitor_create_with_type as usize,
    );
    registry.function("nw_path_monitor_set_queue", path_monitor_set_queue as usize);
    registry.function(
        "nw_path_monitor_set_update_handler",
        path_monitor_set_update_handler as usize,
    );
    registry.function("nw_path_monitor_start", path_monitor_start as usize);
    registry.function("nw_path_monitor_cancel", path_monitor_cancel as usize);
}

/// Creates a `+1` retained `nw_path_t` reflecting a connection's current status and endpoints.
pub(super) fn create_connection_path(
    status: i32,
    local_address: Option<SocketAddr>,
    remote_address: Option<SocketAddr>,
    is_loopback: bool,
) -> Id {
    let effective_local = local_address.map_or(0, create_endpoint_from_socket_address);
    let effective_remote = remote_address.map_or(0, create_endpoint_from_socket_address);
    let interfaces = if status != PATH_STATUS_SATISFIED {
        Vec::new()
    } else if is_loopback {
        vec![PathInterfaceEntry {
            index: interfaces::LOOPBACK_INTERFACE_INDEX,
            interface_type: INTERFACE_TYPE_LOOPBACK,
        }]
    } else {
        vec![PathInterfaceEntry {
            index: interfaces::WIFI_INTERFACE_INDEX,
            interface_type: INTERFACE_TYPE_WIFI,
        }]
    };
    let satisfied = status == PATH_STATUS_SATISFIED;
    let has_ipv4 = satisfied && remote_address.is_none_or(|address| address.is_ipv4());
    let has_ipv6 = satisfied && remote_address.is_none_or(|address| address.is_ipv6());
    allocate_path(PathState {
        status,
        interfaces,
        has_ipv4,
        has_ipv6,
        has_dns: satisfied && !is_loopback,
        is_expensive: false,
        effective_local,
        effective_remote,
        local_address,
        remote_address,
    })
}

fn matching_path(required: Option<i32>, path: Path) -> Path {
    if required.is_none_or(|kind| kind == interface_type(path)) {
        path
    } else {
        Path::Unavailable
    }
}

fn create_monitor_path(required: Option<i32>, path: Path) -> Id {
    let loopback = required == Some(INTERFACE_TYPE_LOOPBACK);
    let kind = interface_type(path);
    let satisfied = loopback || path != Path::Unavailable;
    let interfaces = if loopback {
        vec![PathInterfaceEntry {
            index: interfaces::LOOPBACK_INTERFACE_INDEX,
            interface_type: INTERFACE_TYPE_LOOPBACK,
        }]
    } else if satisfied {
        let index = if kind == INTERFACE_TYPE_WIFI {
            interfaces::WIFI_INTERFACE_INDEX
        } else {
            kind as u32 + 3
        };
        vec![PathInterfaceEntry {
            index,
            interface_type: kind,
        }]
    } else {
        Vec::new()
    };
    allocate_path(PathState {
        status: if satisfied {
            PATH_STATUS_SATISFIED
        } else {
            PATH_STATUS_UNSATISFIED
        },
        interfaces,
        has_ipv4: satisfied,
        has_ipv6: satisfied,
        has_dns: satisfied && !loopback,
        is_expensive: path == Path::Cellular,
        effective_local: 0,
        effective_remote: 0,
        local_address: None,
        remote_address: None,
    })
}

fn allocate_path(state: PathState) -> Id {
    let Some(&class) = PATH_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_path);
    object_id
}

fn clean_up_path(object_id: Id) {
    let removed = paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.effective_local != 0 {
            counted::release(state.effective_local);
        }
        if state.effective_remote != 0 {
            counted::release(state.effective_remote);
        }
    }
    runtime::object_finished(object_id);
}

fn allocate_monitor(required_interface_type: Option<i32>) -> Id {
    let Some(&class) = MONITOR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    monitors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            MonitorState {
                required_interface_type,
                queue: None,
                update_handler: None,
                last: None,
                started: false,
                cancelled: false,
            },
        );
    counted::track(object_id, clean_up_monitor);
    object_id
}

fn clean_up_monitor(object_id: Id) {
    let removed = monitors()
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .remove(&object_id);
    drop(removed);
    runtime::object_finished(object_id);
}

fn build_interface(entry: &PathInterfaceEntry) -> Id {
    match entry.interface_type {
        INTERFACE_TYPE_LOOPBACK => create_loopback_interface(),
        INTERFACE_TYPE_WIFI => create_wifi_interface(),
        2 => interfaces::allocate_interface(entry.index, "pdp_ip0", entry.interface_type),
        3 => interfaces::allocate_interface(entry.index, "en1", entry.interface_type),
        _ => interfaces::allocate_interface(entry.index, "utun0", entry.interface_type),
    }
}

extern "C" fn path_get_status(path: Id) -> i32 {
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .map_or(PATH_STATUS_INVALID, |state| state.status)
}

extern "C" fn path_enumerate_interfaces(path: Id, enumerate_block: usize) {
    if path == 0 || enumerate_block == 0 {
        return;
    }
    let entries = paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .map(|state| state.interfaces.clone())
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(enumerate_block as *const BlockHeader)).invoke) };
    for entry in &entries {
        let interface = build_interface(entry);
        let keep_going = invoke(enumerate_block, interface);
        counted::release(interface);
        if !keep_going {
            break;
        }
    }
}

extern "C" fn path_uses_interface_type(path: Id, interface_type: i32) -> bool {
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .is_some_and(|state| {
            state
                .interfaces
                .iter()
                .any(|entry| entry.interface_type == interface_type)
        })
}

extern "C" fn path_is_expensive(path: Id) -> bool {
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .is_some_and(|state| state.is_expensive)
}

/// Whether the person asked for little data to be used; the phone here never says so.
extern "C" fn path_is_constrained(_path: Id) -> bool {
    false
}

/// `nw_path_unsatisfied_reason_not_available`: nothing here is forbidden, only missing.
extern "C" fn unsatisfied_reason(_path: Id) -> i32 {
    0
}

extern "C" fn path_has_ipv4(path: Id) -> bool {
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .is_some_and(|state| state.has_ipv4)
}

extern "C" fn path_has_ipv6(path: Id) -> bool {
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .is_some_and(|state| state.has_ipv6)
}

extern "C" fn path_has_dns(path: Id) -> bool {
    paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .is_some_and(|state| state.has_dns)
}

extern "C" fn path_is_equal(first: Id, second: Id) -> bool {
    if first == 0 || second == 0 {
        return false;
    }
    if first == second {
        return true;
    }
    let table = paths().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (Some(left), Some(right)) = (table.get(&first), table.get(&second)) else {
        return false;
    };
    left.status == right.status
        && left.interfaces == right.interfaces
        && left.has_ipv4 == right.has_ipv4
        && left.has_ipv6 == right.has_ipv6
        && left.has_dns == right.has_dns
        && left.is_expensive == right.is_expensive
        && left.local_address == right.local_address
        && left.remote_address == right.remote_address
}

extern "C" fn path_copy_effective_local_endpoint(path: Id) -> Id {
    let endpoint = paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .map_or(0, |state| state.effective_local);
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    endpoint
}

extern "C" fn path_copy_effective_remote_endpoint(path: Id) -> Id {
    let endpoint = paths()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&path)
        .map_or(0, |state| state.effective_remote);
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    endpoint
}

extern "C" fn path_monitor_create() -> Id {
    allocate_monitor(None)
}

extern "C" fn path_monitor_create_with_type(required_interface_type: i32) -> Id {
    allocate_monitor(Some(required_interface_type))
}

extern "C" fn path_monitor_set_queue(monitor: Id, queue: usize) {
    let mut queue = (queue != 0).then(|| Arc::new(Queue(counted::retain(queue))));
    if let Some(state) = monitors()
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .get_mut(&monitor)
    {
        if !state.started && !state.cancelled {
            std::mem::swap(&mut state.queue, &mut queue);
        }
    }
}

extern "C" fn path_monitor_set_update_handler(monitor: Id, update_handler: usize) {
    let mut handler = (update_handler != 0).then(|| Arc::new(Handler(copy_block(update_handler))));
    if let Some(state) = monitors()
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .get_mut(&monitor)
    {
        if !state.cancelled {
            std::mem::swap(&mut state.update_handler, &mut handler);
            state.last = None;
        }
    }
    post_update(monitor, connectivity::current());
}

extern "C" fn path_monitor_start(monitor: Id) {
    if let Some(state) = monitors()
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .get_mut(&monitor)
    {
        if !state.cancelled {
            state.started = true;
        }
    }
    post_update(monitor, connectivity::current());
}

#[cfg(target_os = "android")]
pub(in crate::apple::services) fn changed(path: Path) {
    let ids: Vec<_> = monitors()
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .keys()
        .copied()
        .collect();
    for monitor in ids {
        post_update(monitor, path);
    }
}

fn post_update(monitor: Id, path: Path) {
    let (queue, expected, required, path) = {
        let mut table = monitors().lock().unwrap_or_else(|closed| closed.into_inner());
        let Some(state) = table
            .get_mut(&monitor)
            .filter(|state| state.started && !state.cancelled)
        else {
            return;
        };
        let Some(handler) = state.update_handler.clone() else {
            return;
        };
        let path = matching_path(state.required_interface_type, path);
        if state.last == Some(path) || counted::try_retain_live(monitor) != Some(true) {
            return;
        }
        state.last = Some(path);
        (state.queue.clone(), handler, state.required_interface_type, path)
    };
    dispatch_closure(queue.as_ref().map_or(0, |queue| queue.0), move || {
        let still_active = monitors()
            .lock()
            .unwrap_or_else(|closed| closed.into_inner())
            .get(&monitor)
            .and_then(|state| state.update_handler.as_ref())
            .is_some_and(|handler| Arc::ptr_eq(handler, &expected));
        if still_active {
            let path = create_monitor_path(required, path);
            let handler = expected.0;
            let invoke: extern "C" fn(usize, Id) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, path);
            counted::release(path);
        }
        counted::release(monitor);
    });
}

extern "C" fn path_monitor_cancel(monitor: Id) {
    let previous = {
        let mut table = monitors().lock().unwrap_or_else(|closed| closed.into_inner());
        let Some(state) = table.get_mut(&monitor) else { return };
        state.cancelled = true;
        (state.queue.take(), state.update_handler.take())
    };
    drop(previous);
}
