//! 32-bit CoreFoundation bridges for `CFFileDescriptor`, `CFMachPort`, and `CFMessagePort`.
//!
//! Used by `super::register` to translate five-field port/file-descriptor contexts, message-port
//! request callbacks, and port invalidation callbacks for 32-bit iPhone games.
//!
//! Uses `super::core_foundation_run_loop`, `crate::apple::core_data::core_foundation`,
//! `arm32_bridge::engine::runtime`, and `super::{host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: port invalidation table, non-capturing port context/invalidation macros,
//! `register`, file-descriptor and port creation handlers, and message/invalidation trampolines.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Handler, Ret, Uc};

use crate::apple::core_data::core_foundation::CFPortContext;

use super::core_foundation_run_loop::{
    context_release_trampoline, context_table, object_flags_trampoline, store_five_field_context,
    write_five_field_context,
};
use super::{host_fn, object_to_guest, object_to_host};

macro_rules! get_port_context_handler {
    ($name:literal) => {{
        let handler: Handler = |uc, args| {
            let (port, out_address) = (object_to_host(args.u32()), args.u32());
            let Some(get) = host_fn!($name: unsafe extern "C" fn(usize, *mut CFPortContext)) else {
                return super::no_host_function(uc, $name);
            };
            let mut host_context = CFPortContext::default();
            unsafe { get(port, &mut host_context) };
            write_five_field_context(out_address, host_context.info);
            Ret::Void
        };
        handler
    }};
}

macro_rules! set_invalidation_handler {
    ($name:literal) => {{
        let handler: Handler = |uc, args| {
            let (port, callout) = (object_to_host(args.u32()), args.u32());
            type SetInvalidation = unsafe extern "C" fn(usize, Option<extern "C" fn(usize, usize)>);
            let Some(set) = host_fn!($name: SetInvalidation) else {
                return super::no_host_function(uc, $name);
            };
            port_invalidation_callbacks()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(port, callout);
            let callback = (callout != 0).then_some(port_invalidation_trampoline as extern "C" fn(usize, usize));
            unsafe { set(port, callback) };
            Ret::Void
        };
        handler
    }};
}

/// Registers all 11 `CFFileDescriptor`, `CFMachPort`, and `CFMessagePort` 32-bit bridges.
pub fn register() {
    super::super::function("CFFileDescriptorCreate", file_descriptor_create);
    super::super::function(
        "CFFileDescriptorGetContext",
        get_port_context_handler!("CFFileDescriptorGetContext"),
    );
    super::super::function("CFMachPortCreate", mach_port_create);
    super::super::function("CFMachPortCreateWithPort", mach_port_create_with_port);
    super::super::function(
        "CFMachPortGetContext",
        get_port_context_handler!("CFMachPortGetContext"),
    );
    super::super::function("CFMachPortGetInvalidationCallBack", port_get_invalidation_callback);
    super::super::function(
        "CFMachPortSetInvalidationCallBack",
        set_invalidation_handler!("CFMachPortSetInvalidationCallBack"),
    );
    super::super::function("CFMessagePortCreateLocal", message_port_create_local);
    super::super::function(
        "CFMessagePortGetContext",
        get_port_context_handler!("CFMessagePortGetContext"),
    );
    super::super::function("CFMessagePortGetInvalidationCallBack", port_get_invalidation_callback);
    super::super::function(
        "CFMessagePortSetInvalidationCallBack",
        set_invalidation_handler!("CFMessagePortSetInvalidationCallBack"),
    );
}

fn port_invalidation_callbacks() -> &'static Mutex<HashMap<usize, u32>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, u32>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn build_port_context(key: usize) -> CFPortContext {
    CFPortContext {
        version: 0,
        info: key,
        retain: None,
        release: Some(context_release_trampoline),
        copy_description: None,
    }
}

fn file_descriptor_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, descriptor, close_on_invalidate, callout, context_address) =
        (args.u32(), args.i32(), args.u32() & 0xFF != 0, args.u32(), args.u32());
    type Create = unsafe extern "C" fn(
        usize,
        i32,
        bool,
        Option<extern "C" fn(usize, usize, usize)>,
        *const CFPortContext,
    ) -> usize;
    let Some(create) = host_fn!("CFFileDescriptorCreate": Create) else {
        return super::no_host_function(uc, "CFFileDescriptorCreate");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_port_context(key);
    let callback = (callout != 0).then_some(object_flags_trampoline as extern "C" fn(usize, usize, usize));
    let created = unsafe { create(0, descriptor, close_on_invalidate, callback, &host_context) };
    if created == 0 {
        context_release_trampoline(key);
    }
    Ret::U32(object_to_guest(created))
}

fn mach_port_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, callout, context_address, should_free_address) = (args.u32(), args.u32(), args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, usize, *const CFPortContext, *mut bool) -> usize;
    let Some(create) = host_fn!("CFMachPortCreate": Create) else {
        return super::no_host_function(uc, "CFMachPortCreate");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_port_context(key);
    let mut should_free = false;
    let created = unsafe { create(0, 0, &host_context, &mut should_free) };
    if created == 0 {
        context_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key);
    }
    if should_free_address != 0 {
        mem().write_u8(should_free_address, u8::from(should_free));
    }
    Ret::U32(object_to_guest(created))
}

fn mach_port_create_with_port(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, port_number, callout, context_address, should_free_address) =
        (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, u32, usize, *const CFPortContext, *mut bool) -> usize;
    let Some(create) = host_fn!("CFMachPortCreateWithPort": Create) else {
        return super::no_host_function(uc, "CFMachPortCreateWithPort");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_port_context(key);
    let mut should_free = false;
    let created = unsafe { create(0, port_number, 0, &host_context, &mut should_free) };
    if created == 0 {
        context_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key);
    }
    if should_free_address != 0 {
        mem().write_u8(should_free_address, u8::from(should_free));
    }
    Ret::U32(object_to_guest(created))
}

fn message_port_create_local(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, name, callout, context_address, should_free_address) = (
        args.u32(),
        object_to_host(args.u32()),
        args.u32(),
        args.u32(),
        args.u32(),
    );
    type Create = unsafe extern "C" fn(
        usize,
        usize,
        Option<extern "C" fn(usize, i32, usize, usize) -> usize>,
        *const CFPortContext,
        *mut bool,
    ) -> usize;
    let Some(create) = host_fn!("CFMessagePortCreateLocal": Create) else {
        return super::no_host_function(uc, "CFMessagePortCreateLocal");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = build_port_context(key);
    let callback =
        (callout != 0).then_some(message_port_trampoline as extern "C" fn(usize, i32, usize, usize) -> usize);
    let mut should_free = false;
    let created = unsafe { create(0, name, callback, &host_context, &mut should_free) };
    if created == 0 {
        context_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key);
    }
    if should_free_address != 0 {
        mem().write_u8(should_free_address, u8::from(should_free));
    }
    Ret::U32(object_to_guest(created))
}

fn port_get_invalidation_callback(_uc: &mut Uc, args: &mut Args) -> Ret {
    let port = object_to_host(args.u32());
    let callback = port_invalidation_callbacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .copied()
        .unwrap_or(0);
    Ret::U32(callback)
}

extern "C" fn message_port_trampoline(local: usize, message_id: i32, payload: usize, key: usize) -> usize {
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(record) = record else {
        return 0;
    };
    if record.callout == 0 {
        return 0;
    }
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    super::super::call(
        engine,
        record.callout,
        &[
            object_to_guest(local),
            message_id as u32,
            object_to_guest(payload),
            record.info,
        ],
    )
    .map_or(0, |reply| object_to_host(reply as u32))
}

extern "C" fn port_invalidation_trampoline(port: usize, key: usize) {
    let callout = port_invalidation_callbacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&port)
        .copied()
        .unwrap_or(0);
    if callout == 0 {
        return;
    }
    let info = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .map_or(0, |record| record.info);
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let _ = super::super::call(engine, callout, &[object_to_guest(port), info]);
}
