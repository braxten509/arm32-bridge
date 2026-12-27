//! GSS-API (`<GSS/gssapi.h>`) functions and standard OIDs.
//!
//! Used by `super::services::register`. No Kerberos KDC or GSS mechanism is configured in this
//! runtime, so mechanism operations return `GSS_S_UNAVAILABLE`.
//!
//! Memory, OID, buffer, and status primitives (`gss_release_*`, `gss_oid_equal`,
//! `gss_display_status`, `gss_indicate_mechs`, OID/buffer set helpers, `gss_duplicate_oid`,
//! `gss_oid_to_str`) implement RFC 2744 behavior cleanly.
//!
//! Uses `crate::loader::symbols::{leak, Registry}`. Main parts, in order: RFC 2744 status/OID
//! constants, C ABI types, `register`, working helpers, and unavailable-status fallback.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::Mutex;

use super::gss_tokens::{
    gss_add_buffer_set_member, gss_create_empty_buffer_set, gss_decapsulate_token, gss_encapsulate_token,
    gss_oid_to_string,
};
use crate::loader::symbols::{leak, Registry};

pub(super) const STATUS_COMPLETE: u32 = 0;
pub(super) const STATUS_CALL_INACCESSIBLE_READ: u32 = 1 << 24;
pub(super) const STATUS_CALL_INACCESSIBLE_WRITE: u32 = 2 << 24;
const STATUS_CALL_BAD_STRUCTURE: u32 = 3 << 24;

const STATUS_BAD_MECHANISM: u32 = 1 << 16;
const STATUS_BAD_NAME: u32 = 2 << 16;
const STATUS_BAD_NAMETYPE: u32 = 3 << 16;
const STATUS_BAD_BINDINGS: u32 = 4 << 16;
const STATUS_BAD_STATUS: u32 = 5 << 16;
const STATUS_BAD_SIGNATURE: u32 = 6 << 16;
const STATUS_NO_CREDENTIAL: u32 = 7 << 16;
const STATUS_NO_CONTEXT: u32 = 8 << 16;
pub(super) const STATUS_DEFECTIVE_TOKEN: u32 = 9 << 16;
const STATUS_DEFECTIVE_CREDENTIAL: u32 = 10 << 16;
const STATUS_CREDENTIALS_EXPIRED: u32 = 11 << 16;
const STATUS_CONTEXT_EXPIRED: u32 = 12 << 16;
pub(super) const STATUS_FAILURE: u32 = 13 << 16;
const STATUS_BAD_QUALITY: u32 = 14 << 16;
const STATUS_UNAUTHORIZED: u32 = 15 << 16;
const STATUS_UNAVAILABLE: u32 = 16 << 16;
const STATUS_DUPLICATE_ELEMENT: u32 = 17 << 16;
const STATUS_NAME_NOT_MECHANISM: u32 = 18 << 16;

const CODE_TYPE_GSS: i32 = 1;
const CODE_TYPE_MECHANISM: i32 = 2;

/// Every public identifier: symbol name, then its bytes in hexadecimal.
const IDENTIFIERS: &str = include_str!("gss_identifiers.tsv");

const UNAVAILABLE_FUNCTIONS: &[&str] = &[
    "gss_accept_sec_context",
    "gss_acquire_cred_with_password",
    "gss_add_cred",
    "gss_canonicalize_name",
    "gss_compare_name",
    "gss_context_time",
    "gss_delete_sec_context",
    "gss_destroy_cred",
    "gss_display_mech_attr",
    "gss_display_name",
    "gss_duplicate_name",
    "gss_export_cred",
    "gss_export_name",
    "gss_export_sec_context",
    "gss_get_mic",
    "gss_import_cred",
    "gss_import_name",
    "gss_import_sec_context",
    "gss_indicate_mechs_by_attrs",
    "gss_init_sec_context",
    "gss_inquire_attrs_for_mech",
    "gss_inquire_context",
    "gss_inquire_cred",
    "gss_inquire_cred_by_mech",
    "gss_inquire_cred_by_oid",
    "gss_inquire_mech_for_saslname",
    "gss_inquire_mechs_for_name",
    "gss_inquire_name",
    "gss_inquire_names_for_mech",
    "gss_inquire_saslname_for_mech",
    "gss_inquire_sec_context_by_oid",
    "gss_iter_creds",
    "gss_iter_creds_f",
    "gss_krb5_ccache_name",
    "gss_krb5_copy_ccache",
    "gss_krb5_export_lucid_sec_context",
    "gss_krb5_free_lucid_sec_context",
    "gss_krb5_set_allowable_enctypes",
    "gss_process_context_token",
    "gss_pseudo_random",
    "gss_seal",
    "gss_set_cred_option",
    "gss_set_sec_context_option",
    "gss_sign",
    "gss_unseal",
    "gss_unwrap",
    "gss_verify",
    "gss_verify_mic",
    "gss_wrap",
    "gss_wrap_size_limit",
];

#[repr(C)]
pub(super) struct GssBufferDesc {
    pub length: usize,
    pub value: *mut c_void,
}

#[repr(C)]
pub(super) struct GssBufferSetDesc {
    pub count: usize,
    pub elements: *mut GssBufferDesc,
}

#[repr(C)]
pub(super) struct GssOidDesc {
    pub length: u32,
    pub elements: *mut c_void,
}

#[repr(C)]
struct GssOidSetDesc {
    count: usize,
    elements: *mut GssOidDesc,
}

static HEAP_OIDS: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

/// Registers all GSS-API functions and well-known OID data symbols.
pub(super) fn register(registry: &mut Registry) {
    // Apple's headers define `GSS_C_NT_USER_NAME` and the like as the address of these structures.
    for line in IDENTIFIERS.lines().filter(|line| !line.starts_with('#')) {
        let Some((name, digits)) = line.split_once('\t') else {
            continue;
        };
        let bytes: Vec<u8> = (0..digits.len() / 2)
            .filter_map(|index| u8::from_str_radix(&digits[index * 2..index * 2 + 2], 16).ok())
            .collect();
        let bytes: &'static [u8] = Vec::leak(bytes);
        registry.data(
            name,
            leak(GssOidDesc {
                length: bytes.len() as u32,
                elements: bytes.as_ptr() as *mut c_void,
            }),
        );
    }

    registry.function("gss_release_buffer", gss_release_buffer as usize);
    registry.function("gss_release_buffer_set", gss_release_buffer_set as usize);
    registry.function("gss_release_cred", gss_release_cred as usize);
    registry.function("gss_release_name", gss_release_name as usize);
    registry.function("gss_release_oid", gss_release_oid as usize);
    registry.function("gss_release_oid_set", gss_release_oid_set as usize);
    registry.function("gss_oid_equal", gss_oid_equal as usize);
    registry.function("gss_display_status", gss_display_status as usize);
    registry.function("gss_indicate_mechs", gss_indicate_mechs as usize);
    registry.function("gss_create_empty_oid_set", gss_create_empty_oid_set as usize);
    registry.function("gss_add_oid_set_member", gss_add_oid_set_member as usize);
    registry.function("gss_test_oid_set_member", gss_test_oid_set_member as usize);
    registry.function("gss_duplicate_oid", gss_duplicate_oid as usize);
    registry.function("gss_oid_to_str", gss_oid_to_string as usize);
    registry.function("gss_create_empty_buffer_set", gss_create_empty_buffer_set as usize);
    registry.function("gss_add_buffer_set_member", gss_add_buffer_set_member as usize);
    registry.function("gss_encapsulate_token", gss_encapsulate_token as usize);
    registry.function("gss_decapsulate_token", gss_decapsulate_token as usize);
    registry.function("gss_acquire_cred", gss_acquire_cred as usize);

    for name in UNAVAILABLE_FUNCTIONS {
        registry.function(name, gss_unavailable as usize);
    }
    for name in [
        "gss_aapl_change_password",
        "gss_aapl_initial_cred",
        "krb5_gss_register_acceptor_identity",
    ] {
        registry.function(name, gss_unavailable_no_minor as usize);
    }
}

pub(super) unsafe fn clear_minor(minor_status: *mut u32) {
    if !minor_status.is_null() {
        *minor_status = 0;
    }
}

pub(super) unsafe fn allocate_buffer(bytes: &[u8], out: *mut GssBufferDesc) -> bool {
    let raw = libc::malloc(bytes.len() + 1).cast::<u8>();
    if raw.is_null() {
        return false;
    }
    if !bytes.is_empty() {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), raw, bytes.len());
    }
    *raw.add(bytes.len()) = 0;
    (*out).length = bytes.len();
    (*out).value = raw.cast();
    true
}

unsafe extern "C" fn gss_release_buffer(minor_status: *mut u32, buffer: *mut GssBufferDesc) -> u32 {
    clear_minor(minor_status);
    if !buffer.is_null() {
        if !(*buffer).value.is_null() {
            libc::free((*buffer).value);
            (*buffer).value = std::ptr::null_mut();
        }
        (*buffer).length = 0;
    }
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_release_buffer_set(minor_status: *mut u32, buffer_set: *mut *mut GssBufferSetDesc) -> u32 {
    clear_minor(minor_status);
    if buffer_set.is_null() || (*buffer_set).is_null() {
        return STATUS_COMPLETE;
    }
    let set = *buffer_set;
    if !(*set).elements.is_null() {
        for index in 0..(*set).count {
            let element = (*set).elements.add(index);
            if !(*element).value.is_null() {
                libc::free((*element).value);
            }
        }
        libc::free((*set).elements.cast());
    }
    libc::free(set.cast());
    *buffer_set = std::ptr::null_mut();
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_release_cred(minor_status: *mut u32, cred_handle: *mut *mut c_void) -> u32 {
    clear_minor(minor_status);
    if !cred_handle.is_null() {
        *cred_handle = std::ptr::null_mut();
    }
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_release_name(minor_status: *mut u32, name: *mut *mut c_void) -> u32 {
    clear_minor(minor_status);
    if !name.is_null() {
        *name = std::ptr::null_mut();
    }
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_release_oid(minor_status: *mut u32, oid: *mut *mut GssOidDesc) -> u32 {
    clear_minor(minor_status);
    if oid.is_null() || (*oid).is_null() {
        return STATUS_COMPLETE;
    }
    let pointer = *oid;
    let is_heap = HEAP_OIDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|set| set.remove(&(pointer as usize)));
    if is_heap {
        if !(*pointer).elements.is_null() {
            libc::free((*pointer).elements);
        }
        libc::free(pointer.cast());
    }
    *oid = std::ptr::null_mut();
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_release_oid_set(minor_status: *mut u32, oid_set: *mut *mut GssOidSetDesc) -> u32 {
    clear_minor(minor_status);
    if oid_set.is_null() || (*oid_set).is_null() {
        return STATUS_COMPLETE;
    }
    let set = *oid_set;
    if !(*set).elements.is_null() {
        for index in 0..(*set).count {
            let element = (*set).elements.add(index);
            if !(*element).elements.is_null() {
                libc::free((*element).elements);
            }
        }
        libc::free((*set).elements.cast());
    }
    libc::free(set.cast());
    *oid_set = std::ptr::null_mut();
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_oid_equal(first: *const GssOidDesc, second: *const GssOidDesc) -> i32 {
    if first.is_null() || second.is_null() {
        return 0;
    }
    if first == second {
        return 1;
    }
    let first_length = (*first).length as usize;
    let second_length = (*second).length as usize;
    if first_length != second_length {
        return 0;
    }
    if first_length == 0 {
        return 1;
    }
    if (*first).elements.is_null() || (*second).elements.is_null() {
        return 0;
    }
    let left = std::slice::from_raw_parts((*first).elements.cast::<u8>(), first_length);
    let right = std::slice::from_raw_parts((*second).elements.cast::<u8>(), second_length);
    i32::from(left == right)
}

unsafe extern "C" fn gss_display_status(
    minor_status: *mut u32,
    status_value: u32,
    status_type: i32,
    _mech_type: *const GssOidDesc,
    message_context: *mut u32,
    status_string: *mut GssBufferDesc,
) -> u32 {
    clear_minor(minor_status);
    if !message_context.is_null() {
        *message_context = 0;
    }
    if status_string.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    let message = match status_type {
        CODE_TYPE_GSS => format_gss_status(status_value),
        CODE_TYPE_MECHANISM => format!("Mechanism error {status_value}"),
        _ => return STATUS_BAD_STATUS,
    };
    if !allocate_buffer(message.as_bytes(), status_string) {
        return STATUS_FAILURE;
    }
    STATUS_COMPLETE
}

fn format_gss_status(status: u32) -> String {
    let routine = status & 0x00FF_0000;
    let calling = status & 0xFF00_0000;
    let text = match routine {
        STATUS_COMPLETE if calling == 0 => "The routine completed successfully",
        STATUS_BAD_MECHANISM => "An unsupported mechanism was requested",
        STATUS_BAD_NAME => "An invalid name was supplied",
        STATUS_BAD_NAMETYPE => "A supplied name was of an unsupported type",
        STATUS_BAD_BINDINGS => "Incorrect channel bindings were supplied",
        STATUS_BAD_STATUS => "An invalid status code was supplied",
        STATUS_BAD_SIGNATURE => "A token had an invalid Message Integrity Check (MIC)",
        STATUS_NO_CREDENTIAL => "No credentials were supplied",
        STATUS_NO_CONTEXT => "No context has been established",
        STATUS_DEFECTIVE_TOKEN => "A token was invalid",
        STATUS_DEFECTIVE_CREDENTIAL => "A credential was invalid",
        STATUS_CREDENTIALS_EXPIRED => "The referenced credentials have expired",
        STATUS_CONTEXT_EXPIRED => "The context has expired",
        STATUS_FAILURE => "Miscellaneous failure",
        STATUS_BAD_QUALITY => "The quality-of-protection requested could not be provided",
        STATUS_UNAUTHORIZED => "The operation is forbidden by the local security policy",
        STATUS_UNAVAILABLE => "The operation or option is not available",
        STATUS_DUPLICATE_ELEMENT => "The requested credential element already exists",
        STATUS_NAME_NOT_MECHANISM => "The provided name was not a mechanism name",
        _ => match calling {
            STATUS_CALL_INACCESSIBLE_READ => "A required input parameter could not be read",
            STATUS_CALL_INACCESSIBLE_WRITE => "A required output parameter could not be written",
            STATUS_CALL_BAD_STRUCTURE => "A parameter was malformed",
            _ => "Unknown GSS status code",
        },
    };
    text.to_string()
}

unsafe extern "C" fn gss_indicate_mechs(minor_status: *mut u32, mech_set: *mut *mut GssOidSetDesc) -> u32 {
    gss_create_empty_oid_set(minor_status, mech_set)
}

unsafe extern "C" fn gss_create_empty_oid_set(minor_status: *mut u32, oid_set: *mut *mut GssOidSetDesc) -> u32 {
    clear_minor(minor_status);
    if oid_set.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    let allocated = libc::calloc(1, std::mem::size_of::<GssOidSetDesc>()).cast::<GssOidSetDesc>();
    if allocated.is_null() {
        return STATUS_FAILURE;
    }
    *oid_set = allocated;
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_add_oid_set_member(
    minor_status: *mut u32,
    member_oid: *const GssOidDesc,
    oid_set: *mut *mut GssOidSetDesc,
) -> u32 {
    clear_minor(minor_status);
    if member_oid.is_null() || oid_set.is_null() || (*oid_set).is_null() {
        return STATUS_CALL_INACCESSIBLE_READ;
    }
    let set = *oid_set;
    for index in 0..(*set).count {
        if gss_oid_equal(member_oid, (*set).elements.add(index)) != 0 {
            return STATUS_COMPLETE;
        }
    }
    let new_count = (*set).count + 1;
    let grown =
        libc::realloc((*set).elements.cast(), new_count * std::mem::size_of::<GssOidDesc>()).cast::<GssOidDesc>();
    if grown.is_null() {
        return STATUS_FAILURE;
    }
    (*set).elements = grown;
    let byte_length = (*member_oid).length as usize;
    let bytes_copy = if byte_length > 0 && !(*member_oid).elements.is_null() {
        let buffer = libc::malloc(byte_length);
        if buffer.is_null() {
            return STATUS_FAILURE;
        }
        std::ptr::copy_nonoverlapping((*member_oid).elements.cast::<u8>(), buffer.cast::<u8>(), byte_length);
        buffer
    } else {
        std::ptr::null_mut()
    };
    let slot = grown.add((*set).count);
    (*slot).length = (*member_oid).length;
    (*slot).elements = bytes_copy;
    (*set).count = new_count;
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_test_oid_set_member(
    minor_status: *mut u32,
    member: *const GssOidDesc,
    set: *const GssOidSetDesc,
    present: *mut i32,
) -> u32 {
    clear_minor(minor_status);
    if present.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    *present = 0;
    if member.is_null() || set.is_null() || (*set).elements.is_null() {
        return STATUS_COMPLETE;
    }
    for index in 0..(*set).count {
        if gss_oid_equal(member, (*set).elements.add(index)) != 0 {
            *present = 1;
            break;
        }
    }
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_duplicate_oid(
    minor_status: *mut u32,
    input: *const GssOidDesc,
    output: *mut *mut GssOidDesc,
) -> u32 {
    clear_minor(minor_status);
    if output.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    *output = std::ptr::null_mut();
    if input.is_null() {
        return STATUS_COMPLETE;
    }
    let copied = libc::calloc(1, std::mem::size_of::<GssOidDesc>()).cast::<GssOidDesc>();
    if copied.is_null() {
        return STATUS_FAILURE;
    }
    let byte_length = (*input).length as usize;
    if byte_length > 0 && !(*input).elements.is_null() {
        let bytes = libc::malloc(byte_length);
        if bytes.is_null() {
            libc::free(copied.cast());
            return STATUS_FAILURE;
        }
        std::ptr::copy_nonoverlapping((*input).elements.cast::<u8>(), bytes.cast::<u8>(), byte_length);
        (*copied).elements = bytes;
    }
    (*copied).length = (*input).length;
    HEAP_OIDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(copied as usize);
    *output = copied;
    STATUS_COMPLETE
}

unsafe extern "C" fn gss_acquire_cred(
    minor_status: *mut u32,
    _desired_name: *const c_void,
    _time_requested: u32,
    _desired_mechs: *const GssOidSetDesc,
    _cred_usage: i32,
    output_cred_handle: *mut *mut c_void,
    actual_mechs: *mut *mut GssOidSetDesc,
    time_rec: *mut u32,
) -> u32 {
    clear_minor(minor_status);
    if !output_cred_handle.is_null() {
        *output_cred_handle = std::ptr::null_mut();
    }
    if !actual_mechs.is_null() {
        *actual_mechs = std::ptr::null_mut();
    }
    if !time_rec.is_null() {
        *time_rec = 0;
    }
    STATUS_NO_CREDENTIAL
}

unsafe extern "C" fn gss_unavailable(minor_status: *mut u32) -> u32 {
    clear_minor(minor_status);
    STATUS_UNAVAILABLE
}

extern "C" fn gss_unavailable_no_minor() -> u32 {
    STATUS_UNAVAILABLE
}
