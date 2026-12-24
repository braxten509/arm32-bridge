//! Mach MIG server dispatchers (`exc_server` and `mach_exc_server`) for guest exception handlers.
//!
//! Used by `super::register` and called by guest exception-handler threads after receiving a
//! fault message via `mach_msg`. Uses `super::{exception_messages, kernel, messages, ports}`
//! and `crate::loader::images` to locate guest-exported `catch_*` callbacks.
//!
//! Main parts, in order: MIG error constants, `register`, `exc_server` / `mach_exc_server` C
//! entry points, and private request decoding and guest callback invocation helpers.

use super::exception_messages::{
    read_i32, read_i64, read_u32, HEADER_BYTES, ID_EXCEPTION_RAISE, ID_EXCEPTION_RAISE_STATE,
    ID_EXCEPTION_RAISE_STATE_IDENTITY, ID_MACH_EXCEPTION_RAISE, ID_MACH_EXCEPTION_RAISE_STATE,
    ID_MACH_EXCEPTION_RAISE_STATE_IDENTITY, MAX_STATE_WORDS, PORT_DESCRIPTOR_BYTES, REPLY_ID_OFFSET,
};
use super::kernel::{KERN_SUCCESS, MACH_TASK_SELF_PORT, NDR_RECORD_BYTES};
use super::messages::{message_bits, remote_disposition, MachMessageHeader};
use super::ports::MACH_PORT_NULL;
use crate::loader::images;
use crate::loader::symbols::Registry;

const KERN_FAILURE: i32 = 5;
const MIG_BAD_ID: i32 = -303;
const MIG_BAD_ARGUMENTS: i32 = -304;

/// Registers `exc_server` and `mach_exc_server`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("exc_server", exception_server as usize);
    registry.function("mach_exc_server", mach_exception_server as usize);
}

/// Dispatches 32-bit `exc.defs` MIG exception requests to the guest's `catch_exception_raise*`.
extern "C" fn exception_server(
    request_pointer: *const MachMessageHeader,
    reply_pointer: *mut MachMessageHeader,
) -> i32 {
    run_exception_server(request_pointer, reply_pointer, false)
}

/// Dispatches 64-bit `mach_exc.defs` MIG exception requests to `catch_mach_exception_raise*`.
extern "C" fn mach_exception_server(
    request_pointer: *const MachMessageHeader,
    reply_pointer: *mut MachMessageHeader,
) -> i32 {
    run_exception_server(request_pointer, reply_pointer, true)
}

fn run_exception_server(
    request_pointer: *const MachMessageHeader,
    reply_pointer: *mut MachMessageHeader,
    wide: bool,
) -> i32 {
    if request_pointer.is_null() || reply_pointer.is_null() {
        return 0;
    }
    let request = unsafe { request_pointer.read_unaligned() };
    let expected = if wide {
        (
            ID_MACH_EXCEPTION_RAISE,
            ID_MACH_EXCEPTION_RAISE_STATE,
            ID_MACH_EXCEPTION_RAISE_STATE_IDENTITY,
        )
    } else {
        (
            ID_EXCEPTION_RAISE,
            ID_EXCEPTION_RAISE_STATE,
            ID_EXCEPTION_RAISE_STATE_IDENTITY,
        )
    };
    let reply_base = MachMessageHeader {
        bits: message_bits(remote_disposition(request.bits), 0),
        size: (HEADER_BYTES + 12) as u32,
        remote_port: request.remote_port,
        local_port: MACH_PORT_NULL,
        voucher_port: MACH_PORT_NULL,
        identifier: request.identifier.wrapping_add(REPLY_ID_OFFSET),
    };
    if request.identifier != expected.0 && request.identifier != expected.1 && request.identifier != expected.2 {
        write_error_reply(reply_pointer, reply_base, MIG_BAD_ID);
        return 0;
    }
    let request_size = request.size as usize;
    if request_size < HEADER_BYTES {
        write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
        return 1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(request_pointer as *const u8, request_size) };
    let has_identity = request.identifier == expected.0 || request.identifier == expected.2;
    let has_state = request.identifier == expected.1 || request.identifier == expected.2;
    let mut cursor = HEADER_BYTES;
    let (thread_port, task_port) = if has_identity {
        let Some(_descriptor_count) = read_u32(bytes, cursor) else {
            write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
            return 1;
        };
        cursor += 4;
        let Some(thread_port) = read_u32(bytes, cursor) else {
            write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
            return 1;
        };
        cursor += PORT_DESCRIPTOR_BYTES;
        let Some(task_port) = read_u32(bytes, cursor) else {
            write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
            return 1;
        };
        cursor += PORT_DESCRIPTOR_BYTES;
        (thread_port, task_port)
    } else {
        (MACH_PORT_NULL, MACH_TASK_SELF_PORT)
    };
    cursor += NDR_RECORD_BYTES.len();
    let (Some(exception_type), Some(code_count)) = (read_i32(bytes, cursor), read_u32(bytes, cursor + 4)) else {
        write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
        return 1;
    };
    cursor += 8;
    let count = (code_count as usize).min(2);
    let mut wide_codes = [0i64; 2];
    let mut narrow_codes = [0i32; 2];
    if wide {
        for slot in wide_codes.iter_mut().take(count) {
            let Some(value) = read_i64(bytes, cursor) else {
                write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
                return 1;
            };
            *slot = value;
            cursor += 8;
        }
    } else {
        for slot in narrow_codes.iter_mut().take(count) {
            let Some(value) = read_i32(bytes, cursor) else {
                write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
                return 1;
            };
            *slot = value;
            cursor += 4;
        }
    }
    let mut flavor = 0i32;
    let mut old_words = Vec::new();
    if has_state {
        let (Some(read_flavor), Some(word_count)) = (read_i32(bytes, cursor), read_u32(bytes, cursor + 4)) else {
            write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
            return 1;
        };
        flavor = read_flavor;
        cursor += 8;
        let words = (word_count as usize).min(MAX_STATE_WORDS);
        old_words.reserve(words);
        for _ in 0..words {
            let Some(word) = read_u32(bytes, cursor) else {
                write_error_reply(reply_pointer, reply_base, MIG_BAD_ARGUMENTS);
                return 1;
            };
            old_words.push(word);
            cursor += 4;
        }
    }
    let mut new_words = [0u32; MAX_STATE_WORDS];
    let mut new_count = MAX_STATE_WORDS as u32;
    let status = invoke_guest_catch(
        wide,
        has_identity,
        has_state,
        request.local_port,
        thread_port,
        task_port,
        exception_type,
        &wide_codes[..count],
        &narrow_codes[..count],
        &mut flavor,
        &old_words,
        &mut new_words,
        &mut new_count,
    );
    if !has_state || status != KERN_SUCCESS {
        write_error_reply(reply_pointer, reply_base, status);
        return 1;
    }
    let written = (new_count as usize).min(MAX_STATE_WORDS);
    let reply_size = HEADER_BYTES + 20 + written * 4;
    let mut header = reply_base;
    header.size = reply_size as u32;
    let out = unsafe { std::slice::from_raw_parts_mut(reply_pointer as *mut u8, reply_size) };
    unsafe { (out.as_mut_ptr() as *mut MachMessageHeader).write_unaligned(header) };
    out[HEADER_BYTES..HEADER_BYTES + 8].copy_from_slice(&NDR_RECORD_BYTES);
    out[HEADER_BYTES + 8..HEADER_BYTES + 12].copy_from_slice(&status.to_le_bytes());
    out[HEADER_BYTES + 12..HEADER_BYTES + 16].copy_from_slice(&flavor.to_le_bytes());
    out[HEADER_BYTES + 16..HEADER_BYTES + 20].copy_from_slice(&(written as u32).to_le_bytes());
    for (index, &word) in new_words[..written].iter().enumerate() {
        let offset = HEADER_BYTES + 20 + index * 4;
        out[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
    1
}

/// Calls the guest binary's own exported `catch_*` callback when present in a loaded Mach-O image.
#[allow(clippy::too_many_arguments)]
fn invoke_guest_catch(
    wide: bool,
    has_identity: bool,
    has_state: bool,
    exception_port: u32,
    thread_port: u32,
    task_port: u32,
    exception_type: i32,
    wide_codes: &[i64],
    narrow_codes: &[i32],
    flavor: &mut i32,
    old_words: &[u32],
    new_words: &mut [u32; MAX_STATE_WORDS],
    new_count: &mut u32,
) -> i32 {
    let symbol_name = match (wide, has_identity, has_state) {
        (false, true, false) => "_catch_exception_raise",
        (false, false, true) => "_catch_exception_raise_state",
        (false, true, true) => "_catch_exception_raise_state_identity",
        (true, true, false) => "_catch_mach_exception_raise",
        (true, false, true) => "_catch_mach_exception_raise_state",
        (true, true, true) => "_catch_mach_exception_raise_state_identity",
        _ => return KERN_FAILURE,
    };
    let Some(address) = find_guest_export(symbol_name) else {
        return KERN_FAILURE;
    };
    unsafe {
        match (wide, has_identity, has_state) {
            (false, true, false) => {
                let handler: extern "C" fn(u32, u32, u32, i32, *const i32, u32) -> i32 = std::mem::transmute(address);
                handler(
                    exception_port,
                    thread_port,
                    task_port,
                    exception_type,
                    narrow_codes.as_ptr(),
                    narrow_codes.len() as u32,
                )
            }
            (false, false, true) => {
                let handler: extern "C" fn(
                    u32,
                    i32,
                    *const i32,
                    u32,
                    *mut i32,
                    *const u32,
                    u32,
                    *mut u32,
                    *mut u32,
                ) -> i32 = std::mem::transmute(address);
                handler(
                    exception_port,
                    exception_type,
                    narrow_codes.as_ptr(),
                    narrow_codes.len() as u32,
                    flavor as *mut i32,
                    old_words.as_ptr(),
                    old_words.len() as u32,
                    new_words.as_mut_ptr(),
                    new_count as *mut u32,
                )
            }
            (false, true, true) => {
                let handler: extern "C" fn(
                    u32,
                    u32,
                    u32,
                    i32,
                    *const i32,
                    u32,
                    *mut i32,
                    *const u32,
                    u32,
                    *mut u32,
                    *mut u32,
                ) -> i32 = std::mem::transmute(address);
                handler(
                    exception_port,
                    thread_port,
                    task_port,
                    exception_type,
                    narrow_codes.as_ptr(),
                    narrow_codes.len() as u32,
                    flavor as *mut i32,
                    old_words.as_ptr(),
                    old_words.len() as u32,
                    new_words.as_mut_ptr(),
                    new_count as *mut u32,
                )
            }
            (true, true, false) => {
                let handler: extern "C" fn(u32, u32, u32, i32, *const i64, u32) -> i32 = std::mem::transmute(address);
                handler(
                    exception_port,
                    thread_port,
                    task_port,
                    exception_type,
                    wide_codes.as_ptr(),
                    wide_codes.len() as u32,
                )
            }
            (true, false, true) => {
                let handler: extern "C" fn(
                    u32,
                    i32,
                    *const i64,
                    u32,
                    *mut i32,
                    *const u32,
                    u32,
                    *mut u32,
                    *mut u32,
                ) -> i32 = std::mem::transmute(address);
                handler(
                    exception_port,
                    exception_type,
                    wide_codes.as_ptr(),
                    wide_codes.len() as u32,
                    flavor as *mut i32,
                    old_words.as_ptr(),
                    old_words.len() as u32,
                    new_words.as_mut_ptr(),
                    new_count as *mut u32,
                )
            }
            (true, true, true) => {
                let handler: extern "C" fn(
                    u32,
                    u32,
                    u32,
                    i32,
                    *const i64,
                    u32,
                    *mut i32,
                    *const u32,
                    u32,
                    *mut u32,
                    *mut u32,
                ) -> i32 = std::mem::transmute(address);
                handler(
                    exception_port,
                    thread_port,
                    task_port,
                    exception_type,
                    wide_codes.as_ptr(),
                    wide_codes.len() as u32,
                    flavor as *mut i32,
                    old_words.as_ptr(),
                    old_words.len() as u32,
                    new_words.as_mut_ptr(),
                    new_count as *mut u32,
                )
            }
            _ => KERN_FAILURE,
        }
    }
}

fn find_guest_export(linker_name: &str) -> Option<usize> {
    let files = images::all_images();
    files
        .iter()
        .find_map(|file| crate::loader::find_export(&files, file.number, linker_name).map(|(address, _)| address))
}

fn write_error_reply(reply_pointer: *mut MachMessageHeader, mut header: MachMessageHeader, code: i32) {
    header.size = (HEADER_BYTES + 12) as u32;
    let out = unsafe { std::slice::from_raw_parts_mut(reply_pointer as *mut u8, HEADER_BYTES + 12) };
    unsafe { (out.as_mut_ptr() as *mut MachMessageHeader).write_unaligned(header) };
    out[HEADER_BYTES..HEADER_BYTES + 8].copy_from_slice(&NDR_RECORD_BYTES);
    out[HEADER_BYTES + 8..HEADER_BYTES + 12].copy_from_slice(&code.to_le_bytes());
}
