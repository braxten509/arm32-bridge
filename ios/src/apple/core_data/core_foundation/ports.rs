//! CoreFoundation `CFMachPort` and `CFMessagePort` wrappers with local-to-remote dispatch.
//!
//! Used by `super::register` at startup, `super::file_security` (`CFPortContext`), and the
//! 32-bit bridge. Supports real in-process `CFMessagePortSendRequest` between named local and
//! remote message ports.
//!
//! Uses `super::run_loop_sources`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: status constants, `CFPortContext`, port state tables, `register`,
//! `CFMachPort*` C entry points, and `CFMessagePort*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::run_loop_sources::{create_simple_source, create_version1_source};
use crate::apple::core_data::string;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach;
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const MESSAGE_PORT_SUCCESS: i32 = 0;
const MESSAGE_PORT_IS_INVALID: i32 = -3;

/// Shared C ABI layout of `CFMachPortContext`, `CFMessagePortContext`, and `CFFileDescriptorContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFPortContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

struct MachPortState {
    port: u32,
    callout: Option<extern "C" fn(Id, *mut u8, isize, usize)>,
    invalidation: Option<extern "C" fn(Id, usize)>,
    context: CFPortContext,
    valid: bool,
}

struct MessagePortState {
    name: Option<String>,
    remote: bool,
    callout: Option<extern "C" fn(Id, i32, Id, usize) -> Id>,
    invalidation: Option<extern "C" fn(Id, usize)>,
    context: CFPortContext,
    dispatch_queue: usize,
    valid: bool,
}

static MACH_PORT_CLASS: OnceLock<Class> = OnceLock::new();
static MACH_PORT_TYPE_ID: OnceLock<usize> = OnceLock::new();
static MESSAGE_PORT_CLASS: OnceLock<Class> = OnceLock::new();
static MESSAGE_PORT_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn mach_ports() -> &'static Mutex<HashMap<Id, MachPortState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, MachPortState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn message_ports() -> &'static Mutex<HashMap<Id, MessagePortState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, MessagePortState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn named_local_ports() -> &'static Mutex<HashMap<String, Id>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Id>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFMachPort`, `__CFMessagePort`, and all 24 port C functions.
pub(super) fn register(registry: &mut Registry) {
    let mach_class = object::define_class("__CFMachPort", "NSObject", OBJECT_INSTANCE_SIZE);
    MACH_PORT_CLASS.set(mach_class).ok();
    MACH_PORT_TYPE_ID.set(type_ids::bind_counted_class(mach_class)).ok();

    let message_class = object::define_class("__CFMessagePort", "NSObject", OBJECT_INSTANCE_SIZE);
    MESSAGE_PORT_CLASS.set(message_class).ok();
    MESSAGE_PORT_TYPE_ID
        .set(type_ids::bind_counted_class(message_class))
        .ok();

    registry.function("CFMachPortCreate", cf_mach_port_create as usize);
    registry.function("CFMachPortCreateRunLoopSource", cf_mach_port_create_source as usize);
    registry.function("CFMachPortCreateWithPort", cf_mach_port_create_with_port as usize);
    registry.function("CFMachPortGetContext", cf_mach_port_get_context as usize);
    registry.function(
        "CFMachPortGetInvalidationCallBack",
        cf_mach_port_get_invalidation as usize,
    );
    registry.function("CFMachPortGetPort", cf_mach_port_get_port as usize);
    registry.function("CFMachPortGetTypeID", cf_mach_port_get_type_id as usize);
    registry.function("CFMachPortInvalidate", cf_mach_port_invalidate as usize);
    registry.function("CFMachPortIsValid", cf_mach_port_is_valid as usize);
    registry.function(
        "CFMachPortSetInvalidationCallBack",
        cf_mach_port_set_invalidation as usize,
    );

    registry.function("CFMessagePortCreateLocal", cf_message_port_create_local as usize);
    registry.function("CFMessagePortCreateRemote", cf_message_port_create_remote as usize);
    registry.function(
        "CFMessagePortCreateRunLoopSource",
        cf_message_port_create_source as usize,
    );
    registry.function("CFMessagePortGetContext", cf_message_port_get_context as usize);
    registry.function(
        "CFMessagePortGetInvalidationCallBack",
        cf_message_port_get_invalidation as usize,
    );
    registry.function("CFMessagePortGetName", cf_message_port_get_name as usize);
    registry.function("CFMessagePortGetTypeID", cf_message_port_get_type_id as usize);
    registry.function("CFMessagePortInvalidate", cf_message_port_invalidate as usize);
    registry.function("CFMessagePortIsRemote", cf_message_port_is_remote as usize);
    registry.function("CFMessagePortIsValid", cf_message_port_is_valid as usize);
    registry.function("CFMessagePortSendRequest", cf_message_port_send_request as usize);
    registry.function(
        "CFMessagePortSetDispatchQueue",
        cf_message_port_set_dispatch_queue as usize,
    );
    registry.function(
        "CFMessagePortSetInvalidationCallBack",
        cf_message_port_set_invalidation as usize,
    );
    registry.function("CFMessagePortSetName", cf_message_port_set_name as usize);
}

pub(super) fn retain_port_context(context: *const CFPortContext) -> CFPortContext {
    let mut stored = if context.is_null() {
        CFPortContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    stored
}

fn clean_up_mach_port(object_id: Id) {
    let removed = mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        let _ = state.callout;
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_message_port(object_id: Id) {
    let removed = message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if !state.remote {
            if let Some(name) = state.name {
                let mut registry = named_local_ports()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if registry.get(&name).copied() == Some(object_id) {
                    registry.remove(&name);
                }
            }
        }
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_mach_port_get_type_id() -> usize {
    *MACH_PORT_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_mach_port_create_with_port(
    _allocator: usize,
    port: u32,
    callout: Option<extern "C" fn(Id, *mut u8, isize, usize)>,
    context: *const CFPortContext,
    should_free_info: *mut bool,
) -> Id {
    if !should_free_info.is_null() {
        unsafe { *should_free_info = false };
    }
    let Some(&class) = MACH_PORT_CLASS.get() else {
        return 0;
    };
    let stored = retain_port_context(context);
    let object_id = runtime::alloc_instance(class);
    mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            MachPortState {
                port,
                callout,
                invalidation: None,
                context: stored,
                valid: true,
            },
        );
    counted::track(object_id, clean_up_mach_port);
    object_id
}

extern "C" fn cf_mach_port_create(
    allocator: usize,
    callout: Option<extern "C" fn(Id, *mut u8, isize, usize)>,
    context: *const CFPortContext,
    should_free_info: *mut bool,
) -> Id {
    let port = mach::allocate_send_port();
    cf_mach_port_create_with_port(allocator, port, callout, context, should_free_info)
}

extern "C" fn cf_mach_port_retain_info(info: usize) -> usize {
    counted::retain(info)
}

extern "C" fn cf_mach_port_release_info(info: usize) {
    counted::release(info);
}

extern "C" fn cf_mach_port_perform(message: *mut u8, size: isize, _allocator: usize, info: usize) -> *mut u8 {
    let dispatch = {
        let table = mach_ports().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get(&info)
            .filter(|state| state.valid)
            .map(|state| (state.callout, state.context.info))
    };
    if let Some((Some(callout), context_info)) = dispatch {
        callout(info, message, size, context_info);
    }
    std::ptr::null_mut()
}

extern "C" fn cf_mach_port_create_source(_allocator: usize, port: Id, order: isize) -> Id {
    if port == 0 {
        return 0;
    }
    create_version1_source(
        order,
        port,
        Some(cf_mach_port_retain_info),
        Some(cf_mach_port_release_info),
        Some(cf_mach_port_get_port),
        Some(cf_mach_port_perform),
    )
}

extern "C" fn cf_mach_port_get_context(port: Id, context: *mut CFPortContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_mach_port_get_port(port: Id) -> u32 {
    mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .map_or(0, |state| state.port)
}

extern "C" fn cf_mach_port_get_invalidation(port: Id) -> Option<extern "C" fn(Id, usize)> {
    mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .and_then(|state| state.invalidation)
}

extern "C" fn cf_mach_port_set_invalidation(port: Id, callout: Option<extern "C" fn(Id, usize)>) {
    if let Some(state) = mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&port)
    {
        state.invalidation = callout;
    }
}

extern "C" fn cf_mach_port_is_valid(port: Id) -> bool {
    mach_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .is_some_and(|state| state.valid)
}

extern "C" fn cf_mach_port_invalidate(port: Id) {
    let callback = {
        let mut table = mach_ports().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&port).and_then(|state| {
            let was_valid = std::mem::replace(&mut state.valid, false);
            was_valid.then_some((state.invalidation, state.context.info))
        })
    };
    if let Some((Some(invalidation), info)) = callback {
        invalidation(port, info);
    }
}

extern "C" fn cf_message_port_get_type_id() -> usize {
    *MESSAGE_PORT_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_message_port_create_local(
    _allocator: usize,
    name: Id,
    callout: Option<extern "C" fn(Id, i32, Id, usize) -> Id>,
    context: *const CFPortContext,
    should_free_info: *mut bool,
) -> Id {
    if !should_free_info.is_null() {
        unsafe { *should_free_info = false };
    }
    let Some(&class) = MESSAGE_PORT_CLASS.get() else {
        return 0;
    };
    let port_name = (name != 0).then(|| string::get(name));
    if let Some(ref key) = port_name {
        if named_local_ports()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(key)
        {
            if !should_free_info.is_null() {
                unsafe { *should_free_info = true };
            }
            return 0;
        }
    }
    let stored = retain_port_context(context);
    let object_id = runtime::alloc_instance(class);
    message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            MessagePortState {
                name: port_name.clone(),
                remote: false,
                callout,
                invalidation: None,
                context: stored,
                dispatch_queue: 0,
                valid: true,
            },
        );
    if let Some(key) = port_name {
        named_local_ports()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, object_id);
    }
    counted::track(object_id, clean_up_message_port);
    object_id
}

extern "C" fn cf_message_port_create_remote(_allocator: usize, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let key = string::get(name);
    let exists = named_local_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&key);
    if !exists {
        return 0;
    }
    let Some(&class) = MESSAGE_PORT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            MessagePortState {
                name: Some(key),
                remote: true,
                callout: None,
                invalidation: None,
                context: CFPortContext::default(),
                dispatch_queue: 0,
                valid: true,
            },
        );
    counted::track(object_id, clean_up_message_port);
    object_id
}

extern "C" fn cf_message_port_create_source(_allocator: usize, local: Id, order: isize) -> Id {
    if local == 0 {
        return 0;
    }
    create_simple_source(order, local, None)
}

extern "C" fn cf_message_port_get_context(port: Id, context: *mut CFPortContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_message_port_get_invalidation(port: Id) -> Option<extern "C" fn(Id, usize)> {
    message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .and_then(|state| state.invalidation)
}

extern "C" fn cf_message_port_set_invalidation(port: Id, callout: Option<extern "C" fn(Id, usize)>) {
    if let Some(state) = message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&port)
    {
        state.invalidation = callout;
    }
}

extern "C" fn cf_message_port_get_name(port: Id) -> Id {
    message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .and_then(|state| state.name.as_deref())
        .map_or(0, string::make)
}

extern "C" fn cf_message_port_set_name(port: Id, new_name: Id) -> bool {
    if port == 0 || new_name == 0 {
        return false;
    }
    let next = string::get(new_name);
    let mut table = message_ports().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&port) else {
        return false;
    };
    if state.remote {
        return false;
    }
    let mut names = named_local_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if names.contains_key(&next) {
        return false;
    }
    if let Some(old) = state.name.take() {
        names.remove(&old);
    }
    names.insert(next.clone(), port);
    state.name = Some(next);
    true
}

extern "C" fn cf_message_port_is_remote(port: Id) -> bool {
    message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .is_some_and(|state| state.remote)
}

extern "C" fn cf_message_port_is_valid(port: Id) -> bool {
    message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .is_some_and(|state| state.valid)
}

extern "C" fn cf_message_port_invalidate(port: Id) {
    let info = {
        let mut table = message_ports().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&port).and_then(|state| {
            let was_valid = std::mem::replace(&mut state.valid, false);
            if !state.remote {
                if let Some(ref name) = state.name {
                    named_local_ports()
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .remove(name);
                }
            }
            was_valid.then_some((state.invalidation, state.context.info))
        })
    };
    if let Some((Some(invalidation), context_info)) = info {
        invalidation(port, context_info);
    }
}

extern "C" fn cf_message_port_set_dispatch_queue(port: Id, queue: usize) {
    if let Some(state) = message_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&port)
    {
        state.dispatch_queue = queue;
    }
}

extern "C" fn cf_message_port_send_request(
    remote: Id,
    message_id: i32,
    payload: Id,
    _send_timeout: f64,
    _receive_timeout: f64,
    _reply_mode: Id,
    return_data_out: *mut Id,
) -> i32 {
    let target_name = {
        let table = message_ports().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&remote).filter(|state| state.valid) else {
            return MESSAGE_PORT_IS_INVALID;
        };
        state.name.clone()
    };
    let Some(name) = target_name else {
        return MESSAGE_PORT_IS_INVALID;
    };
    let local_id = named_local_ports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&name)
        .copied();
    let Some(local_id) = local_id else {
        return MESSAGE_PORT_IS_INVALID;
    };
    let dispatch = {
        let table = message_ports().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get(&local_id)
            .filter(|state| state.valid)
            .map(|state| (state.callout, state.context.info))
    };
    let Some((callout, info)) = dispatch else {
        return MESSAGE_PORT_IS_INVALID;
    };
    let reply = callout.map_or(0, |callback| callback(local_id, message_id, payload, info));
    if !return_data_out.is_null() {
        unsafe { *return_data_out = reply };
    }
    MESSAGE_PORT_SUCCESS
}
