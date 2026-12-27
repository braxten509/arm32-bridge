//! CoreFoundation `CFError` and `CFUUID` C bridges over `NSError` and `NSUUID`.
//!
//! Used by `super::register` at startup to expose all 9 `CFError*` and 4 remaining `CFUUID*`
//! functions (complementing `services::extras::uuids`).
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: UUID layout constants and constant-UUID cache, `register`, `CFError*`
//! entry points, and `CFUUID*` entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const UUID_BYTE_COUNT: usize = 16;
const UUID_PAYLOAD_OFFSET: usize = 8;

static ERROR_TYPE_ID: OnceLock<usize> = OnceLock::new();
static UUID_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn constant_uuids() -> &'static Mutex<HashMap<[u8; UUID_BYTE_COUNT], Id>> {
    static TABLE: OnceLock<Mutex<HashMap<[u8; UUID_BYTE_COUNT], Id>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 9 `CFError*` and 4 remaining `CFUUID*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let error_class = runtime::class_named("NSError");
    if error_class != 0 {
        ERROR_TYPE_ID.set(type_ids::register(error_class)).ok();
    }
    let uuid_class = runtime::class_named("NSUUID");
    if uuid_class != 0 {
        UUID_TYPE_ID.set(type_ids::register(uuid_class)).ok();
    }

    registry.function("CFErrorCopyDescription", cf_error_copy_description as usize);
    registry.function("CFErrorCopyFailureReason", cf_error_copy_failure_reason as usize);
    registry.function(
        "CFErrorCopyRecoverySuggestion",
        cf_error_copy_recovery_suggestion as usize,
    );
    registry.function("CFErrorCopyUserInfo", cf_error_copy_user_info as usize);
    registry.function("CFErrorCreate", cf_error_create as usize);
    registry.function(
        "CFErrorCreateWithUserInfoKeysAndValues",
        cf_error_create_with_keys_and_values as usize,
    );
    registry.function("CFErrorGetCode", cf_error_get_code as usize);
    registry.function("CFErrorGetDomain", cf_error_get_domain as usize);
    registry.function("CFErrorGetTypeID", cf_error_get_type_id as usize);

    registry.function("CFUUIDCreateFromUUIDBytes", cf_uuid_create_from_bytes as usize);
    registry.function("CFUUIDCreateWithBytes", cf_uuid_create_with_bytes as usize);
    registry.function(
        "CFUUIDGetConstantUUIDWithBytes",
        cf_uuid_get_constant_with_bytes as usize,
    );
    registry.function("CFUUIDGetTypeID", cf_uuid_get_type_id as usize);
}

fn make_uuid_with_bytes(bytes: [u8; UUID_BYTE_COUNT]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSUUID"));
    unsafe { *((object + UUID_PAYLOAD_OFFSET) as *mut [u8; UUID_BYTE_COUNT]) = bytes };
    object
}

extern "C" fn cf_error_get_type_id() -> usize {
    *ERROR_TYPE_ID.get().unwrap_or(&0)
}

/// The error is the caller's to release, as everything a `Create` call gives.
extern "C" fn cf_error_create(_allocator: usize, domain: Id, code: isize, user_info: Id) -> Id {
    counted::retain(runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[domain, code as usize, user_info],
    ))
}

extern "C" fn cf_error_create_with_keys_and_values(
    _allocator: usize,
    domain: Id,
    code: isize,
    keys: *const Id,
    values: *const Id,
    count: isize,
) -> Id {
    let user_info = if keys.is_null() || values.is_null() || count <= 0 {
        0
    } else {
        let pairs: Vec<(Id, Id)> = (0..count as usize)
            .map(|index| unsafe { (*keys.add(index), *values.add(index)) })
            .collect();
        collections::dictionary_from(&pairs)
    };
    let error = cf_error_create(0, domain, code, user_info);
    // The error holds the dictionary now.
    counted::release(user_info);
    error
}

extern "C" fn cf_error_get_domain(error: Id) -> Id {
    if error == 0 {
        0
    } else {
        runtime::send(error, "domain", &[])
    }
}

extern "C" fn cf_error_get_code(error: Id) -> isize {
    if error == 0 {
        0
    } else {
        runtime::send(error, "code", &[]) as isize
    }
}

extern "C" fn cf_error_copy_user_info(error: Id) -> Id {
    if error == 0 {
        return collections::dictionary_from(&[]);
    }
    let info = runtime::send(error, "userInfo", &[]);
    if info == 0 {
        collections::dictionary_from(&[])
    } else {
        collections::dictionary_from(&collections::dictionary_pairs(info))
    }
}

extern "C" fn cf_error_copy_description(error: Id) -> Id {
    if error == 0 {
        return 0;
    }
    let text = runtime::send(error, "localizedDescription", &[]);
    if text == 0 {
        0
    } else {
        string::make(&string::get(text))
    }
}

extern "C" fn cf_error_copy_failure_reason(error: Id) -> Id {
    if error == 0 {
        return 0;
    }
    let text = runtime::send(error, "localizedFailureReason", &[]);
    if text == 0 {
        0
    } else {
        string::make(&string::get(text))
    }
}

extern "C" fn cf_error_copy_recovery_suggestion(error: Id) -> Id {
    if error == 0 {
        return 0;
    }
    let text = runtime::send(error, "localizedRecoverySuggestion", &[]);
    if text == 0 {
        0
    } else {
        string::make(&string::get(text))
    }
}

extern "C" fn cf_uuid_get_type_id() -> usize {
    *UUID_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_uuid_create_from_bytes(_allocator: usize, bytes: extras::UuidBytes) -> Id {
    let raw: [u8; UUID_BYTE_COUNT] = unsafe { std::mem::transmute(bytes) };
    make_uuid_with_bytes(raw)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn cf_uuid_create_with_bytes(
    _allocator: usize,
    byte0: u8,
    byte1: u8,
    byte2: u8,
    byte3: u8,
    byte4: u8,
    byte5: u8,
    byte6: u8,
    byte7: u8,
    byte8: u8,
    byte9: u8,
    byte10: u8,
    byte11: u8,
    byte12: u8,
    byte13: u8,
    byte14: u8,
    byte15: u8,
) -> Id {
    make_uuid_with_bytes([
        byte0, byte1, byte2, byte3, byte4, byte5, byte6, byte7, byte8, byte9, byte10, byte11, byte12, byte13, byte14,
        byte15,
    ])
}

#[allow(clippy::too_many_arguments)]
extern "C" fn cf_uuid_get_constant_with_bytes(
    _allocator: usize,
    byte0: u8,
    byte1: u8,
    byte2: u8,
    byte3: u8,
    byte4: u8,
    byte5: u8,
    byte6: u8,
    byte7: u8,
    byte8: u8,
    byte9: u8,
    byte10: u8,
    byte11: u8,
    byte12: u8,
    byte13: u8,
    byte14: u8,
    byte15: u8,
) -> Id {
    let key = [
        byte0, byte1, byte2, byte3, byte4, byte5, byte6, byte7, byte8, byte9, byte10, byte11, byte12, byte13, byte14,
        byte15,
    ];
    let mut table = constant_uuids().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *table.entry(key).or_insert_with(|| make_uuid_with_bytes(key))
}
