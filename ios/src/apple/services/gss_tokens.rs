//! RFC 2743 token framing and OID/buffer helpers for GSS-API (`<GSS/gssapi.h>`).
//!
//! Used by `super::gss_authentication`. Implements `gss_encapsulate_token`,
//! `gss_decapsulate_token`, `gss_oid_to_str`, `gss_create_empty_buffer_set`, and
//! `gss_add_buffer_set_member`.
//!
//! Main parts, in order: DER length coding, RFC 2743 section 3.1 token encapsulation and
//! decapsulation, OID string formatting, and buffer-set constructors.

use super::gss_authentication::{
    allocate_buffer, clear_minor, GssBufferDesc, GssBufferSetDesc, GssOidDesc, STATUS_CALL_INACCESSIBLE_READ,
    STATUS_CALL_INACCESSIBLE_WRITE, STATUS_COMPLETE, STATUS_DEFECTIVE_TOKEN, STATUS_FAILURE,
};

fn append_der_length(output: &mut Vec<u8>, length: usize) {
    if length < 0x80 {
        output.push(length as u8);
        return;
    }
    let bytes = length.to_be_bytes();
    let first = bytes.iter().position(|&byte| byte != 0).unwrap_or(bytes.len() - 1);
    let count = bytes.len() - first;
    output.push(0x80 | count as u8);
    output.extend_from_slice(&bytes[first..]);
}

fn read_der_length(input: &[u8], position: &mut usize) -> Option<usize> {
    let lead = *input.get(*position)?;
    *position += 1;
    if lead < 0x80 {
        return Some(usize::from(lead));
    }
    let count = usize::from(lead & 0x7F);
    if count == 0 || count > std::mem::size_of::<usize>() || *position + count > input.len() || input[*position] == 0 {
        return None;
    }
    let mut value = 0usize;
    for &byte in &input[*position..*position + count] {
        value = (value << 8) | usize::from(byte);
    }
    *position += count;
    (value >= 0x80).then_some(value)
}

/// RFC 2743 section 3.1 token framing: `[0x60] <len> [0x06] <oid-len> <oid> <payload>`.
pub(super) unsafe extern "C" fn gss_encapsulate_token(
    input_token: *const GssBufferDesc,
    token_oid: *const GssOidDesc,
    output_token: *mut GssBufferDesc,
) -> u32 {
    if output_token.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    (*output_token).length = 0;
    (*output_token).value = std::ptr::null_mut();
    if input_token.is_null() || token_oid.is_null() || (*token_oid).length == 0 || (*token_oid).elements.is_null() {
        return STATUS_CALL_INACCESSIBLE_READ;
    }
    if (*input_token).length > 0 && (*input_token).value.is_null() {
        return STATUS_CALL_INACCESSIBLE_READ;
    }
    let oid_bytes = std::slice::from_raw_parts((*token_oid).elements.cast::<u8>(), (*token_oid).length as usize);
    let payload = if (*input_token).length == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*input_token).value.cast::<u8>(), (*input_token).length)
    };
    let mut oid_tlv = Vec::with_capacity(2 + oid_bytes.len());
    oid_tlv.push(0x06);
    append_der_length(&mut oid_tlv, oid_bytes.len());
    oid_tlv.extend_from_slice(oid_bytes);
    let mut framed = Vec::with_capacity(6 + oid_tlv.len() + payload.len());
    framed.push(0x60);
    append_der_length(&mut framed, oid_tlv.len() + payload.len());
    framed.extend_from_slice(&oid_tlv);
    framed.extend_from_slice(payload);
    if allocate_buffer(&framed, output_token) {
        STATUS_COMPLETE
    } else {
        STATUS_FAILURE
    }
}

/// Unwraps an RFC 2743 section 3.1 token and verifies that its mechanism OID matches `token_oid`.
pub(super) unsafe extern "C" fn gss_decapsulate_token(
    input_token: *const GssBufferDesc,
    token_oid: *const GssOidDesc,
    output_token: *mut GssBufferDesc,
) -> u32 {
    if output_token.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    (*output_token).length = 0;
    (*output_token).value = std::ptr::null_mut();
    if input_token.is_null() || token_oid.is_null() || (*token_oid).length == 0 || (*token_oid).elements.is_null() {
        return STATUS_CALL_INACCESSIBLE_READ;
    }
    if (*input_token).length == 0 || (*input_token).value.is_null() {
        return STATUS_DEFECTIVE_TOKEN;
    }
    let bytes = std::slice::from_raw_parts((*input_token).value.cast::<u8>(), (*input_token).length);
    let expected_oid = std::slice::from_raw_parts((*token_oid).elements.cast::<u8>(), (*token_oid).length as usize);
    let mut position = 0usize;
    if bytes.first().copied() != Some(0x60) {
        return STATUS_DEFECTIVE_TOKEN;
    }
    position += 1;
    let Some(outer_length) = read_der_length(bytes, &mut position) else {
        return STATUS_DEFECTIVE_TOKEN;
    };
    if position.checked_add(outer_length) != Some(bytes.len()) || bytes.get(position).copied() != Some(0x06) {
        return STATUS_DEFECTIVE_TOKEN;
    }
    position += 1;
    let Some(oid_length) = read_der_length(bytes, &mut position) else {
        return STATUS_DEFECTIVE_TOKEN;
    };
    let Some(oid_end) = position.checked_add(oid_length) else {
        return STATUS_DEFECTIVE_TOKEN;
    };
    if oid_end > bytes.len() || &bytes[position..oid_end] != expected_oid {
        return STATUS_DEFECTIVE_TOKEN;
    }
    if allocate_buffer(&bytes[oid_end..], output_token) {
        STATUS_COMPLETE
    } else {
        STATUS_FAILURE
    }
}

pub(super) unsafe extern "C" fn gss_oid_to_string(
    minor_status: *mut u32,
    oid: *const GssOidDesc,
    oid_string: *mut GssBufferDesc,
) -> u32 {
    clear_minor(minor_status);
    if oid_string.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    if oid.is_null() || (*oid).length == 0 || (*oid).elements.is_null() {
        return STATUS_CALL_INACCESSIBLE_READ;
    }
    let bytes = std::slice::from_raw_parts((*oid).elements.cast::<u8>(), (*oid).length as usize);
    let formatted = format_der_oid(bytes);
    if !allocate_buffer(formatted.as_bytes(), oid_string) {
        return STATUS_FAILURE;
    }
    STATUS_COMPLETE
}

fn format_der_oid(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "{ }".to_string();
    }
    let mut arcs = Vec::new();
    let first = u64::from(bytes[0]);
    if first < 40 {
        arcs.push(0);
        arcs.push(first);
    } else if first < 80 {
        arcs.push(1);
        arcs.push(first - 40);
    } else {
        arcs.push(2);
        arcs.push(first - 80);
    }
    let mut value = 0u64;
    for &byte in &bytes[1..] {
        value = (value << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            arcs.push(value);
            value = 0;
        }
    }
    let joined: Vec<String> = arcs.into_iter().map(|arc| arc.to_string()).collect();
    format!("{{ {} }}", joined.join(" "))
}

pub(super) unsafe extern "C" fn gss_create_empty_buffer_set(
    minor_status: *mut u32,
    buffer_set: *mut *mut GssBufferSetDesc,
) -> u32 {
    clear_minor(minor_status);
    if buffer_set.is_null() {
        return STATUS_CALL_INACCESSIBLE_WRITE;
    }
    let allocated = libc::calloc(1, std::mem::size_of::<GssBufferSetDesc>()).cast::<GssBufferSetDesc>();
    if allocated.is_null() {
        return STATUS_FAILURE;
    }
    *buffer_set = allocated;
    STATUS_COMPLETE
}

pub(super) unsafe extern "C" fn gss_add_buffer_set_member(
    minor_status: *mut u32,
    member_buffer: *const GssBufferDesc,
    buffer_set: *mut *mut GssBufferSetDesc,
) -> u32 {
    clear_minor(minor_status);
    if member_buffer.is_null() || buffer_set.is_null() || (*buffer_set).is_null() {
        return STATUS_CALL_INACCESSIBLE_READ;
    }
    let set = *buffer_set;
    let new_count = (*set).count + 1;
    let grown =
        libc::realloc((*set).elements.cast(), new_count * std::mem::size_of::<GssBufferDesc>()).cast::<GssBufferDesc>();
    if grown.is_null() {
        return STATUS_FAILURE;
    }
    (*set).elements = grown;
    let slice = if (*member_buffer).length > 0 && !(*member_buffer).value.is_null() {
        std::slice::from_raw_parts((*member_buffer).value.cast::<u8>(), (*member_buffer).length)
    } else {
        &[]
    };
    let slot = grown.add((*set).count);
    if !allocate_buffer(slice, slot) {
        return STATUS_FAILURE;
    }
    (*set).count = new_count;
    STATUS_COMPLETE
}
