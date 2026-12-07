//! 32-bit CoreFoundation `CFRunLoop` bridges and shared five-field context storage.
//!
//! Used by `super::register`, `super::core_foundation_ports`, and `super::core_foundation_sockets`.
//! Translates guest ARMv7 observer, source, and timer context structs plus guest handler blocks
//! into host CoreFoundation calls.
//!
//! Uses `crate::apple::core_data::core_foundation`, `arm32_bridge::engine::runtime`, and
//! `super::{host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: shared `GuestContextRecord` table, `register`, shared `pub(super)`
//! five-field context helpers and release/observer trampolines, `CFRunLoop*` handlers, and
//! private timer/source trampolines.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use crate::apple::core_data::core_foundation::{
    CFRunLoopObserverContext, CFRunLoopSourceContext, CFRunLoopTimerContext,
};

use super::core_foundation_collections::{next_context_key, WORD_SIZE};
use super::{host_fn, object_to_guest, object_to_host};

#[derive(Clone, Copy, Default)]
pub(super) struct GuestContextRecord {
    pub version: u32,
    pub info: u32,
    pub retain: u32,
    pub release: u32,
    pub copy_description: u32,
    pub callout: u32,
    pub schedule: u32,
    pub cancel: u32,
    pub perform: u32,
}

/// Registers all 9 `CFRunLoop` observer, source, timer, and block 32-bit bridges.
pub fn register() {
    super::super::function("CFRunLoopObserverCreate", observer_create);
    super::super::function("CFRunLoopObserverCreateWithHandler", observer_create_with_handler);
    super::super::function("CFRunLoopObserverGetContext", observer_get_context);
    super::super::function("CFRunLoopPerformBlock", perform_block);
    super::super::function("CFRunLoopSourceCreate", source_create);
    super::super::function("CFRunLoopSourceGetContext", source_get_context);
    super::super::function("CFRunLoopTimerCreate", timer_create);
    super::super::function("CFRunLoopTimerCreateWithHandler", timer_create_with_handler);
    super::super::function("CFRunLoopTimerGetContext", timer_get_context);
}

/// Returns the shared table of active guest five-field CoreFoundation context records.
pub(super) fn context_table() -> &'static Mutex<HashMap<usize, GuestContextRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestContextRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Reads a standard 5-field 32-bit CoreFoundation context struct and calls `retain` if present.
pub(super) fn store_five_field_context(context_address: u32, callout: u32) -> usize {
    let mut record = if context_address != 0 {
        GuestContextRecord {
            version: mem().read_u32(context_address),
            info: mem().read_u32(context_address + WORD_SIZE),
            retain: mem().read_u32(context_address + WORD_SIZE * 2),
            release: mem().read_u32(context_address + WORD_SIZE * 3),
            copy_description: mem().read_u32(context_address + WORD_SIZE * 4),
            callout,
            ..GuestContextRecord::default()
        }
    } else {
        GuestContextRecord {
            callout,
            ..GuestContextRecord::default()
        }
    };
    if record.retain != 0 {
        let _guard = runtime::hold_gil();
        let engine = runtime::engine();
        if let Ok(retained) = super::super::call(engine, record.retain, &[record.info]) {
            record.info = retained as u32;
        }
    }
    let key = next_context_key();
    context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, record);
    key
}

/// Writes the original 5-field 32-bit CoreFoundation context record back to guest memory.
pub(super) fn write_five_field_context(out_address: u32, key: usize) {
    if out_address == 0 {
        return;
    }
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied()
        .unwrap_or_default();
    mem().write_u32(out_address, record.version);
    mem().write_u32(out_address + WORD_SIZE, record.info);
    mem().write_u32(out_address + WORD_SIZE * 2, record.retain);
    mem().write_u32(out_address + WORD_SIZE * 3, record.release);
    mem().write_u32(out_address + WORD_SIZE * 4, record.copy_description);
}

/// Shared host release trampoline freeing a guest context record and calling its `release` hook.
pub(super) extern "C" fn context_release_trampoline(key: usize) {
    let removed = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key);
    if let Some(record) = removed {
        if record.release != 0 {
            let _guard = runtime::hold_gil();
            let engine = runtime::engine();
            let _ = super::super::call(engine, record.release, &[record.info]);
        }
    }
}

/// Shared host-to-guest trampoline for `(object, flags, info)` callbacks (observer, file descriptor, stream).
pub(super) extern "C" fn object_flags_trampoline(object: usize, flags: usize, key: usize) {
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(record) = record else {
        return;
    };
    if record.callout == 0 {
        return;
    }
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let _ = super::super::call(
        engine,
        record.callout,
        &[object_to_guest(object), flags as u32, record.info],
    );
}

fn observer_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, activities, repeats, order, callout, context_address) = (
        args.u32(),
        args.u32() as usize,
        args.u32() & 0xFF != 0,
        args.i32() as isize,
        args.u32(),
        args.u32(),
    );
    type Create = unsafe extern "C" fn(
        usize,
        usize,
        bool,
        isize,
        Option<extern "C" fn(usize, usize, usize)>,
        *const CFRunLoopObserverContext,
    ) -> usize;
    let Some(create) = host_fn!("CFRunLoopObserverCreate": Create) else {
        return super::no_host_function(uc, "CFRunLoopObserverCreate");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = CFRunLoopObserverContext {
        version: 0,
        info: key,
        retain: None,
        release: Some(context_release_trampoline),
        copy_description: None,
    };
    let callback = (callout != 0).then_some(object_flags_trampoline as extern "C" fn(usize, usize, usize));
    Ret::U32(object_to_guest(unsafe {
        create(0, activities, repeats, order, callback, &host_context)
    }))
}

fn observer_create_with_handler(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, activities, repeats, order, guest_block) = (
        args.u32(),
        args.u32() as usize,
        args.u32() & 0xFF != 0,
        args.i32() as isize,
        args.u32(),
    );
    type Create = unsafe extern "C" fn(usize, usize, bool, isize, usize) -> usize;
    let Some(create) = host_fn!("CFRunLoopObserverCreateWithHandler": Create) else {
        return super::no_host_function(uc, "CFRunLoopObserverCreateWithHandler");
    };
    let created = crate::iphone_32bit::objects::wire::with_promoted_block(uc, guest_block, c"v@?@I", |block| unsafe {
        create(0, activities, repeats, order, block)
    });
    Ret::U32(object_to_guest(created))
}

fn observer_get_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (observer, out_address) = (object_to_host(args.u32()), args.u32());
    type GetContext = unsafe extern "C" fn(usize, *mut CFRunLoopObserverContext);
    let Some(get) = host_fn!("CFRunLoopObserverGetContext": GetContext) else {
        return super::no_host_function(uc, "CFRunLoopObserverGetContext");
    };
    let mut host_context = CFRunLoopObserverContext::default();
    unsafe { get(observer, &mut host_context) };
    write_five_field_context(out_address, host_context.info);
    Ret::Void
}

fn perform_block(uc: &mut Uc, args: &mut Args) -> Ret {
    let (run_loop, mode, guest_block) = (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
    type Perform = unsafe extern "C" fn(usize, usize, usize);
    let Some(perform) = host_fn!("CFRunLoopPerformBlock": Perform) else {
        return super::no_host_function(uc, "CFRunLoopPerformBlock");
    };
    crate::iphone_32bit::objects::wire::with_promoted_block(uc, guest_block, c"v@?", |block| unsafe {
        perform(run_loop, mode, block)
    });
    Ret::Void
}

fn source_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, order, context_address) = (args.u32(), args.i32() as isize, args.u32());
    type Create = unsafe extern "C" fn(usize, isize, *const CFRunLoopSourceContext) -> usize;
    let Some(create) = host_fn!("CFRunLoopSourceCreate": Create) else {
        return super::no_host_function(uc, "CFRunLoopSourceCreate");
    };
    let key = store_five_field_context(context_address, 0);
    let (schedule, cancel, perform) = if context_address != 0 {
        (
            mem().read_u32(context_address + WORD_SIZE * 7),
            mem().read_u32(context_address + WORD_SIZE * 8),
            mem().read_u32(context_address + WORD_SIZE * 9),
        )
    } else {
        (0, 0, 0)
    };
    if let Some(entry) = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&key)
    {
        entry.schedule = schedule;
        entry.cancel = cancel;
        entry.perform = perform;
    }
    let host_context = CFRunLoopSourceContext {
        version: 0,
        info: key,
        retain: None,
        release: Some(context_release_trampoline),
        copy_description: None,
        equal: None,
        hash: None,
        schedule: (schedule != 0).then_some(source_schedule_trampoline),
        cancel: (cancel != 0).then_some(source_cancel_trampoline),
        perform: (perform != 0).then_some(source_perform_trampoline),
    };
    Ret::U32(object_to_guest(unsafe { create(0, order, &host_context) }))
}

fn source_get_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (source, out_address) = (object_to_host(args.u32()), args.u32());
    type GetContext = unsafe extern "C" fn(usize, *mut CFRunLoopSourceContext);
    let Some(get) = host_fn!("CFRunLoopSourceGetContext": GetContext) else {
        return super::no_host_function(uc, "CFRunLoopSourceGetContext");
    };
    let mut host_context = CFRunLoopSourceContext::default();
    unsafe { get(source, &mut host_context) };
    if out_address != 0 {
        write_five_field_context(out_address, host_context.info);
        let record = context_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&host_context.info)
            .copied()
            .unwrap_or_default();
        mem().write_u32(out_address + WORD_SIZE * 5, 0);
        mem().write_u32(out_address + WORD_SIZE * 6, 0);
        mem().write_u32(out_address + WORD_SIZE * 7, record.schedule);
        mem().write_u32(out_address + WORD_SIZE * 8, record.cancel);
        mem().write_u32(out_address + WORD_SIZE * 9, record.perform);
    }
    Ret::Void
}

fn timer_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let _allocator = args.u32();
    let fire_date = args.f64();
    let interval = args.f64();
    let flags = args.u32() as usize;
    let order = args.i32() as isize;
    let callout = args.u32();
    let context_address = args.u32();
    type Create = unsafe extern "C" fn(
        usize,
        f64,
        f64,
        usize,
        isize,
        Option<extern "C" fn(usize, usize)>,
        *const CFRunLoopTimerContext,
    ) -> usize;
    let Some(create) = host_fn!("CFRunLoopTimerCreate": Create) else {
        return super::no_host_function(uc, "CFRunLoopTimerCreate");
    };
    let key = store_five_field_context(context_address, callout);
    let host_context = CFRunLoopTimerContext {
        version: 0,
        info: key,
        retain: None,
        release: Some(context_release_trampoline),
        copy_description: None,
    };
    let callback = (callout != 0).then_some(timer_trampoline as extern "C" fn(usize, usize));
    Ret::U32(object_to_guest(unsafe {
        create(0, fire_date, interval, flags, order, callback, &host_context)
    }))
}

fn timer_create_with_handler(uc: &mut Uc, args: &mut Args) -> Ret {
    let _allocator = args.u32();
    let fire_date = args.f64();
    let interval = args.f64();
    let flags = args.u32() as usize;
    let order = args.i32() as isize;
    let guest_block = args.u32();
    type Create = unsafe extern "C" fn(usize, f64, f64, usize, isize, usize) -> usize;
    let Some(create) = host_fn!("CFRunLoopTimerCreateWithHandler": Create) else {
        return super::no_host_function(uc, "CFRunLoopTimerCreateWithHandler");
    };
    let created = crate::iphone_32bit::objects::wire::with_promoted_block(uc, guest_block, c"v@?@", |block| unsafe {
        create(0, fire_date, interval, flags, order, block)
    });
    Ret::U32(object_to_guest(created))
}

fn timer_get_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (timer, out_address) = (object_to_host(args.u32()), args.u32());
    type GetContext = unsafe extern "C" fn(usize, *mut CFRunLoopTimerContext);
    let Some(get) = host_fn!("CFRunLoopTimerGetContext": GetContext) else {
        return super::no_host_function(uc, "CFRunLoopTimerGetContext");
    };
    let mut host_context = CFRunLoopTimerContext::default();
    unsafe { get(timer, &mut host_context) };
    write_five_field_context(out_address, host_context.info);
    Ret::Void
}

extern "C" fn timer_trampoline(timer: usize, key: usize) {
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(record) = record else {
        return;
    };
    if record.callout == 0 {
        return;
    }
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let _ = super::super::call(engine, record.callout, &[object_to_guest(timer), record.info]);
}

extern "C" fn source_schedule_trampoline(key: usize, run_loop: usize, mode: usize) {
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(record) = record else {
        return;
    };
    if record.schedule != 0 {
        let _guard = runtime::hold_gil();
        let engine = runtime::engine();
        let _ = super::super::call(
            engine,
            record.schedule,
            &[record.info, object_to_guest(run_loop), object_to_guest(mode)],
        );
    }
}

extern "C" fn source_cancel_trampoline(key: usize, run_loop: usize, mode: usize) {
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(record) = record else {
        return;
    };
    if record.cancel != 0 {
        let _guard = runtime::hold_gil();
        let engine = runtime::engine();
        let _ = super::super::call(
            engine,
            record.cancel,
            &[record.info, object_to_guest(run_loop), object_to_guest(mode)],
        );
    }
}

extern "C" fn source_perform_trampoline(key: usize) {
    let record = context_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(record) = record else {
        return;
    };
    if record.perform != 0 {
        let _guard = runtime::hold_gil();
        let engine = runtime::engine();
        let _ = super::super::call(engine, record.perform, &[record.info]);
    }
}
