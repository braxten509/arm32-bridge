//! CoreFoundation `CFFileDescriptor` and `CFFileSecurity` object wrappers.
//!
//! Used by `super::register` at startup to expose all 9 `CFFileDescriptor*` and all 16
//! `CFFileSecurity*` C functions with reference-counted cleanup and close-on-invalidate, and the
//! `NSFileSecurity` class, which is the same object as `CFFileSecurity`.
//!
//! Uses `super::ports`, `super::run_loop_sources`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: clear-mask constants, state tables, `register`, cleanup helpers,
//! `CFFileDescriptor*` entry points, `CFFileSecurity*` entry points, and `NSFileSecurity` methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::ports::{retain_port_context, CFPortContext};
use super::run_loop_sources::create_simple_source;
use crate::apple::core_data::string;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const INVALID_NATIVE_FD: i32 = -1;
const FILE_SECURITY_CLEAR_OWNER: usize = 1 << 0;
const FILE_SECURITY_CLEAR_GROUP: usize = 1 << 1;
const FILE_SECURITY_CLEAR_MODE: usize = 1 << 2;
const FILE_SECURITY_CLEAR_OWNER_UUID: usize = 1 << 3;
const FILE_SECURITY_CLEAR_GROUP_UUID: usize = 1 << 4;
const FILE_SECURITY_CLEAR_ACL: usize = 1 << 5;

struct FileDescriptorState {
    descriptor: i32,
    close_on_invalidate: bool,
    callout: Option<extern "C" fn(Id, usize, usize)>,
    context: CFPortContext,
    enabled_callbacks: usize,
    valid: bool,
}

#[derive(Clone, Default)]
struct FileSecurityState {
    owner: Option<u32>,
    group: Option<u32>,
    mode: Option<u16>,
    owner_uuid: Option<Id>,
    group_uuid: Option<Id>,
    access_control_list: Option<usize>,
}

static FILE_DESCRIPTOR_CLASS: OnceLock<Class> = OnceLock::new();
static FILE_DESCRIPTOR_TYPE_ID: OnceLock<usize> = OnceLock::new();
static FILE_SECURITY_CLASS: OnceLock<Class> = OnceLock::new();
static FILE_SECURITY_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn file_descriptors() -> &'static Mutex<HashMap<Id, FileDescriptorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, FileDescriptorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_securities() -> &'static Mutex<HashMap<Id, FileSecurityState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, FileSecurityState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFFileDescriptor`, `NSFileSecurity`, and all 25 C functions.
pub(super) fn register(registry: &mut Registry) {
    let fd_class = object::define_class("__CFFileDescriptor", "NSObject", OBJECT_INSTANCE_SIZE);
    FILE_DESCRIPTOR_CLASS.set(fd_class).ok();
    FILE_DESCRIPTOR_TYPE_ID.set(type_ids::bind_counted_class(fd_class)).ok();

    let security_class = object::define_class("NSFileSecurity", "NSObject", OBJECT_INSTANCE_SIZE);
    FILE_SECURITY_CLASS.set(security_class).ok();
    FILE_SECURITY_TYPE_ID
        .set(type_ids::bind_counted_class(security_class))
        .ok();
    object::class_methods(
        security_class,
        &[("supportsSecureCoding", supports_secure_coding as usize)],
    );
    object::methods(
        security_class,
        &[
            ("init", ns_file_security_init as usize),
            ("copyWithZone:", ns_file_security_copy as usize),
            ("isEqual:", ns_file_security_equals as usize),
            ("hash", ns_file_security_hash as usize),
            ("description", ns_file_security_description as usize),
            ("encodeWithCoder:", ns_file_security_encode as usize),
            ("initWithCoder:", ns_file_security_decode as usize),
        ],
    );

    registry.function("CFFileDescriptorCreate", cf_file_descriptor_create as usize);
    registry.function(
        "CFFileDescriptorCreateRunLoopSource",
        cf_file_descriptor_create_source as usize,
    );
    registry.function(
        "CFFileDescriptorDisableCallBacks",
        cf_file_descriptor_disable_callbacks as usize,
    );
    registry.function(
        "CFFileDescriptorEnableCallBacks",
        cf_file_descriptor_enable_callbacks as usize,
    );
    registry.function("CFFileDescriptorGetContext", cf_file_descriptor_get_context as usize);
    registry.function(
        "CFFileDescriptorGetNativeDescriptor",
        cf_file_descriptor_get_native as usize,
    );
    registry.function("CFFileDescriptorGetTypeID", cf_file_descriptor_get_type_id as usize);
    registry.function("CFFileDescriptorInvalidate", cf_file_descriptor_invalidate as usize);
    registry.function("CFFileDescriptorIsValid", cf_file_descriptor_is_valid as usize);

    registry.function("CFFileSecurityClearProperties", cf_file_security_clear as usize);
    registry.function(
        "CFFileSecurityCopyAccessControlList",
        cf_file_security_copy_acl as usize,
    );
    registry.function("CFFileSecurityCopyGroupUUID", cf_file_security_copy_group_uuid as usize);
    registry.function("CFFileSecurityCopyOwnerUUID", cf_file_security_copy_owner_uuid as usize);
    registry.function("CFFileSecurityCreate", cf_file_security_create as usize);
    registry.function("CFFileSecurityCreateCopy", cf_file_security_create_copy as usize);
    registry.function("CFFileSecurityGetGroup", cf_file_security_get_group as usize);
    registry.function("CFFileSecurityGetMode", cf_file_security_get_mode as usize);
    registry.function("CFFileSecurityGetOwner", cf_file_security_get_owner as usize);
    registry.function("CFFileSecurityGetTypeID", cf_file_security_get_type_id as usize);
    registry.function("CFFileSecuritySetAccessControlList", cf_file_security_set_acl as usize);
    registry.function("CFFileSecuritySetGroup", cf_file_security_set_group as usize);
    registry.function("CFFileSecuritySetGroupUUID", cf_file_security_set_group_uuid as usize);
    registry.function("CFFileSecuritySetMode", cf_file_security_set_mode as usize);
    registry.function("CFFileSecuritySetOwner", cf_file_security_set_owner as usize);
    registry.function("CFFileSecuritySetOwnerUUID", cf_file_security_set_owner_uuid as usize);
}

fn clean_up_file_descriptor(object_id: Id) {
    let removed = file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.valid && state.close_on_invalidate && state.descriptor >= 0 {
            unsafe { libc::close(state.descriptor) };
        }
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_file_security(object_id: Id) {
    let removed = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if let Some(uuid) = state.owner_uuid {
            counted::release(uuid);
        }
        if let Some(uuid) = state.group_uuid {
            counted::release(uuid);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_file_descriptor_get_type_id() -> usize {
    *FILE_DESCRIPTOR_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_file_descriptor_create(
    _allocator: usize,
    descriptor: i32,
    close_on_invalidate: bool,
    callout: Option<extern "C" fn(Id, usize, usize)>,
    context: *const CFPortContext,
) -> Id {
    if descriptor < 0 {
        return 0;
    }
    let Some(&class) = FILE_DESCRIPTOR_CLASS.get() else {
        return 0;
    };
    let stored = retain_port_context(context);
    let object_id = runtime::alloc_instance(class);
    file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            FileDescriptorState {
                descriptor,
                close_on_invalidate,
                callout,
                context: stored,
                enabled_callbacks: 0,
                valid: true,
            },
        );
    counted::track(object_id, clean_up_file_descriptor);
    object_id
}

extern "C" fn cf_file_descriptor_create_source(_allocator: usize, descriptor: Id, order: isize) -> Id {
    if descriptor == 0 {
        return 0;
    }
    create_simple_source(order, descriptor, None)
}

extern "C" fn cf_file_descriptor_enable_callbacks(descriptor: Id, callback_types: usize) {
    if let Some(state) = file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&descriptor)
    {
        state.enabled_callbacks |= callback_types;
        let _ = state.callout;
    }
}

extern "C" fn cf_file_descriptor_disable_callbacks(descriptor: Id, callback_types: usize) {
    if let Some(state) = file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&descriptor)
    {
        state.enabled_callbacks &= !callback_types;
    }
}

extern "C" fn cf_file_descriptor_get_context(descriptor: Id, context: *mut CFPortContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_file_descriptor_get_native(descriptor: Id) -> i32 {
    file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .filter(|state| state.valid)
        .map_or(INVALID_NATIVE_FD, |state| state.descriptor)
}

extern "C" fn cf_file_descriptor_invalidate(descriptor: Id) {
    let to_close = {
        let mut table = file_descriptors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&descriptor).and_then(|state| {
            let was_valid = std::mem::replace(&mut state.valid, false);
            (was_valid && state.close_on_invalidate && state.descriptor >= 0).then_some(state.descriptor)
        })
    };
    if let Some(native_fd) = to_close {
        unsafe { libc::close(native_fd) };
    }
}

extern "C" fn cf_file_descriptor_is_valid(descriptor: Id) -> bool {
    file_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .is_some_and(|state| state.valid)
}

extern "C" fn cf_file_security_get_type_id() -> usize {
    *FILE_SECURITY_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_file_security_create(_allocator: usize) -> Id {
    let Some(&class) = FILE_SECURITY_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, FileSecurityState::default());
    counted::track(object_id, clean_up_file_security);
    object_id
}

extern "C" fn cf_file_security_create_copy(_allocator: usize, security: Id) -> Id {
    let snapshot = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .cloned();
    let Some(state) = snapshot else {
        return 0;
    };
    if let Some(uuid) = state.owner_uuid {
        counted::retain(uuid);
    }
    if let Some(uuid) = state.group_uuid {
        counted::retain(uuid);
    }
    let Some(&class) = FILE_SECURITY_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_file_security);
    object_id
}

extern "C" fn cf_file_security_clear(security: Id, mask: usize) -> bool {
    let mut table = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&security) else {
        return false;
    };
    if mask & FILE_SECURITY_CLEAR_OWNER != 0 {
        state.owner = None;
    }
    if mask & FILE_SECURITY_CLEAR_GROUP != 0 {
        state.group = None;
    }
    if mask & FILE_SECURITY_CLEAR_MODE != 0 {
        state.mode = None;
    }
    if mask & FILE_SECURITY_CLEAR_OWNER_UUID != 0 {
        if let Some(uuid) = state.owner_uuid.take() {
            counted::release(uuid);
        }
    }
    if mask & FILE_SECURITY_CLEAR_GROUP_UUID != 0 {
        if let Some(uuid) = state.group_uuid.take() {
            counted::release(uuid);
        }
    }
    if mask & FILE_SECURITY_CLEAR_ACL != 0 {
        state.access_control_list = None;
    }
    true
}

extern "C" fn cf_file_security_get_owner(security: Id, owner_out: *mut u32) -> bool {
    let value = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .and_then(|state| state.owner);
    if let Some(owner) = value {
        if !owner_out.is_null() {
            unsafe { *owner_out = owner };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_set_owner(security: Id, owner: u32) -> bool {
    if let Some(state) = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&security)
    {
        state.owner = Some(owner);
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_get_group(security: Id, group_out: *mut u32) -> bool {
    let value = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .and_then(|state| state.group);
    if let Some(group) = value {
        if !group_out.is_null() {
            unsafe { *group_out = group };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_set_group(security: Id, group: u32) -> bool {
    if let Some(state) = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&security)
    {
        state.group = Some(group);
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_get_mode(security: Id, mode_out: *mut u16) -> bool {
    let value = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .and_then(|state| state.mode);
    if let Some(mode) = value {
        if !mode_out.is_null() {
            unsafe { *mode_out = mode };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_set_mode(security: Id, mode: u16) -> bool {
    if let Some(state) = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&security)
    {
        state.mode = Some(mode);
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_copy_owner_uuid(security: Id, uuid_out: *mut Id) -> bool {
    let value = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .and_then(|state| state.owner_uuid);
    if let Some(uuid) = value {
        counted::retain(uuid);
        if !uuid_out.is_null() {
            unsafe { *uuid_out = uuid };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_set_owner_uuid(security: Id, uuid: Id) -> bool {
    let mut table = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&security) else {
        return false;
    };
    if uuid != 0 {
        counted::retain(uuid);
    }
    if let Some(old) = state.owner_uuid.replace(uuid) {
        counted::release(old);
    }
    true
}

extern "C" fn cf_file_security_copy_group_uuid(security: Id, uuid_out: *mut Id) -> bool {
    let value = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .and_then(|state| state.group_uuid);
    if let Some(uuid) = value {
        counted::retain(uuid);
        if !uuid_out.is_null() {
            unsafe { *uuid_out = uuid };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_set_group_uuid(security: Id, uuid: Id) -> bool {
    let mut table = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&security) else {
        return false;
    };
    if uuid != 0 {
        counted::retain(uuid);
    }
    if let Some(old) = state.group_uuid.replace(uuid) {
        counted::release(old);
    }
    true
}

extern "C" fn cf_file_security_copy_acl(security: Id, acl_out: *mut usize) -> bool {
    let value = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .and_then(|state| state.access_control_list);
    if let Some(acl) = value {
        if !acl_out.is_null() {
            unsafe { *acl_out = acl };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_file_security_set_acl(security: Id, acl: usize) -> bool {
    if let Some(state) = file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&security)
    {
        state.access_control_list = Some(acl);
        true
    } else {
        false
    }
}

/// The security of a file with this owner, group and mode; the pool frees it.
pub(crate) fn security_of(owner: u32, group: u32, mode: u16) -> Id {
    let security = cf_file_security_create(0);
    cf_file_security_set_owner(security, owner);
    cf_file_security_set_group(security, group);
    cf_file_security_set_mode(security, mode);
    counted::autorelease(security)
}

/// The mode a security object holds, if it holds one.
pub(crate) fn mode_of(security: Id) -> Option<u16> {
    security_state(security)?.mode
}

/// `NSFileSecurity` is the same object as `CFFileSecurity`; these are its Objective-C methods.
extern "C" fn ns_file_security_init(this: Id, _: Sel) -> Id {
    file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, FileSecurityState::default());
    counted::track(this, clean_up_file_security);
    this
}

extern "C" fn ns_file_security_copy(this: Id, _: Sel, _zone: usize) -> Id {
    cf_file_security_create_copy(0, this)
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn ns_file_security_equals(this: Id, _: Sel, other: Id) -> bool {
    match (security_state(this), security_state(other)) {
        (Some(one), Some(two)) => {
            let same = |one: Option<Id>, two: Option<Id>| match (one, two) {
                (Some(one), Some(two)) => runtime::send(one, "isEqual:", &[two]) & 0xFF != 0,
                (one, two) => one == two,
            };
            (one.owner, one.group, one.mode) == (two.owner, two.group, two.mode)
                && one.access_control_list == two.access_control_list
                && same(one.owner_uuid, two.owner_uuid)
                && same(one.group_uuid, two.group_uuid)
        }
        _ => false,
    }
}

extern "C" fn ns_file_security_hash(this: Id, _: Sel) -> usize {
    let state = security_state(this).unwrap_or_default();
    let [owner, group] = [state.owner, state.group].map(|number| number.unwrap_or(0) as usize);
    owner ^ (group << 16) ^ (usize::from(state.mode.unwrap_or(0)) << 32)
}

extern "C" fn ns_file_security_description(this: Id, _: Sel) -> Id {
    let state = security_state(this).unwrap_or_default();
    let number = |value: Option<u32>| value.map_or("(null)".to_string(), |value| value.to_string());
    let object = |value: Option<Id>| value.map_or("(null)".to_string(), string::describe);
    let list = state.access_control_list.map(|list| format!("{list:#x}"));
    string::hand_out(&format!(
        "<FileSecurity {this:#x}> [{this:#x}] {{FILESEC_OWNER = {}, FILESEC_GROUP = {}, FILESEC_MODE = {}, \
         FILESEC_UUID = {}, FILESEC_GRPUUID = {}, FILESEC_ACL = {}}}",
        number(state.owner),
        number(state.group),
        number(state.mode.map(u32::from)),
        object(state.owner_uuid),
        object(state.group_uuid),
        list.as_deref().unwrap_or("(null)"),
    ))
}

fn security_state(security: Id) -> Option<FileSecurityState> {
    file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&security)
        .cloned()
}

/// Only the properties that were set are written. Access control lists are opaque and not archived.
extern "C" fn ns_file_security_encode(this: Id, _: Sel, coder: Id) {
    let Some(state) = security_state(this) else {
        return;
    };
    let numbers = [
        ("NS.owner", state.owner),
        ("NS.group", state.group),
        ("NS.mode", state.mode.map(u32::from)),
    ];
    for (key, value) in numbers {
        if let Some(value) = value {
            runtime::send(coder, "encodeInteger:forKey:", &[value as usize, string::make(key)]);
        }
    }
    let identifiers = [("NS.ownerUUID", state.owner_uuid), ("NS.groupUUID", state.group_uuid)];
    for (key, value) in identifiers {
        if let Some(value) = value {
            runtime::send(coder, "encodeObject:forKey:", &[value, string::make(key)]);
        }
    }
}

extern "C" fn ns_file_security_decode(this: Id, selector: Sel, coder: Id) -> Id {
    ns_file_security_init(this, selector);
    let number = |key: &str| {
        let key = string::make(key);
        let present = runtime::send(coder, "containsValueForKey:", &[key]) & 0xFF != 0;
        present.then(|| runtime::send(coder, "decodeIntegerForKey:", &[key]) as u32)
    };
    let identifier = |key: &str| {
        let value = runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]);
        (value != 0).then(|| counted::retain(value))
    };
    let state = FileSecurityState {
        owner: number("NS.owner"),
        group: number("NS.group"),
        mode: number("NS.mode").map(|mode| mode as u16),
        owner_uuid: identifier("NS.ownerUUID"),
        group_uuid: identifier("NS.groupUUID"),
        access_control_list: None,
    };
    file_securities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, state);
    this
}
