//! Mach MIG exception message encoding, reply parsing, and client `exception_raise*` RPCs.
//!
//! Used by `super::register`, `super::exception_delivery`, `super::exception_server`, and
//! `super::exceptions`. Uses `super::{kernel, messages, ports}` and `crate::loader::symbols`.
//!
//! Covers both 32-bit `exc.defs` message IDs (2401..2403) and 64-bit `mach_exc.defs` message
//! IDs (2405..2407) with Darwin's 4-byte packed MIG wire format.
//!
//! Main parts, in order: MIG exception constants, `ExceptionReply`, `register`, request/reply
//! wire helpers, client raise functions, and byte helpers.

use super::kernel::{KERN_SUCCESS, MACH_TASK_SELF_PORT, NDR_RECORD_BYTES};
use super::messages::{self, message_bits, MachMessageHeader, MACH_MSGH_BITS_COMPLEX};
use super::ports::{
    self, allocate_reply_port, destroy_internal_port, MACH_MESSAGE_TYPE_COPY_SEND, MACH_MESSAGE_TYPE_MAKE_SEND_ONCE,
    MACH_MESSAGE_TYPE_MOVE_SEND, MACH_PORT_NULL,
};
use crate::loader::symbols::Registry;
use std::time::Duration;

pub(super) const EXCEPTION_DEFAULT: i32 = 1;
pub(super) const EXCEPTION_STATE: i32 = 2;
pub(super) const EXCEPTION_STATE_IDENTITY: i32 = 3;
pub(super) const MACH_EXCEPTION_CODES: i32 = i32::MIN;

pub(super) const ID_EXCEPTION_RAISE: i32 = 2401;
pub(super) const ID_EXCEPTION_RAISE_STATE: i32 = 2402;
pub(super) const ID_EXCEPTION_RAISE_STATE_IDENTITY: i32 = 2403;
pub(super) const ID_MACH_EXCEPTION_RAISE: i32 = 2405;
pub(super) const ID_MACH_EXCEPTION_RAISE_STATE: i32 = 2406;
pub(super) const ID_MACH_EXCEPTION_RAISE_STATE_IDENTITY: i32 = 2407;
pub(super) const REPLY_ID_OFFSET: i32 = 100;

pub(super) const HEADER_BYTES: usize = 24;
pub(super) const PORT_DESCRIPTOR_BYTES: usize = 12;
pub(super) const MAX_STATE_WORDS: usize = 256;

const KERN_FAILURE: i32 = 5;
const RAISE_TIMEOUT: Duration = Duration::from_secs(5);

/// Parsed result of a MIG exception reply message.
pub(super) struct ExceptionReply {
    pub return_code: i32,
    pub flavor: i32,
    pub state_words: Vec<u32>,
}

/// Registers the client `exception_raise*` / `mach_exception_raise*` calls.
pub(super) fn register(registry: &mut Registry) {
    registry.function("exception_raise", exception_raise as usize);
    registry.function("exception_raise_state", exception_raise_state as usize);
    registry.function(
        "exception_raise_state_identity",
        exception_raise_state_identity as usize,
    );
    registry.function("mach_exception_raise", mach_exception_raise as usize);
    registry.function("mach_exception_raise_state", mach_exception_raise_state as usize);
    registry.function(
        "mach_exception_raise_state_identity",
        mach_exception_raise_state_identity as usize,
    );
}

/// Builds a Darwin MIG exception request message ready to send via `messages::send_and_receive`.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_exception_request(
    exception_port: u32,
    reply_port: u32,
    thread_port: u32,
    task_port: u32,
    behavior: i32,
    exception_type: i32,
    codes: &[i64],
    flavor: i32,
    state_words: &[u32],
) -> Vec<u8> {
    let wide_codes = behavior & MACH_EXCEPTION_CODES != 0;
    let base_behavior = behavior & !MACH_EXCEPTION_CODES;
    let has_identity = base_behavior == EXCEPTION_DEFAULT || base_behavior == EXCEPTION_STATE_IDENTITY;
    let has_state = base_behavior == EXCEPTION_STATE || base_behavior == EXCEPTION_STATE_IDENTITY;
    let identifier = match (base_behavior, wide_codes) {
        (EXCEPTION_DEFAULT, false) => ID_EXCEPTION_RAISE,
        (EXCEPTION_STATE, false) => ID_EXCEPTION_RAISE_STATE,
        (EXCEPTION_STATE_IDENTITY, false) => ID_EXCEPTION_RAISE_STATE_IDENTITY,
        (EXCEPTION_DEFAULT, true) => ID_MACH_EXCEPTION_RAISE,
        (EXCEPTION_STATE, true) => ID_MACH_EXCEPTION_RAISE_STATE,
        _ => ID_MACH_EXCEPTION_RAISE_STATE_IDENTITY,
    };

    let mut bytes = Vec::with_capacity(128 + state_words.len() * 4);
    let mut bits = message_bits(MACH_MESSAGE_TYPE_COPY_SEND, MACH_MESSAGE_TYPE_MAKE_SEND_ONCE);
    if has_identity {
        bits |= MACH_MSGH_BITS_COMPLEX;
    }
    let header = MachMessageHeader {
        bits,
        size: 0,
        remote_port: exception_port,
        local_port: reply_port,
        voucher_port: MACH_PORT_NULL,
        identifier,
    };
    push_header(&mut bytes, header);

    if has_identity {
        push_u32(&mut bytes, 2);
        push_port_descriptor(&mut bytes, thread_port);
        push_port_descriptor(&mut bytes, task_port);
    }
    bytes.extend_from_slice(&NDR_RECORD_BYTES);
    push_i32(&mut bytes, exception_type);
    push_u32(&mut bytes, codes.len() as u32);
    if wide_codes {
        for &code in codes {
            push_i64(&mut bytes, code);
        }
    } else {
        for &code in codes {
            push_i32(&mut bytes, code as i32);
        }
    }
    if has_state {
        push_i32(&mut bytes, flavor);
        push_u32(&mut bytes, state_words.len() as u32);
        for &word in state_words {
            push_u32(&mut bytes, word);
        }
    }
    let total = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&total.to_le_bytes());
    bytes
}

/// Parses a MIG exception reply message into return code and optional updated thread state.
pub(super) fn parse_exception_reply(bytes: &[u8], has_state: bool) -> Option<ExceptionReply> {
    if bytes.len() < HEADER_BYTES + 12 {
        return None;
    }
    let return_code = read_i32(bytes, HEADER_BYTES + 8)?;
    if !has_state || return_code != KERN_SUCCESS {
        return Some(ExceptionReply {
            return_code,
            flavor: 0,
            state_words: Vec::new(),
        });
    }
    let flavor = read_i32(bytes, HEADER_BYTES + 12)?;
    let word_count = (read_u32(bytes, HEADER_BYTES + 16)? as usize).min(MAX_STATE_WORDS);
    let mut state_words = Vec::with_capacity(word_count);
    let base = HEADER_BYTES + 20;
    for index in 0..word_count {
        let Some(word) = read_u32(bytes, base + index * 4) else {
            break;
        };
        state_words.push(word);
    }
    Some(ExceptionReply {
        return_code,
        flavor,
        state_words,
    })
}

pub(super) fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

pub(super) fn read_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(i32::from_le_bytes(slice.try_into().ok()?))
}

pub(super) fn read_i64(bytes: &[u8], offset: usize) -> Option<i64> {
    let slice = bytes.get(offset..offset + 8)?;
    Some(i64::from_le_bytes(slice.try_into().ok()?))
}

extern "C" fn exception_raise(
    exception_port: u32,
    thread_port: u32,
    task_port: u32,
    exception_type: i32,
    code: *const i32,
    code_count: u32,
) -> i32 {
    let codes = read_narrow_codes(code, code_count);
    forward_exception_rpc(
        exception_port,
        thread_port,
        task_port,
        EXCEPTION_DEFAULT,
        exception_type,
        &codes,
        std::ptr::null_mut(),
        std::ptr::null(),
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn exception_raise_state(
    exception_port: u32,
    exception_type: i32,
    code: *const i32,
    code_count: u32,
    flavor: *mut i32,
    old_state: *const u32,
    old_state_count: u32,
    new_state: *mut u32,
    new_state_count: *mut u32,
) -> i32 {
    let codes = read_narrow_codes(code, code_count);
    forward_exception_rpc(
        exception_port,
        MACH_PORT_NULL,
        MACH_TASK_SELF_PORT,
        EXCEPTION_STATE,
        exception_type,
        &codes,
        flavor,
        old_state,
        old_state_count,
        new_state,
        new_state_count,
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn exception_raise_state_identity(
    exception_port: u32,
    thread_port: u32,
    task_port: u32,
    exception_type: i32,
    code: *const i32,
    code_count: u32,
    flavor: *mut i32,
    old_state: *const u32,
    old_state_count: u32,
    new_state: *mut u32,
    new_state_count: *mut u32,
) -> i32 {
    let codes = read_narrow_codes(code, code_count);
    forward_exception_rpc(
        exception_port,
        thread_port,
        task_port,
        EXCEPTION_STATE_IDENTITY,
        exception_type,
        &codes,
        flavor,
        old_state,
        old_state_count,
        new_state,
        new_state_count,
    )
}

extern "C" fn mach_exception_raise(
    exception_port: u32,
    thread_port: u32,
    task_port: u32,
    exception_type: i32,
    code: *const i64,
    code_count: u32,
) -> i32 {
    let codes = read_wide_codes(code, code_count);
    forward_exception_rpc(
        exception_port,
        thread_port,
        task_port,
        EXCEPTION_DEFAULT | MACH_EXCEPTION_CODES,
        exception_type,
        &codes,
        std::ptr::null_mut(),
        std::ptr::null(),
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn mach_exception_raise_state(
    exception_port: u32,
    exception_type: i32,
    code: *const i64,
    code_count: u32,
    flavor: *mut i32,
    old_state: *const u32,
    old_state_count: u32,
    new_state: *mut u32,
    new_state_count: *mut u32,
) -> i32 {
    let codes = read_wide_codes(code, code_count);
    forward_exception_rpc(
        exception_port,
        MACH_PORT_NULL,
        MACH_TASK_SELF_PORT,
        EXCEPTION_STATE | MACH_EXCEPTION_CODES,
        exception_type,
        &codes,
        flavor,
        old_state,
        old_state_count,
        new_state,
        new_state_count,
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn mach_exception_raise_state_identity(
    exception_port: u32,
    thread_port: u32,
    task_port: u32,
    exception_type: i32,
    code: *const i64,
    code_count: u32,
    flavor: *mut i32,
    old_state: *const u32,
    old_state_count: u32,
    new_state: *mut u32,
    new_state_count: *mut u32,
) -> i32 {
    let codes = read_wide_codes(code, code_count);
    forward_exception_rpc(
        exception_port,
        thread_port,
        task_port,
        EXCEPTION_STATE_IDENTITY | MACH_EXCEPTION_CODES,
        exception_type,
        &codes,
        flavor,
        old_state,
        old_state_count,
        new_state,
        new_state_count,
    )
}

#[allow(clippy::too_many_arguments)]
fn forward_exception_rpc(
    exception_port: u32,
    thread_port: u32,
    task_port: u32,
    behavior: i32,
    exception_type: i32,
    codes: &[i64],
    flavor: *mut i32,
    old_state: *const u32,
    old_state_count: u32,
    new_state: *mut u32,
    new_state_count: *mut u32,
) -> i32 {
    if exception_port == MACH_PORT_NULL || !ports::is_live_receive_port(exception_port) {
        return KERN_FAILURE;
    }
    let has_state = (behavior & !MACH_EXCEPTION_CODES) != EXCEPTION_DEFAULT;
    let flavor_value = if has_state && !flavor.is_null() {
        unsafe { *flavor }
    } else {
        0
    };
    let old_slice = if has_state && !old_state.is_null() && old_state_count > 0 {
        unsafe { std::slice::from_raw_parts(old_state, (old_state_count as usize).min(MAX_STATE_WORDS)) }
    } else {
        &[]
    };
    let reply_port = allocate_reply_port();
    let request = build_exception_request(
        exception_port,
        reply_port,
        thread_port,
        task_port,
        behavior,
        exception_type,
        codes,
        flavor_value,
        old_slice,
    );
    let reply_bytes = messages::send_and_receive(&request, reply_port, RAISE_TIMEOUT);
    destroy_internal_port(reply_port);
    let Ok(reply_bytes) = reply_bytes else {
        return KERN_FAILURE;
    };
    let Some(parsed) = parse_exception_reply(&reply_bytes, has_state) else {
        return KERN_FAILURE;
    };
    if parsed.return_code == KERN_SUCCESS && has_state {
        if !flavor.is_null() {
            unsafe { *flavor = parsed.flavor };
        }
        if !new_state.is_null() && !new_state_count.is_null() {
            let capacity = unsafe { *new_state_count as usize };
            let copied = parsed.state_words.len().min(capacity);
            unsafe {
                std::ptr::copy_nonoverlapping(parsed.state_words.as_ptr(), new_state, copied);
                *new_state_count = copied as u32;
            }
        }
    }
    parsed.return_code
}

fn read_narrow_codes(pointer: *const i32, count: u32) -> Vec<i64> {
    if pointer.is_null() || count == 0 {
        return Vec::new();
    }
    let length = (count as usize).min(2);
    unsafe { std::slice::from_raw_parts(pointer, length) }
        .iter()
        .map(|&code| i64::from(code))
        .collect()
}

fn read_wide_codes(pointer: *const i64, count: u32) -> Vec<i64> {
    if pointer.is_null() || count == 0 {
        return Vec::new();
    }
    let length = (count as usize).min(2);
    unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec()
}

fn push_header(bytes: &mut Vec<u8>, header: MachMessageHeader) {
    let start = bytes.len();
    bytes.resize(start + HEADER_BYTES, 0);
    unsafe { (bytes.as_mut_ptr().add(start) as *mut MachMessageHeader).write_unaligned(header) };
}

fn push_port_descriptor(bytes: &mut Vec<u8>, port: u32) {
    push_u32(bytes, port);
    push_u32(bytes, 0);
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.push(MACH_MESSAGE_TYPE_MOVE_SEND as u8);
    bytes.push(0);
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_i64(bytes: &mut Vec<u8>, value: i64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
