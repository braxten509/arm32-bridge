//! 32-bit CoreFoundation bridges for `CFSocket`, `CFReadStream`, and `CFWriteStream`.
//!
//! Used by `super::register` to marshal 32-bit `CFSocketSignature` (16 bytes), `CFSocketContext`,
//! `CFStreamClientContext`, `CFStreamError` (8-byte `sret` return on ARMv7), and
//! `CFReadStreamGetBuffer` (reusing a growing per-stream guest buffer when bytes live outside
//! guest memory).
//!
//! Uses `super::core_foundation_run_loop` (shared 5-field context helpers and
//! `object_flags_trampoline`), `crate::apple::core_data::core_foundation`,
//! `arm32_bridge::engine::runtime`, and `super::{guest_pointer, host_fn, object_to_guest,
//! object_to_host}`.
//!
//! Main parts, in order: stream buffer cache, non-capturing stream error/client macros, `register`,
//! signature/context helpers, `CFSocket` handlers, and `CFStream` handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Handler, Ret, Uc};

use crate::apple::core_data::core_foundation::{
    CFSocketContext, CFSocketSignature, CFStreamClientContext, CFStreamError,
};

use super::core_foundation_collections::WORD_SIZE;
use super::core_foundation_run_loop::{
    context_release_trampoline, object_flags_trampoline, store_five_field_context, write_five_field_context,
};
use super::{guest_pointer, host_fn, object_to_guest, object_to_host};

#[derive(Clone, Copy)]
struct GuestStreamBuffer {
    guest_address: u32,
    capacity_bytes: usize,
}

macro_rules! stream_get_error_handler {
    ($name:literal) => {{
        let handler: Handler = |uc, args| {
            let (out_address, stream) = (args.u32(), object_to_host(args.u32()));
            let Some(get_error) = host_fn!($name: unsafe extern "C" fn(usize) -> CFStreamError) else {
                return super::no_host_function(uc, $name);
            };
            let error = unsafe { get_error(stream) };
            if out_address != 0 {
                mem().write_u32(out_address, error.domain as i32 as u32);
                mem().write_u32(out_address + WORD_SIZE, error.error as u32);
            }
            Ret::U32(out_address)
        };
        handler
    }};
}

macro_rules! stream_set_client_handler {
    ($name:literal) => {{
        let handler: Handler = |uc, args| {
            let (stream, events, callback, context_address) =
                (object_to_host(args.u32()), args.u32() as usize, args.u32(), args.u32());
            type SetClient = unsafe extern "C" fn(
                usize,
                usize,
                Option<extern "C" fn(usize, usize, usize)>,
                *const CFStreamClientContext,
            ) -> bool;
            let Some(set_client) = host_fn!($name: SetClient) else {
                return super::no_host_function(uc, $name);
            };
            if callback == 0 {
                return Ret::U32(u32::from(unsafe {
                    set_client(stream, events, None, std::ptr::null())
                }));
            }
            let key = store_five_field_context(context_address, callback);
            let host_context = CFStreamClientContext {
                version: 0,
                info: key,
                retain: None,
                release: Some(context_release_trampoline),
                copy_description: None,
            };
            let succeeded = unsafe { set_client(stream, events, Some(object_flags_trampoline), &host_context) };
            if !succeeded {
                context_release_trampoline(key);
            }
            Ret::U32(u32::from(succeeded))
        };
        handler
    }};
}

/// Registers all 10 `CFSocket*` and 6 `CFStream*`/`CFReadStream*`/`CFWriteStream*` 32-bit bridges.
pub fn register() {
    super::super::function("CFSocketCreate", socket_create);
    super::super::function("CFSocketCreateWithNative", socket_create_with_native);
    super::super::function("CFSocketCreateWithSocketSignature", socket_create_with_signature);
    super::super::function(
        "CFSocketCreateConnectedToSocketSignature",
        socket_create_connected_to_signature,
    );
    super::super::function("CFSocketGetContext", socket_get_context);
    super::super::function("CFSocketRegisterValue", socket_register_value);
    super::super::function("CFSocketCopyRegisteredValue", socket_copy_registered_value);
    super::super::function("CFSocketRegisterSocketSignature", socket_register_signature);
    super::super::function(
        "CFSocketCopyRegisteredSocketSignature",
        socket_copy_registered_signature,
    );
    super::super::function("CFSocketUnregister", socket_unregister);

    super::super::function("CFReadStreamGetBuffer", read_stream_get_buffer);
    super::super::function(
        "CFReadStreamGetError",
        stream_get_error_handler!("CFReadStreamGetError"),
    );
    super::super::function(
        "CFWriteStreamGetError",
        stream_get_error_handler!("CFWriteStreamGetError"),
    );
    super::super::function(
        "CFReadStreamSetClient",
        stream_set_client_handler!("CFReadStreamSetClient"),
    );
    super::super::function(
        "CFWriteStreamSetClient",
        stream_set_client_handler!("CFWriteStreamSetClient"),
    );
    super::super::function(
        "CFStreamCreatePairWithPeerSocketSignature",
        stream_create_pair_with_peer_signature,
    );
}

fn read_buffer_cache() -> &'static Mutex<HashMap<usize, GuestStreamBuffer>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestStreamBuffer>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn read_signature(address: u32) -> Option<CFSocketSignature> {
    if address == 0 {
        return None;
    }
    Some(CFSocketSignature {
        protocol_family: mem().read_u32(address) as i32,
        socket_type: mem().read_u32(address + WORD_SIZE) as i32,
        protocol: mem().read_u32(address + WORD_SIZE * 2) as i32,
        address: object_to_host(mem().read_u32(address + WORD_SIZE * 3)),
    })
}

fn write_signature(address: u32, signature: CFSocketSignature) {
    if address == 0 {
        return;
    }
    mem().write_u32(address, signature.protocol_family as u32);
    mem().write_u32(address + WORD_SIZE, signature.socket_type as u32);
    mem().write_u32(address + WORD_SIZE * 2, signature.protocol as u32);
    mem().write_u32(address + WORD_SIZE * 3, object_to_guest(signature.address));
}

fn build_socket_context(key: usize) -> CFSocketContext {
    CFSocketContext {
        version: 0,
        info: key,
        retain: None,
        release: Some(context_release_trampoline),
        copy_description: None,
    }
}

fn signature_pointer(signature: &Option<CFSocketSignature>) -> *const CFSocketSignature {
    signature.as_ref().map_or(std::ptr::null(), std::ptr::from_ref)
}

fn socket_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, family, kind, protocol, callback_types, callout, context_address) = (
        args.u32(),
        args.i32(),
        args.i32(),
        args.i32(),
        args.u32() as usize,
        args.u32(),
        args.u32(),
    );
    type Create = unsafe extern "C" fn(usize, i32, i32, i32, usize, usize, *const CFSocketContext) -> usize;
    let Some(create) = host_fn!("CFSocketCreate": Create) else {
        return super::no_host_function(uc, "CFSocketCreate");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_socket_context(key);
    let created = unsafe { create(0, family, kind, protocol, callback_types, 0, &host_context) };
    if created == 0 {
        context_release_trampoline(key);
    }
    Ret::U32(object_to_guest(created))
}

fn socket_create_with_native(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, native, callback_types, callout, context_address) =
        (args.u32(), args.i32(), args.u32() as usize, args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, i32, usize, usize, *const CFSocketContext) -> usize;
    let Some(create) = host_fn!("CFSocketCreateWithNative": Create) else {
        return super::no_host_function(uc, "CFSocketCreateWithNative");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_socket_context(key);
    let created = unsafe { create(0, native, callback_types, 0, &host_context) };
    if created == 0 {
        context_release_trampoline(key);
    }
    Ret::U32(object_to_guest(created))
}

fn socket_create_with_signature(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, signature_address, callback_types, callout, context_address) =
        (args.u32(), args.u32(), args.u32() as usize, args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, *const CFSocketSignature, usize, usize, *const CFSocketContext) -> usize;
    let Some(create) = host_fn!("CFSocketCreateWithSocketSignature": Create) else {
        return super::no_host_function(uc, "CFSocketCreateWithSocketSignature");
    };
    let Some(signature) = read_signature(signature_address) else {
        return Ret::U32(0);
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_socket_context(key);
    let created = unsafe { create(0, &signature, callback_types, 0, &host_context) };
    if created == 0 {
        context_release_trampoline(key);
    }
    Ret::U32(object_to_guest(created))
}

fn socket_create_connected_to_signature(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, signature_address, callback_types, callout, context_address) =
        (args.u32(), args.u32(), args.u32() as usize, args.u32(), args.u32());
    let timeout = args.f64();
    type Create =
        unsafe extern "C" fn(usize, *const CFSocketSignature, usize, usize, *const CFSocketContext, f64) -> usize;
    let Some(create) = host_fn!("CFSocketCreateConnectedToSocketSignature": Create) else {
        return super::no_host_function(uc, "CFSocketCreateConnectedToSocketSignature");
    };
    let Some(signature) = read_signature(signature_address) else {
        return Ret::U32(0);
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_socket_context(key);
    let created = unsafe { create(0, &signature, callback_types, 0, &host_context, timeout) };
    if created == 0 {
        context_release_trampoline(key);
    }
    Ret::U32(object_to_guest(created))
}

fn socket_get_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (socket, out_address) = (object_to_host(args.u32()), args.u32());
    type GetContext = unsafe extern "C" fn(usize, *mut CFSocketContext);
    let Some(get) = host_fn!("CFSocketGetContext": GetContext) else {
        return super::no_host_function(uc, "CFSocketGetContext");
    };
    let mut host_context = CFSocketContext::default();
    unsafe { get(socket, &mut host_context) };
    write_five_field_context(out_address, host_context.info);
    Ret::Void
}

fn socket_register_value(uc: &mut Uc, args: &mut Args) -> Ret {
    let server_signature = read_signature(args.u32());
    let timeout = args.f64();
    let name = object_to_host(args.u32());
    let value = object_to_host(args.u32());
    type RegisterValue = unsafe extern "C" fn(*const CFSocketSignature, f64, usize, usize) -> isize;
    let Some(register_value) = host_fn!("CFSocketRegisterValue": RegisterValue) else {
        return super::no_host_function(uc, "CFSocketRegisterValue");
    };
    Ret::U32(unsafe { register_value(signature_pointer(&server_signature), timeout, name, value) } as u32)
}

fn socket_copy_registered_value(uc: &mut Uc, args: &mut Args) -> Ret {
    let server_signature = read_signature(args.u32());
    let timeout = args.f64();
    let name = object_to_host(args.u32());
    let value_out = args.u32();
    let address_out = args.u32();
    type CopyValue = unsafe extern "C" fn(*const CFSocketSignature, f64, usize, *mut usize, *mut usize) -> isize;
    let Some(copy_value) = host_fn!("CFSocketCopyRegisteredValue": CopyValue) else {
        return super::no_host_function(uc, "CFSocketCopyRegisteredValue");
    };
    let (mut value, mut address) = (0usize, 0usize);
    let status = unsafe {
        copy_value(
            signature_pointer(&server_signature),
            timeout,
            name,
            &mut value,
            &mut address,
        )
    };
    if status == 0 {
        if value_out != 0 {
            mem().write_u32(value_out, object_to_guest(value));
        }
        if address_out != 0 {
            mem().write_u32(address_out, object_to_guest(address));
        }
    }
    Ret::U32(status as u32)
}

fn socket_register_signature(uc: &mut Uc, args: &mut Args) -> Ret {
    let server_signature = read_signature(args.u32());
    let timeout = args.f64();
    let name = object_to_host(args.u32());
    let signature = read_signature(args.u32());
    type RegisterSignature =
        unsafe extern "C" fn(*const CFSocketSignature, f64, usize, *const CFSocketSignature) -> isize;
    let Some(register_signature) = host_fn!("CFSocketRegisterSocketSignature": RegisterSignature) else {
        return super::no_host_function(uc, "CFSocketRegisterSocketSignature");
    };
    let status = unsafe {
        register_signature(
            signature_pointer(&server_signature),
            timeout,
            name,
            signature_pointer(&signature),
        )
    };
    Ret::U32(status as u32)
}

fn socket_copy_registered_signature(uc: &mut Uc, args: &mut Args) -> Ret {
    let server_signature = read_signature(args.u32());
    let timeout = args.f64();
    let name = object_to_host(args.u32());
    let signature_out = args.u32();
    let address_out = args.u32();
    type CopySignature =
        unsafe extern "C" fn(*const CFSocketSignature, f64, usize, *mut CFSocketSignature, *mut usize) -> isize;
    let Some(copy_signature) = host_fn!("CFSocketCopyRegisteredSocketSignature": CopySignature) else {
        return super::no_host_function(uc, "CFSocketCopyRegisteredSocketSignature");
    };
    let mut signature = CFSocketSignature::default();
    let mut address = 0usize;
    let status = unsafe {
        copy_signature(
            signature_pointer(&server_signature),
            timeout,
            name,
            &mut signature,
            &mut address,
        )
    };
    if status == 0 {
        write_signature(signature_out, signature);
        if address_out != 0 {
            mem().write_u32(address_out, object_to_guest(address));
        }
    }
    Ret::U32(status as u32)
}

fn socket_unregister(uc: &mut Uc, args: &mut Args) -> Ret {
    let server_signature = read_signature(args.u32());
    let timeout = args.f64();
    let name = object_to_host(args.u32());
    type Unregister = unsafe extern "C" fn(*const CFSocketSignature, f64, usize) -> isize;
    let Some(unregister) = host_fn!("CFSocketUnregister": Unregister) else {
        return super::no_host_function(uc, "CFSocketUnregister");
    };
    Ret::U32(unsafe { unregister(signature_pointer(&server_signature), timeout, name) } as u32)
}

fn read_stream_get_buffer(uc: &mut Uc, args: &mut Args) -> Ret {
    let (stream, maximum_bytes, read_count_out) = (object_to_host(args.u32()), args.i32() as isize, args.u32());
    type GetBuffer = unsafe extern "C" fn(usize, isize, *mut isize) -> *const u8;
    let Some(get_buffer) = host_fn!("CFReadStreamGetBuffer": GetBuffer) else {
        return super::no_host_function(uc, "CFReadStreamGetBuffer");
    };
    let mut available = 0isize;
    let host_pointer = unsafe { get_buffer(stream, maximum_bytes, &mut available) };
    if read_count_out != 0 {
        mem().write_u32(read_count_out, available as i32 as u32);
    }
    if host_pointer.is_null() || available <= 0 {
        return Ret::U32(0);
    }
    let existing_guest = guest_pointer(host_pointer as usize);
    if existing_guest != 0 {
        return Ret::U32(existing_guest);
    }
    let byte_count = available as usize;
    let slice = unsafe { std::slice::from_raw_parts(host_pointer, byte_count) };
    let guest_address = {
        let mut cache = read_buffer_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let needs_allocation = cache.get(&stream).is_none_or(|entry| entry.capacity_bytes < byte_count);
        if needs_allocation {
            let allocated = super::super::alloc_permanent(byte_count as u32, 1);
            cache.insert(
                stream,
                GuestStreamBuffer {
                    guest_address: allocated,
                    capacity_bytes: byte_count,
                },
            );
            allocated
        } else {
            cache[&stream].guest_address
        }
    };
    mem().write_bytes(guest_address, slice);
    Ret::U32(guest_address)
}

fn stream_create_pair_with_peer_signature(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, signature_address, read_out, write_out) = (args.u32(), args.u32(), args.u32(), args.u32());
    type CreatePair = unsafe extern "C" fn(usize, *const CFSocketSignature, *mut usize, *mut usize);
    let Some(create_pair) = host_fn!("CFStreamCreatePairWithPeerSocketSignature": CreatePair) else {
        return super::no_host_function(uc, "CFStreamCreatePairWithPeerSocketSignature");
    };
    let signature = read_signature(signature_address);
    let (mut read_stream, mut write_stream) = (0usize, 0usize);
    unsafe {
        create_pair(
            0,
            signature_pointer(&signature),
            if read_out != 0 {
                &mut read_stream
            } else {
                std::ptr::null_mut()
            },
            if write_out != 0 {
                &mut write_stream
            } else {
                std::ptr::null_mut()
            },
        );
    }
    if read_out != 0 {
        mem().write_u32(read_out, object_to_guest(read_stream));
    }
    if write_out != 0 {
        mem().write_u32(write_out, object_to_guest(write_stream));
    }
    Ret::Void
}
