//! OpenMAX AL (`libOpenMAXAL.so`) media playback bridge for 32-bit Android games.
//!
//! Used by `super::handler_for` and `super::data_import` (`XA_IID_*` globals). Uses
//! `super::openmaxal_tables`, `super::openmaxal_data`, `crate::engine::{log, runtime}`, and lazily
//! loads `libOpenMAXAL.so` on Android.
//!
//! Mirrors the `sles.rs` COM vtable design: each guest `XA*Itf` cell points to a guest table of
//! `xa:<Interface>.<Method>` stubs mapped to the host interface, tracking child interfaces and
//! callback records by owning object so `Destroy` invalidates handles and reclaims records.
//!
//! Main parts, in order: `OpenMaxAlState`, lazy `dlopen` and interface ID helpers, COM `dispatch`,
//! `CreateMediaPlayer`/`CreateMediaRecorder`, and exported `xa*` `handler`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::openmaxal_data::{convert_data, mapped_range};
use super::openmaxal_tables::{
    android_buffer_queue_callback, call_host, call_host_void, event_callback, object_callback, stream_change_callback,
    CallbackRecord, ALL_INTERFACE_ID_NAMES, INTERFACES, KNOWN_INTERFACE_TYPES, XA_RESULT_FEATURE_UNSUPPORTED,
    XA_RESULT_PARAMETER_INVALID, XA_RESULT_SUCCESS,
};
use crate::engine::log;
#[cfg(target_os = "android")]
use crate::engine::runtime;
use crate::engine::runtime::{mem, shared, stub_for, ArgSource, Args, Handler, Ret, Uc};
use crate::handler;

struct InterfaceEntry {
    host: usize,
    owner_object: u32,
}

#[derive(Default)]
struct OpenMaxAlState {
    interfaces: HashMap<u32, InterfaceEntry>,
    tables: HashMap<&'static str, u32>,
    queried_interface_ids: HashMap<[u8; 16], u32>,
    /// Callback records owned by each `XAObjectItf` guest cell, reclaimed after `Destroy`.
    callbacks: HashMap<u32, Vec<usize>>,
}

fn state() -> &'static Mutex<OpenMaxAlState> {
    static STATE: OnceLock<Mutex<OpenMaxAlState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(OpenMaxAlState::default()))
}

#[cfg(target_os = "android")]
fn library_handle() -> usize {
    static LIBRARY: OnceLock<usize> = OnceLock::new();
    *LIBRARY.get_or_init(|| unsafe { libc::dlopen(c"libOpenMAXAL.so".as_ptr(), libc::RTLD_NOW) as usize })
}

#[cfg(target_os = "android")]
fn resolve_symbol(name: &str) -> Option<usize> {
    let handle = library_handle();
    if handle == 0 {
        return None;
    }
    let symbol = std::ffi::CString::new(name).ok()?;
    let address = unsafe { libc::dlsym(handle as *mut libc::c_void, symbol.as_ptr()) as usize };
    (address != 0).then_some(address)
}

fn host_interface_id(name: &str) -> Option<usize> {
    #[cfg(target_os = "android")]
    unsafe {
        let address = resolve_symbol(name)? as *const usize;
        if address.is_null() {
            return None;
        }
        Some(*address)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = name;
        None
    }
}

/// Guest data for an `XA_IID_*` import: a pointer to a 16-byte copy of the interface ID.
pub fn interface_id_import(name: &str) -> u32 {
    let mut runtime_state = shared();
    let id = runtime_state.misc_alloc(16, 4);
    match host_interface_id(name) {
        Some(host) => mem().write_bytes(id, unsafe { std::slice::from_raw_parts(host as *const u8, 16) }),
        None => mem().write_bytes(id, &format!("{name:<16}").as_bytes()[..16]),
    }
    let pointer = runtime_state.misc_alloc(4, 4);
    mem().write_u32(pointer, id);
    pointer
}

fn resolve_interface_id(guest_id: u32) -> Option<(usize, &'static str)> {
    if !mapped_range(guest_id, 16) {
        return None;
    }
    let wanted = mem().bytes(guest_id, 16).to_vec();
    for &(name, kind) in KNOWN_INTERFACE_TYPES {
        if let Some(host) = host_interface_id(name) {
            if unsafe { std::slice::from_raw_parts(host as *const u8, 16) } == wanted.as_slice() {
                return Some((host, kind));
            }
        }
    }
    for &name in ALL_INTERFACE_ID_NAMES {
        if let Some(host) = host_interface_id(name) {
            if unsafe { std::slice::from_raw_parts(host as *const u8, 16) } == wanted.as_slice() {
                return Some((host, "Unknown"));
            }
        }
    }
    None
}

fn table_for(kind: &'static str) -> u32 {
    if let Some(&table) = state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .tables
        .get(kind)
    {
        return table;
    }
    let methods: Vec<String> = match INTERFACES.iter().find(|(name, _)| *name == kind) {
        Some((_, methods)) => methods
            .iter()
            .map(|(method, _)| format!("xa:{kind}.{method}"))
            .collect(),
        None => (0..32).map(|index| format!("xa:{kind}.{index}")).collect(),
    };
    let table = shared().misc_alloc(methods.len() as u32 * 4, 4);
    for (index, method) in methods.iter().enumerate() {
        let stub = stub_for(method);
        mem().write_u32(table + index as u32 * 4, stub);
    }
    state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .tables
        .insert(kind, table);
    table
}

fn wrap(host: usize, kind: &'static str, owner: Option<u32>) -> u32 {
    if host == 0 {
        return 0;
    }
    let table = table_for(kind);
    let cell = shared().misc_alloc(4, 4);
    mem().write_u32(cell, table);
    let owner_object = owner.unwrap_or(cell);
    state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .interfaces
        .insert(cell, InterfaceEntry { host, owner_object });
    cell
}

fn lookup_interface(cell: u32) -> Option<(usize, u32)> {
    state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .interfaces
        .get(&cell)
        .map(|entry| (entry.host, entry.owner_object))
}

fn unwrap(cell: u32) -> usize {
    lookup_interface(cell).map_or(0, |(host, _)| host)
}

pub(super) fn find_guest_for_host(host: usize) -> u32 {
    if host == 0 {
        return 0;
    }
    state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .interfaces
        .iter()
        .find_map(|(&cell, entry)| (entry.host == host).then_some(cell))
        .unwrap_or(0)
}

fn convert_interface_ids(count: u32, ids: u32, required: u32) -> Option<Vec<u64>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let bytes = u64::from(count).checked_mul(4)?;
    if !mapped_range(ids, bytes) || (required != 0 && !mapped_range(required, bytes)) {
        return None;
    }
    Some(
        (0..count)
            .map(|index| {
                resolve_interface_id(mem().read_u32(ids + index * 4))
                    .map(|(host, _)| host as u64)
                    .unwrap_or(0)
            })
            .collect(),
    )
}

fn cache_queried_interface_id(host_id: *const u8) -> u32 {
    if host_id.is_null() {
        return 0;
    }
    let mut raw = [0u8; 16];
    unsafe { std::ptr::copy_nonoverlapping(host_id, raw.as_mut_ptr(), 16) };
    let mut table = state().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(&existing) = table.queried_interface_ids.get(&raw) {
        return existing;
    }
    let allocated = shared().misc_alloc(16, 4);
    mem().write_bytes(allocated, &raw);
    table.queried_interface_ids.insert(raw, allocated);
    allocated
}

fn register_owned_callback(
    this: u32,
    owner: u32,
    host: usize,
    index: usize,
    args: &mut Args,
    trampoline: usize,
) -> u32 {
    let (function, context) = (args.u32(), args.u32());
    if function == 0 {
        return call_host(host, index, &[0, 0]);
    }
    let record = Box::into_raw(Box::new(CallbackRecord {
        function,
        context,
        interface: this,
    }));
    let result = call_host(host, index, &[trampoline as u64, record as u64]);
    if result == XA_RESULT_SUCCESS {
        state()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .callbacks
            .entry(owner)
            .or_default()
            .push(record as usize);
    } else {
        unsafe { drop(Box::from_raw(record)) };
    }
    result
}

fn dispatch(uc: &mut Uc, args: &mut Args) -> Ret {
    let name = uc.get_data().current_call;
    let Some((kind, method)) = name.trim_start_matches("xa:").split_once('.') else {
        return Ret::U32(0);
    };
    let this = args.u32();
    let Some((host, owner)) = lookup_interface(this) else {
        log::line(&format!("[bridge] {name} on an unknown OpenMAX AL interface {this:#x}"));
        return Ret::U32(XA_RESULT_PARAMETER_INVALID);
    };
    let Some((_, methods)) = INTERFACES.iter().find(|(interface_kind, _)| *interface_kind == kind) else {
        log::line(&format!("[bridge] {name}: OpenMAX AL interface not bridged"));
        return Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED);
    };
    let Some(index) = methods.iter().position(|(method_name, _)| *method_name == method) else {
        return Ret::U32(0);
    };
    let spec = methods[index].1;
    if spec != "*" {
        let mut call_args = Vec::with_capacity(spec.len());
        for argument_kind in spec.bytes() {
            let value = args.u32();
            if argument_kind == b'p' {
                if value != 0 && !mapped_range(value, 1) {
                    return Ret::U32(XA_RESULT_PARAMETER_INVALID);
                }
                call_args.push(mem().host_or_null(value) as u64);
            } else {
                call_args.push(u64::from(value));
            }
        }
        return Ret::U32(call_host(host, index, &call_args));
    }
    match (kind, method) {
        ("Object", "AbortAsyncOperation") => {
            call_host_void(host, index);
            return Ret::Void;
        }
        ("Object", "Destroy") => {
            call_host_void(host, index);
            let retired = {
                let mut table = state().lock().unwrap_or_else(|poison| poison.into_inner());
                table.interfaces.retain(|_, entry| entry.owner_object != owner);
                table.callbacks.remove(&owner).unwrap_or_default()
            };
            for raw in retired {
                unsafe { drop(Box::from_raw(raw as *mut CallbackRecord)) };
            }
            return Ret::Void;
        }
        _ => {}
    }
    let result = match (kind, method) {
        ("Object", "GetInterface") => {
            let (id, out) = (args.u32(), args.u32());
            if !mapped_range(out, 4) {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            match resolve_interface_id(id) {
                Some((host_id, interface_kind)) => {
                    let mut found: usize = 0;
                    let result = call_host(host, index, &[host_id as u64, &mut found as *mut usize as u64]);
                    if result == XA_RESULT_SUCCESS {
                        mem().write_u32(out, wrap(found, interface_kind, Some(owner)));
                    }
                    result
                }
                None => XA_RESULT_FEATURE_UNSUPPORTED,
            }
        }
        ("Object", "RegisterCallback") => {
            register_owned_callback(this, owner, host, index, args, object_callback as *const () as usize)
        }
        ("Play", "RegisterCallback") | ("PrefetchStatus", "RegisterCallback") => {
            register_owned_callback(this, owner, host, index, args, event_callback as *const () as usize)
        }
        ("StreamInformation", "RegisterStreamChangeCallback") => register_owned_callback(
            this,
            owner,
            host,
            index,
            args,
            stream_change_callback as *const () as usize,
        ),
        ("AndroidBufferQueue", "RegisterCallback") => register_owned_callback(
            this,
            owner,
            host,
            index,
            args,
            android_buffer_queue_callback as *const () as usize,
        ),
        ("AndroidBufferQueue", "Enqueue") => {
            let (buffer_context, data, data_length, items, items_length) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if (data_length > 0 && !mapped_range(data, u64::from(data_length)))
                || (items_length > 0 && !mapped_range(items, u64::from(items_length)))
            {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            call_host(
                host,
                index,
                &[
                    u64::from(buffer_context),
                    mem().host_or_null(data) as u64,
                    u64::from(data_length),
                    mem().host_or_null(items) as u64,
                    u64::from(items_length),
                ],
            )
        }
        ("Engine", "CreateOutputMix") => {
            let (out, count, ids, required) = (args.u32(), args.u32(), args.u32(), args.u32());
            if !mapped_range(out, 4) {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            let Some(host_ids) = convert_interface_ids(count, ids, required) else {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            };
            let mut created: usize = 0;
            let result = call_host(
                host,
                index,
                &[
                    &mut created as *mut usize as u64,
                    u64::from(count),
                    host_ids.as_ptr() as u64,
                    mem().host_or_null(required) as u64,
                ],
            );
            if result == XA_RESULT_SUCCESS {
                mem().write_u32(out, wrap(created, "Object", None));
            }
            result
        }
        ("Engine", "CreateMediaPlayer") => create_media_player(args, host, index),
        ("Engine", "CreateMediaRecorder") => create_media_recorder(args, host, index),
        ("Engine", "QuerySupportedInterfaces") => {
            let (object_id, query_index, interface_id_out) = (args.u32(), args.u32(), args.u32());
            if !mapped_range(interface_id_out, 4) {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            let mut host_id: *const u8 = std::ptr::null();
            let result = call_host(
                host,
                index,
                &[
                    u64::from(object_id),
                    u64::from(query_index),
                    &mut host_id as *mut *const u8 as u64,
                ],
            );
            if result == XA_RESULT_SUCCESS {
                mem().write_u32(interface_id_out, cache_queried_interface_id(host_id));
            }
            result
        }
        _ => {
            log::line(&format!("[bridge] {name} is not bridged yet"));
            XA_RESULT_FEATURE_UNSUPPORTED
        }
    };
    Ret::U32(result)
}

fn create_media_player(args: &mut Args, host: usize, index: usize) -> u32 {
    let (out, data_source, bank_source, audio_sink, image_video_sink, vibra, led_array) = (
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
    );
    let (count, ids, required) = (args.u32(), args.u32(), args.u32());
    if !mapped_range(out, 4) {
        return XA_RESULT_PARAMETER_INVALID;
    }
    let Some(host_ids) = convert_interface_ids(count, ids, required) else {
        return XA_RESULT_PARAMETER_INVALID;
    };
    let mut keep = Vec::new();
    let (
        Some(host_data_source),
        Some(host_bank_source),
        Some(host_audio_sink),
        Some(host_video_sink),
        Some(host_vibra),
        Some(host_led),
    ) = (
        convert_data(data_source, &mut keep, unwrap),
        convert_data(bank_source, &mut keep, unwrap),
        convert_data(audio_sink, &mut keep, unwrap),
        convert_data(image_video_sink, &mut keep, unwrap),
        convert_data(vibra, &mut keep, unwrap),
        convert_data(led_array, &mut keep, unwrap),
    )
    else {
        return XA_RESULT_PARAMETER_INVALID;
    };
    let mut created: usize = 0;
    let result = call_host(
        host,
        index,
        &[
            &mut created as *mut usize as u64,
            host_data_source as u64,
            host_bank_source as u64,
            host_audio_sink as u64,
            host_video_sink as u64,
            host_vibra as u64,
            host_led as u64,
            u64::from(count),
            host_ids.as_ptr() as u64,
            mem().host_or_null(required) as u64,
        ],
    );
    drop(keep);
    if result == XA_RESULT_SUCCESS {
        mem().write_u32(out, wrap(created, "Object", None));
    }
    result
}

fn create_media_recorder(args: &mut Args, host: usize, index: usize) -> u32 {
    let (out, audio_source, video_source, data_sink, count, ids, required) = (
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
        args.u32(),
    );
    if !mapped_range(out, 4) {
        return XA_RESULT_PARAMETER_INVALID;
    }
    let Some(host_ids) = convert_interface_ids(count, ids, required) else {
        return XA_RESULT_PARAMETER_INVALID;
    };
    let mut keep = Vec::new();
    let (Some(host_audio), Some(host_video), Some(host_sink)) = (
        convert_data(audio_source, &mut keep, unwrap),
        convert_data(video_source, &mut keep, unwrap),
        convert_data(data_sink, &mut keep, unwrap),
    ) else {
        return XA_RESULT_PARAMETER_INVALID;
    };
    let mut created: usize = 0;
    let result = call_host(
        host,
        index,
        &[
            &mut created as *mut usize as u64,
            host_audio as u64,
            host_video as u64,
            host_sink as u64,
            u64::from(count),
            host_ids.as_ptr() as u64,
            mem().host_or_null(required) as u64,
        ],
    );
    drop(keep);
    if result == XA_RESULT_SUCCESS {
        mem().write_u32(out, wrap(created, "Object", None));
    }
    result
}

/// Dispatches `xaCreateEngine`, `xaQuery*SupportedEngineInterfaces`, and `xa:*` vtable stubs.
pub fn handler(name: &str) -> Option<Handler> {
    if name.starts_with("xa:") {
        return handler!(|uc, args| dispatch(uc, args));
    }
    match name {
        "xaCreateEngine" => handler!(|uc, args| {
            let (out, option_count, options, count, ids, required) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if !mapped_range(out, 4) {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            if option_count > 0 {
                let Some(option_bytes) = u64::from(option_count).checked_mul(8) else {
                    return Ret::U32(XA_RESULT_PARAMETER_INVALID);
                };
                if !mapped_range(options, option_bytes) {
                    return Ret::U32(XA_RESULT_PARAMETER_INVALID);
                }
            }
            #[cfg(target_os = "android")]
            {
                let Some(host_ids) = convert_interface_ids(count, ids, required) else {
                    return Ret::U32(XA_RESULT_PARAMETER_INVALID);
                };
                let Some(symbol) = resolve_symbol("xaCreateEngine") else {
                    return Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED);
                };
                type CreateEngine = extern "C" fn(*mut usize, u32, *const u8, u32, *const u64, *const u8) -> u32;
                let call: CreateEngine = unsafe { std::mem::transmute(symbol) };
                let mut engine: usize = 0;
                let result = runtime::without_gil(|| {
                    call(
                        &mut engine,
                        option_count,
                        mem().host_or_null(options),
                        count,
                        host_ids.as_ptr(),
                        mem().host_or_null(required),
                    )
                });
                if result == XA_RESULT_SUCCESS {
                    mem().write_u32(out, wrap(engine, "Object", None));
                }
                Ret::U32(result)
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = (count, ids, required);
                Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED)
            }
        }),
        "xaQueryNumSupportedEngineInterfaces" => handler!(|uc, args| {
            let count_out = args.u32();
            if !mapped_range(count_out, 4) {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            #[cfg(target_os = "android")]
            {
                let Some(symbol) = resolve_symbol("xaQueryNumSupportedEngineInterfaces") else {
                    return Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED);
                };
                let call: extern "C" fn(*mut u32) -> u32 = unsafe { std::mem::transmute(symbol) };
                let mut count = 0u32;
                let result = runtime::without_gil(|| call(&mut count));
                if result == XA_RESULT_SUCCESS {
                    mem().write_u32(count_out, count);
                }
                Ret::U32(result)
            }
            #[cfg(not(target_os = "android"))]
            {
                Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED)
            }
        }),
        "xaQuerySupportedEngineInterfaces" => handler!(|uc, args| {
            let (query_index, interface_id_out) = (args.u32(), args.u32());
            if !mapped_range(interface_id_out, 4) {
                return Ret::U32(XA_RESULT_PARAMETER_INVALID);
            }
            #[cfg(target_os = "android")]
            {
                let Some(symbol) = resolve_symbol("xaQuerySupportedEngineInterfaces") else {
                    return Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED);
                };
                let call: extern "C" fn(u32, *mut *const u8) -> u32 = unsafe { std::mem::transmute(symbol) };
                let mut host_id: *const u8 = std::ptr::null();
                let result = runtime::without_gil(|| call(query_index, &mut host_id));
                if result == XA_RESULT_SUCCESS {
                    mem().write_u32(interface_id_out, cache_queried_interface_id(host_id));
                }
                Ret::U32(result)
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = query_index;
                Ret::U32(XA_RESULT_FEATURE_UNSUPPORTED)
            }
        }),
        _ => None,
    }
}
