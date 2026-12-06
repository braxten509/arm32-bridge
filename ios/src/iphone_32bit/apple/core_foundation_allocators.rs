//! 32-bit CoreFoundation bridges for `CFAllocator`, `CFNotificationCenter`, and `CFPlugIn`.
//!
//! Used by `super::register` to translate guest `CFAllocatorContext` callbacks (mapping host
//! pointers back to guest addresses via `super::guest_pointer`), track guest notification
//! observers across add/post/remove calls, and bridge `CFPlugIn` factory/instance calls.
//!
//! Uses `crate::apple::core_data::{core_foundation, string}`, `arm32_bridge::engine::runtime`,
//! and `super::{guest_pointer, host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: allocator and notification context tables, `register`, allocator
//! handlers, notification center handlers, plug-in handlers, and host-to-guest trampolines.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use crate::apple::core_data::core_foundation::CFAllocatorContext;
use crate::apple::core_data::string;

use super::core_foundation_collections::{next_context_key, WORD_SIZE};
use super::{guest_pointer, host_fn, object_to_guest, object_to_host};

#[derive(Clone, Copy, Default)]
struct GuestAllocatorContext {
    version: u32,
    info: u32,
    retain: u32,
    release: u32,
    copy_description: u32,
    allocate: u32,
    reallocate: u32,
    deallocate: u32,
    preferred_size: u32,
}

#[derive(Clone)]
struct GuestNotificationEntry {
    center: usize,
    observer: u32,
    callback: u32,
    name_text: Option<String>,
    object: usize,
}

/// Registers 32-bit `CFAllocator`, `CFNotificationCenter`, and `CFPlugIn` bridges.
pub fn register() {
    super::super::function("CFAllocatorAllocate", allocator_allocate);
    super::super::function("CFAllocatorReallocate", allocator_reallocate);
    super::super::function("CFAllocatorDeallocate", allocator_deallocate);
    super::super::function("CFAllocatorCreate", allocator_create);
    super::super::function("CFAllocatorGetContext", allocator_get_context);
    super::super::function(
        "CFNotificationCenterGetDistributedCenter",
        notification_center_get_distributed,
    );
    super::super::function("CFNotificationCenterAddObserver", notification_center_add_observer);
    super::super::function(
        "CFNotificationCenterRemoveObserver",
        notification_center_remove_observer,
    );
    super::super::function(
        "CFNotificationCenterRemoveEveryObserver",
        notification_center_remove_every_observer,
    );
    super::super::function(
        "CFNotificationCenterPostNotification",
        notification_center_post_notification,
    );
    super::super::function(
        "CFNotificationCenterPostNotificationWithOptions",
        notification_center_post_notification_with_options,
    );
    super::super::function("CFPlugInRegisterFactoryFunction", plugin_register_factory_function);
    super::super::function(
        "CFPlugInInstanceCreateWithInstanceDataSize",
        plugin_instance_create_with_data_size,
    );
    super::super::function(
        "CFPlugInInstanceGetInterfaceFunctionTable",
        plugin_instance_get_interface_function_table,
    );
}

fn allocator_contexts() -> &'static Mutex<HashMap<usize, GuestAllocatorContext>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestAllocatorContext>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn notification_entries() -> &'static Mutex<HashMap<usize, GuestNotificationEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestNotificationEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn resolve_guest_allocator(allocator_word: u32) -> usize {
    let allocator = object_to_host(allocator_word);
    if allocator != 0 {
        return allocator;
    }
    host_fn!("CFAllocatorGetDefault": unsafe extern "C" fn() -> usize).map_or(0, |get_default| unsafe { get_default() })
}

fn is_null_host_allocator(allocator: usize) -> bool {
    if allocator == 0 {
        return false;
    }
    super::host_data("kCFAllocatorNull").is_some_and(|address| unsafe { *(address as *const usize) } == allocator)
}

fn custom_guest_allocator_context(allocator: usize) -> Option<GuestAllocatorContext> {
    if allocator == 0 {
        return None;
    }
    let get = host_fn!("CFAllocatorGetContext": unsafe extern "C" fn(usize, *mut CFAllocatorContext))?;
    let mut host_context = CFAllocatorContext::default();
    unsafe { get(allocator, &mut host_context) };
    allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&host_context.info)
        .copied()
}

fn allocator_allocate(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator_word, size, hint) = (args.u32(), args.i32(), args.u32());
    if size < 0 {
        return Ret::U32(0);
    }
    let target = resolve_guest_allocator(allocator_word);
    if is_null_host_allocator(target) {
        return Ret::U32(0);
    }
    if let Some(context) = custom_guest_allocator_context(target) {
        if context.allocate == 0 {
            return Ret::U32(0);
        }
        return Ret::U32(
            super::super::call(uc, context.allocate, &[size as u32, hint, context.info])
                .map_or(0, |address| address as u32),
        );
    }
    Ret::U32(runtime::heap().malloc((size as u32).max(1)))
}

fn allocator_reallocate(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator_word, guest_address, new_size, hint) = (args.u32(), args.u32(), args.i32(), args.u32());
    if new_size < 0 {
        return Ret::U32(0);
    }
    let target = resolve_guest_allocator(allocator_word);
    if is_null_host_allocator(target) {
        return Ret::U32(0);
    }
    if let Some(context) = custom_guest_allocator_context(target) {
        if guest_address == 0 {
            if context.allocate == 0 {
                return Ret::U32(0);
            }
            return Ret::U32(
                super::super::call(uc, context.allocate, &[new_size as u32, hint, context.info])
                    .map_or(0, |address| address as u32),
            );
        }
        if new_size == 0 {
            if context.deallocate != 0 {
                let _ = super::super::call(uc, context.deallocate, &[guest_address, context.info]);
            }
            return Ret::U32(0);
        }
        if context.reallocate == 0 {
            return Ret::U32(0);
        }
        return Ret::U32(
            super::super::call(
                uc,
                context.reallocate,
                &[guest_address, new_size as u32, hint, context.info],
            )
            .map_or(0, |address| address as u32),
        );
    }
    if guest_address == 0 {
        return Ret::U32(runtime::heap().malloc((new_size as u32).max(1)));
    }
    if new_size == 0 {
        runtime::heap().free(guest_address);
        return Ret::U32(0);
    }
    Ret::U32(runtime::heap().realloc(guest_address, new_size as u32))
}

fn allocator_deallocate(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator_word, guest_address) = (args.u32(), args.u32());
    if guest_address == 0 {
        return Ret::Void;
    }
    let target = resolve_guest_allocator(allocator_word);
    if is_null_host_allocator(target) {
        return Ret::Void;
    }
    if let Some(context) = custom_guest_allocator_context(target) {
        if context.deallocate != 0 {
            let _ = super::super::call(uc, context.deallocate, &[guest_address, context.info]);
        }
        return Ret::Void;
    }
    runtime::heap().free(guest_address);
    Ret::Void
}

fn allocator_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator, context_address) = (object_to_host(args.u32()), args.u32());
    if context_address == 0 {
        return Ret::U32(0);
    }
    type Create = unsafe extern "C" fn(usize, *const CFAllocatorContext) -> usize;
    let Some(create) = host_fn!("CFAllocatorCreate": Create) else {
        return super::no_host_function(uc, "CFAllocatorCreate");
    };
    let mut guest_context = GuestAllocatorContext {
        version: mem().read_u32(context_address),
        info: mem().read_u32(context_address + WORD_SIZE),
        retain: mem().read_u32(context_address + WORD_SIZE * 2),
        release: mem().read_u32(context_address + WORD_SIZE * 3),
        copy_description: mem().read_u32(context_address + WORD_SIZE * 4),
        allocate: mem().read_u32(context_address + WORD_SIZE * 5),
        reallocate: mem().read_u32(context_address + WORD_SIZE * 6),
        deallocate: mem().read_u32(context_address + WORD_SIZE * 7),
        preferred_size: mem().read_u32(context_address + WORD_SIZE * 8),
    };
    if guest_context.retain != 0 {
        if let Ok(retained) = super::super::call(uc, guest_context.retain, &[guest_context.info]) {
            guest_context.info = retained as u32;
        }
    }
    let key = next_context_key();
    allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, guest_context);
    let host_context = CFAllocatorContext {
        version: guest_context.version as isize,
        info: key,
        retain: None,
        release: Some(allocator_release_trampoline),
        copy_description: None,
        allocate: (guest_context.allocate != 0).then_some(allocator_allocate_trampoline),
        reallocate: (guest_context.reallocate != 0).then_some(allocator_reallocate_trampoline),
        deallocate: (guest_context.deallocate != 0).then_some(allocator_deallocate_trampoline),
        preferred_size: (guest_context.preferred_size != 0).then_some(allocator_preferred_trampoline),
    };
    let created = unsafe { create(allocator, &host_context) };
    if created == 0 {
        allocator_contexts()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key);
    }
    Ret::U32(object_to_guest(created))
}

fn allocator_get_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator, out_address) = (object_to_host(args.u32()), args.u32());
    if out_address == 0 {
        return Ret::Void;
    }
    type GetContext = unsafe extern "C" fn(usize, *mut CFAllocatorContext);
    let Some(get) = host_fn!("CFAllocatorGetContext": GetContext) else {
        return super::no_host_function(uc, "CFAllocatorGetContext");
    };
    let mut host_context = CFAllocatorContext::default();
    unsafe { get(allocator, &mut host_context) };
    let guest_context = allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&host_context.info)
        .copied()
        .unwrap_or_default();
    let words = [
        guest_context.version,
        guest_context.info,
        guest_context.retain,
        guest_context.release,
        guest_context.copy_description,
        guest_context.allocate,
        guest_context.reallocate,
        guest_context.deallocate,
        guest_context.preferred_size,
    ];
    for (index, word) in words.into_iter().enumerate() {
        mem().write_u32(out_address + index as u32 * WORD_SIZE, word);
    }
    Ret::Void
}

fn notification_center_get_distributed(uc: &mut Uc, _args: &mut Args) -> Ret {
    let Some(get) = host_fn!("CFNotificationCenterGetDistributedCenter": unsafe extern "C" fn() -> usize) else {
        return super::no_host_function(uc, "CFNotificationCenterGetDistributedCenter");
    };
    Ret::U32(object_to_guest(unsafe { get() }))
}

fn notification_center_add_observer(uc: &mut Uc, args: &mut Args) -> Ret {
    let (center, observer, callback, name, object, behavior) = (
        object_to_host(args.u32()),
        args.u32(),
        args.u32(),
        object_to_host(args.u32()),
        args.u32() as usize,
        args.i32() as isize,
    );
    if callback == 0 {
        return Ret::Void;
    }
    type AddObserver =
        unsafe extern "C" fn(usize, usize, extern "C" fn(usize, usize, usize, usize, usize), usize, usize, isize);
    let Some(add) = host_fn!("CFNotificationCenterAddObserver": AddObserver) else {
        return super::no_host_function(uc, "CFNotificationCenterAddObserver");
    };
    let key = next_context_key();
    let name_text = (name != 0).then(|| string::get(name));
    notification_entries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            key,
            GuestNotificationEntry {
                center,
                observer,
                callback,
                name_text,
                object,
            },
        );
    unsafe { add(center, key, notification_trampoline, name, object, behavior) };
    Ret::Void
}

fn notification_center_remove_observer(uc: &mut Uc, args: &mut Args) -> Ret {
    let (center, observer, name, object) = (
        object_to_host(args.u32()),
        args.u32(),
        object_to_host(args.u32()),
        args.u32() as usize,
    );
    type RemoveObserver = unsafe extern "C" fn(usize, usize, usize, usize);
    let Some(remove) = host_fn!("CFNotificationCenterRemoveObserver": RemoveObserver) else {
        return super::no_host_function(uc, "CFNotificationCenterRemoveObserver");
    };
    let filter_name = (name != 0).then(|| string::get(name));
    let matching_keys: Vec<usize> = {
        let mut table = notification_entries()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let keys: Vec<usize> = table
            .iter()
            .filter_map(|(&key, entry)| {
                let matches_owner = entry.center == center && entry.observer == observer;
                let matches_name = filter_name.is_none() || entry.name_text == filter_name;
                let matches_object = object == 0 || entry.object == object;
                (matches_owner && matches_name && matches_object).then_some(key)
            })
            .collect();
        for &key in &keys {
            table.remove(&key);
        }
        keys
    };
    for key in matching_keys {
        unsafe { remove(center, key, name, object) };
    }
    Ret::Void
}

fn notification_center_remove_every_observer(uc: &mut Uc, args: &mut Args) -> Ret {
    let (center, observer) = (object_to_host(args.u32()), args.u32());
    type RemoveEvery = unsafe extern "C" fn(usize, usize);
    let Some(remove_every) = host_fn!("CFNotificationCenterRemoveEveryObserver": RemoveEvery) else {
        return super::no_host_function(uc, "CFNotificationCenterRemoveEveryObserver");
    };
    let matching_keys: Vec<usize> = {
        let mut table = notification_entries()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let keys: Vec<usize> = table
            .iter()
            .filter_map(|(&key, entry)| (entry.center == center && entry.observer == observer).then_some(key))
            .collect();
        for &key in &keys {
            table.remove(&key);
        }
        keys
    };
    for key in matching_keys {
        unsafe { remove_every(center, key) };
    }
    Ret::Void
}

fn notification_center_post_notification(uc: &mut Uc, args: &mut Args) -> Ret {
    let (center, name, object, user_info, deliver_immediately) = (
        object_to_host(args.u32()),
        object_to_host(args.u32()),
        args.u32() as usize,
        object_to_host(args.u32()),
        args.u32() & 0xFF != 0,
    );
    type Post = unsafe extern "C" fn(usize, usize, usize, usize, bool);
    let Some(post) = host_fn!("CFNotificationCenterPostNotification": Post) else {
        return super::no_host_function(uc, "CFNotificationCenterPostNotification");
    };
    unsafe { post(center, name, object, user_info, deliver_immediately) };
    Ret::Void
}

fn notification_center_post_notification_with_options(uc: &mut Uc, args: &mut Args) -> Ret {
    let (center, name, object, user_info, options) = (
        object_to_host(args.u32()),
        object_to_host(args.u32()),
        args.u32() as usize,
        object_to_host(args.u32()),
        args.u32() as usize,
    );
    type PostOptions = unsafe extern "C" fn(usize, usize, usize, usize, usize);
    let Some(post) = host_fn!("CFNotificationCenterPostNotificationWithOptions": PostOptions) else {
        return super::no_host_function(uc, "CFNotificationCenterPostNotificationWithOptions");
    };
    unsafe { post(center, name, object, user_info, options) };
    Ret::Void
}

fn plugin_register_factory_function(uc: &mut Uc, args: &mut Args) -> Ret {
    let (factory_uuid, _factory_function) = (object_to_host(args.u32()), args.u32());
    type RegisterFactory = unsafe extern "C" fn(usize, usize) -> bool;
    let Some(register_factory) = host_fn!("CFPlugInRegisterFactoryFunction": RegisterFactory) else {
        return super::no_host_function(uc, "CFPlugInRegisterFactoryFunction");
    };
    Ret::U32(u32::from(unsafe { register_factory(factory_uuid, 0) }))
}

fn plugin_instance_create_with_data_size(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, data_size, _deallocate, factory_name, _get_interface) = (
        args.u32(),
        args.i32() as isize,
        args.u32(),
        object_to_host(args.u32()),
        args.u32(),
    );
    type CreateInstance = unsafe extern "C" fn(usize, isize, usize, usize, usize) -> usize;
    let Some(create) = host_fn!("CFPlugInInstanceCreateWithInstanceDataSize": CreateInstance) else {
        return super::no_host_function(uc, "CFPlugInInstanceCreateWithInstanceDataSize");
    };
    Ret::U32(object_to_guest(unsafe { create(0, data_size, 0, factory_name, 0) }))
}

fn plugin_instance_get_interface_function_table(uc: &mut Uc, args: &mut Args) -> Ret {
    let (instance, interface_name, out_table) = (object_to_host(args.u32()), object_to_host(args.u32()), args.u32());
    type GetInterface = unsafe extern "C" fn(usize, usize, *mut usize) -> bool;
    let Some(get) = host_fn!("CFPlugInInstanceGetInterfaceFunctionTable": GetInterface) else {
        return super::no_host_function(uc, "CFPlugInInstanceGetInterfaceFunctionTable");
    };
    let mut table = 0usize;
    let succeeded = unsafe { get(instance, interface_name, &mut table) };
    if succeeded && out_table != 0 {
        mem().write_u32(out_table, table as u32);
    }
    Ret::U32(u32::from(succeeded))
}

extern "C" fn allocator_release_trampoline(key: usize) {
    let removed = allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key);
    if let Some(context) = removed {
        if context.release != 0 {
            let _guard = runtime::hold_gil();
            let engine = runtime::engine();
            let _ = super::super::call(engine, context.release, &[context.info]);
        }
    }
}

extern "C" fn allocator_allocate_trampoline(size: isize, hint: usize, key: usize) -> *mut u8 {
    let context = allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(context) = context else {
        return std::ptr::null_mut();
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    super::super::call(engine, context.allocate, &[size as u32, hint as u32, context.info])
        .map_or(std::ptr::null_mut(), |guest| mem().host_or_null(guest as u32))
}

extern "C" fn allocator_reallocate_trampoline(pointer: *mut u8, size: isize, hint: usize, key: usize) -> *mut u8 {
    let context = allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(context) = context else {
        return std::ptr::null_mut();
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let guest_address = guest_pointer(pointer as usize);
    super::super::call(
        engine,
        context.reallocate,
        &[guest_address, size as u32, hint as u32, context.info],
    )
    .map_or(std::ptr::null_mut(), |guest| mem().host_or_null(guest as u32))
}

extern "C" fn allocator_deallocate_trampoline(pointer: *mut u8, key: usize) {
    let context = allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(context) = context else {
        return;
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let guest_address = guest_pointer(pointer as usize);
    let _ = super::super::call(engine, context.deallocate, &[guest_address, context.info]);
}

extern "C" fn allocator_preferred_trampoline(size: isize, hint: usize, key: usize) -> isize {
    let context = allocator_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(context) = context else {
        return size;
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    super::super::call(
        engine,
        context.preferred_size,
        &[size as u32, hint as u32, context.info],
    )
    .map_or(size, |value| value as u32 as i32 as isize)
}

extern "C" fn notification_trampoline(center: usize, key: usize, name: usize, object: usize, user_info: usize) {
    let entry = notification_entries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .map(|stored| (stored.callback, stored.observer));
    let Some((callback, observer)) = entry else {
        return;
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let _ = super::super::call(
        engine,
        callback,
        &[
            object_to_guest(center),
            observer,
            object_to_guest(name),
            object as u32,
            object_to_guest(user_info),
        ],
    );
}
