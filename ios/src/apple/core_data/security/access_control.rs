//! Keychain `SecAccessControlRef` objects and `SecCopyErrorMessageString` error descriptions.
//!
//! Used by `super::register` and `crate::apple::core_data::keychain` so `SecAccessControl`
//! objects store their accessibility protection and flags and persist cleanly under
//! `kSecAttrAccessControl` (`"accc"`).
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::loader::symbols`, and `super::set_cf_error`.
//!
//! Main parts, in order: valid protection constants, `AccessControl` state, public registration
//! and keychain helpers, and C entry points (`SecAccessControlCreateWithFlags`,
//! `SecCopyErrorMessageString`).

use std::sync::OnceLock;

use crate::apple::core_data::{plist, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

use super::{
    set_cf_error, AUTH_FAILED, BUFFER_TOO_SMALL, CERT_EXPIRED, DECODE_ERROR, HOST_MISMATCH, NOT_TRUSTED, PARAM_ERROR,
    SSL_CRYPTO, SUCCESS, VERIFY_FAILED,
};

/// Where a keychain item keeps the flags of its access control, next to `kSecAttrAccessible`.
pub const ACCESS_CONTROL_FLAGS_KEY: &str = "gb_accc_flags";

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

/// All `kSecAttrAccessible*` protection strings Apple accepts in `SecAccessControlCreateWithFlags`.
const VALID_PROTECTIONS: &[&str] = &["ak", "ck", "dk", "akpu", "aku", "cku", "dku"];

/// Additional standard `OSStatus` Security error codes described by `SecCopyErrorMessageString`.
const ERROR_UNIMPLEMENTED: i32 = -4;
const ERROR_IO: i32 = -36;
const ERROR_ALLOCATE: i32 = -108;
const ERROR_USER_CANCELED: i32 = -128;
const ERROR_BAD_REQUEST: i32 = -909;
const ERROR_NOT_AVAILABLE: i32 = -25291;
const ERROR_DUPLICATE_ITEM: i32 = -25299;
const ERROR_ITEM_NOT_FOUND: i32 = -25300;
const ERROR_INTERACTION_NOT_ALLOWED: i32 = -25308;

static ACCESS_CONTROL_CLASS: OnceLock<Class> = OnceLock::new();

struct AccessControl {
    protection: String,
    flags: usize,
}

/// Registers `__SecAccessControl`, `SecAccessControlCreateWithFlags`, and `SecCopyErrorMessageString`.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("__SecAccessControl", "NSObject", INSTANCE_SIZE);
    type_ids::bind_counted_class(class);
    let _ = ACCESS_CONTROL_CLASS.set(class);
    registry.function(
        "SecAccessControlCreateWithFlags",
        sec_access_control_create_with_flags as usize,
    );
    registry.function("SecCopyErrorMessageString", sec_copy_error_message_string as usize);
}

/// Allocates a retained `SecAccessControlRef` for `(protection, flags)`.
pub fn make_access_control(protection: &str, flags: usize) -> Option<Id> {
    let class = *ACCESS_CONTROL_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    let state = AccessControl {
        protection: protection.to_string(),
        flags,
    };
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut AccessControl) = Box::into_raw(Box::new(state)) };
    counted::track(object, cleanup_access_control);
    Some(object)
}

/// Extracts `(protection, flags)` from a `SecAccessControlRef`, or `None` for any other object.
pub fn access_control_parts(object: Id) -> Option<(String, usize)> {
    let class = *ACCESS_CONTROL_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const AccessControl) };
    unsafe { pointer.as_ref().map(|state| (state.protection.clone(), state.flags)) }
}

/// Reports whether a stored keychain item matches a query's `SecAccessControlRef`.
pub fn matches_item(item: &[(String, plist::Value)], wanted: Id) -> bool {
    let Some((protection, flags)) = access_control_parts(wanted) else {
        return false;
    };
    let same_protection = item
        .iter()
        .any(|(key, value)| key == "pdmn" && matches!(value, plist::Value::String(text) if text == &protection));
    let same_flags = item.iter().any(|(key, value)| {
        key == ACCESS_CONTROL_FLAGS_KEY && matches!(value, plist::Value::Integer(stored) if *stored == flags as i64)
    });
    same_protection && same_flags
}

/// Reconstructs a retained `SecAccessControlRef` from a stored keychain item, if present.
pub fn from_item(item: &[(String, plist::Value)]) -> Id {
    let entry = item.iter().find(|(key, _)| key == ACCESS_CONTROL_FLAGS_KEY);
    let Some(plist::Value::Integer(flags)) = entry.map(|(_, value)| value) else {
        return 0;
    };
    let Some(plist::Value::String(protection)) = item.iter().find(|(key, _)| key == "pdmn").map(|(_, value)| value)
    else {
        return 0;
    };
    make_access_control(protection, *flags as usize).unwrap_or(0)
}

/// Creates a `SecAccessControlRef` with the requested protection and flags (`SecAccessControlCreateWithFlags`).
extern "C" fn sec_access_control_create_with_flags(
    _allocator: usize,
    protection: Id,
    flags: usize,
    error_out: *mut Id,
) -> Id {
    if protection == 0 || !string::is_string(protection) {
        set_cf_error(error_out, PARAM_ERROR, "Invalid protection attribute");
        return 0;
    }
    let protection_name = string::get(protection);
    if !VALID_PROTECTIONS.contains(&protection_name.as_str()) {
        set_cf_error(error_out, PARAM_ERROR, "Unsupported protection attribute");
        return 0;
    }
    match make_access_control(&protection_name, flags) {
        Some(object) => object,
        None => {
            set_cf_error(error_out, PARAM_ERROR, "Failed to allocate access control");
            0
        }
    }
}

/// Returns a human-readable retained `CFStringRef` for an `OSStatus` code (`SecCopyErrorMessageString`).
extern "C" fn sec_copy_error_message_string(status: i32, _reserved: usize) -> Id {
    let text = match status {
        SUCCESS => "No error.",
        ERROR_UNIMPLEMENTED => "Function or operation not implemented.",
        ERROR_IO => "I/O error.",
        PARAM_ERROR => "One or more parameters passed to a function were not valid.",
        ERROR_ALLOCATE => "Failed to allocate memory.",
        ERROR_USER_CANCELED => "User canceled the operation.",
        ERROR_BAD_REQUEST => "Bad parameter or invalid state for operation.",
        SSL_CRYPTO => "Underlying cryptographic error.",
        ERROR_NOT_AVAILABLE => "No keychain is available. You may need to restart your computer.",
        AUTH_FAILED => "The user name or passphrase you entered is not correct.",
        ERROR_DUPLICATE_ITEM => "The specified item already exists in the keychain.",
        ERROR_ITEM_NOT_FOUND => "The specified item could not be found in the keychain.",
        BUFFER_TOO_SMALL => "There is not enough memory available to use the specified item.",
        ERROR_INTERACTION_NOT_ALLOWED => "User interaction is not allowed.",
        DECODE_ERROR => "Unable to decode the provided data.",
        HOST_MISMATCH => "The host name does not match the certificate.",
        VERIFY_FAILED => "Signature verification failed.",
        CERT_EXPIRED => "The certificate has expired.",
        NOT_TRUSTED => "The certificate is not trusted.",
        _ => return string::make(&format!("OSStatus {status}")),
    };
    string::make(text)
}

fn cleanup_access_control(object: Id) {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut AccessControl;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if !pointer.is_null() {
            drop(Box::from_raw(pointer));
        }
    }
}
