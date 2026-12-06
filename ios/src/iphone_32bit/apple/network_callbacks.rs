//! 32-bit guest callback wrappers for `CFNetwork` asynchronous client APIs.
//!
//! Used by `super::register` so 32-bit iPhone games can register callbacks with `CFHostSetClient`,
//! `CFNetServiceSetClient`, `CFNetServiceBrowserCreate`, `CFNetServiceMonitorCreate`, and the two
//! `CFNetworkExecuteProxyAutoConfiguration*` functions.
//!
//! Uses `arm32_bridge::engine::runtime`, `crate::apple::media::web::CFStreamError`, and
//! `super::{host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: shared guest client-context table and host `ClientContext`, public
//! `register`, the 6 ARM32 wrapper handlers, and host-to-guest callback trampolines.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use crate::apple::media::web::CFStreamError;

use super::{host_fn, object_to_guest, object_to_host};

/// Host-side client context layout matching `CFStreamClientContext` / `CFHostClientContext`.
#[repr(C)]
struct HostClientContext {
    version: isize,
    info: usize,
    retain: Option<extern "C" fn(usize) -> usize>,
    release: Option<extern "C" fn(usize)>,
    copy_description: usize,
}

#[derive(Clone, Copy)]
struct GuestNetworkCallback {
    callback: u32,
    info: u32,
    retain: u32,
    release: u32,
}

static CALLBACKS: Mutex<Option<HashMap<usize, GuestNetworkCallback>>> = Mutex::new(None);
static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

/// Registers all 6 callback-bearing `CFNetwork` C functions for 32-bit guest callers.
pub fn register() {
    super::super::function("CFHostSetClient", host_set_client);
    super::super::function("CFNetServiceSetClient", net_service_set_client);
    super::super::function("CFNetServiceBrowserCreate", net_service_browser_create);
    super::super::function("CFNetServiceMonitorCreate", net_service_monitor_create);
    super::super::function(
        "CFNetworkExecuteProxyAutoConfigurationScript",
        execute_proxy_auto_configuration_script,
    );
    super::super::function(
        "CFNetworkExecuteProxyAutoConfigurationURL",
        execute_proxy_auto_configuration_url,
    );
}

fn read_guest_context(callback: u32, context_address: u32) -> (usize, HostClientContext) {
    let (info, retain, release) = if context_address != 0 {
        (
            mem().read_u32(context_address + 4),
            mem().read_u32(context_address + 8),
            mem().read_u32(context_address + 12),
        )
    } else {
        (0, 0, 0)
    };
    let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            key,
            GuestNetworkCallback {
                callback,
                info,
                retain,
                release,
            },
        );
    let host_context = HostClientContext {
        version: 0,
        info: key,
        retain: Some(context_retain_trampoline),
        release: Some(context_release_trampoline),
        copy_description: 0,
    };
    (key, host_context)
}

fn drop_context_key(key: usize) {
    if let Some(table) = CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&key);
    }
}

fn lookup_callback(key: usize) -> Option<GuestNetworkCallback> {
    CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied())
}

fn write_guest_stream_error(error: *const CFStreamError) -> u32 {
    if error.is_null() {
        return 0;
    }
    let raw = unsafe { *error };
    let guest_error = super::super::alloc(8);
    if guest_error != 0 {
        mem().write_u32(guest_error, raw.domain as i32 as u32);
        mem().write_u32(guest_error + 4, raw.error as u32);
    }
    guest_error
}

fn host_set_client(uc: &mut Uc, args: &mut Args) -> Ret {
    let (host, callback, context_address) = (object_to_host(args.u32()), args.u32(), args.u32());
    type SetClient = unsafe extern "C" fn(usize, usize, *const HostClientContext) -> bool;
    let Some(function) = host_fn!("CFHostSetClient": SetClient) else {
        return super::no_host_function(uc, "CFHostSetClient");
    };
    if callback == 0 {
        return Ret::U32(unsafe { function(host, 0, std::ptr::null()) } as u32);
    }
    let (key, host_context) = read_guest_context(callback, context_address);
    let ok = unsafe { function(host, host_callback_trampoline as usize, &host_context) };
    if !ok {
        drop_context_key(key);
    }
    Ret::U32(ok as u32)
}

fn net_service_set_client(uc: &mut Uc, args: &mut Args) -> Ret {
    let (service, callback, context_address) = (object_to_host(args.u32()), args.u32(), args.u32());
    type SetClient = unsafe extern "C" fn(usize, usize, *const HostClientContext) -> bool;
    let Some(function) = host_fn!("CFNetServiceSetClient": SetClient) else {
        return super::no_host_function(uc, "CFNetServiceSetClient");
    };
    if callback == 0 {
        return Ret::U32(unsafe { function(service, 0, std::ptr::null()) } as u32);
    }
    let (key, host_context) = read_guest_context(callback, context_address);
    let ok = unsafe { function(service, service_callback_trampoline as usize, &host_context) };
    if !ok {
        drop_context_key(key);
    }
    Ret::U32(ok as u32)
}

fn net_service_browser_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator, callback, context_address) = (object_to_host(args.u32()), args.u32(), args.u32());
    type BrowserCreate = unsafe extern "C" fn(usize, usize, *const HostClientContext) -> usize;
    let Some(function) = host_fn!("CFNetServiceBrowserCreate": BrowserCreate) else {
        return super::no_host_function(uc, "CFNetServiceBrowserCreate");
    };
    if callback == 0 {
        let browser = unsafe { function(allocator, 0, std::ptr::null()) };
        return Ret::U32(object_to_guest(browser));
    }
    let (key, host_context) = read_guest_context(callback, context_address);
    let browser = unsafe { function(allocator, browser_callback_trampoline as usize, &host_context) };
    if browser == 0 {
        drop_context_key(key);
    }
    Ret::U32(object_to_guest(browser))
}

fn net_service_monitor_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (allocator, service, callback, context_address) = (
        object_to_host(args.u32()),
        object_to_host(args.u32()),
        args.u32(),
        args.u32(),
    );
    type MonitorCreate = unsafe extern "C" fn(usize, usize, usize, *const HostClientContext) -> usize;
    let Some(function) = host_fn!("CFNetServiceMonitorCreate": MonitorCreate) else {
        return super::no_host_function(uc, "CFNetServiceMonitorCreate");
    };
    if callback == 0 {
        let monitor = unsafe { function(allocator, service, 0, std::ptr::null()) };
        return Ret::U32(object_to_guest(monitor));
    }
    let (key, host_context) = read_guest_context(callback, context_address);
    let monitor = unsafe { function(allocator, service, monitor_callback_trampoline as usize, &host_context) };
    if monitor == 0 {
        drop_context_key(key);
    }
    Ret::U32(object_to_guest(monitor))
}

fn execute_proxy_auto_configuration_script(uc: &mut Uc, args: &mut Args) -> Ret {
    let (script, target_url, callback, context_address) = (
        object_to_host(args.u32()),
        object_to_host(args.u32()),
        args.u32(),
        args.u32(),
    );
    type ExecuteScript = unsafe extern "C" fn(usize, usize, usize, *const HostClientContext) -> usize;
    let Some(function) = host_fn!("CFNetworkExecuteProxyAutoConfigurationScript": ExecuteScript) else {
        return super::no_host_function(uc, "CFNetworkExecuteProxyAutoConfigurationScript");
    };
    if callback == 0 {
        let source = unsafe { function(script, target_url, 0, std::ptr::null()) };
        return Ret::U32(object_to_guest(source));
    }
    let (key, host_context) = read_guest_context(callback, context_address);
    let source = unsafe { function(script, target_url, proxy_callback_trampoline as usize, &host_context) };
    if source == 0 {
        drop_context_key(key);
    }
    Ret::U32(object_to_guest(source))
}

fn execute_proxy_auto_configuration_url(uc: &mut Uc, args: &mut Args) -> Ret {
    let (script_url, target_url, callback, context_address) = (
        object_to_host(args.u32()),
        object_to_host(args.u32()),
        args.u32(),
        args.u32(),
    );
    type ExecuteUrl = unsafe extern "C" fn(usize, usize, usize, *const HostClientContext) -> usize;
    let Some(function) = host_fn!("CFNetworkExecuteProxyAutoConfigurationURL": ExecuteUrl) else {
        return super::no_host_function(uc, "CFNetworkExecuteProxyAutoConfigurationURL");
    };
    if callback == 0 {
        let source = unsafe { function(script_url, target_url, 0, std::ptr::null()) };
        return Ret::U32(object_to_guest(source));
    }
    let (key, host_context) = read_guest_context(callback, context_address);
    let source = unsafe {
        function(
            script_url,
            target_url,
            proxy_callback_trampoline as usize,
            &host_context,
        )
    };
    if source == 0 {
        drop_context_key(key);
    }
    Ret::U32(object_to_guest(source))
}

fn invoke_guest(address: u32, arguments: &[u32], label: &str) -> u32 {
    if address == 0 {
        return 0;
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    match super::super::call(uc, address, arguments) {
        Ok(value) => value as u32,
        Err(error) => {
            runtime::stop_with_fault(uc, format!("{label}: {error}"));
            0
        }
    }
}

extern "C" fn context_retain_trampoline(key: usize) -> usize {
    if let Some(entry) = lookup_callback(key) {
        if entry.retain != 0 && entry.info != 0 {
            let retained = invoke_guest(entry.retain, &[entry.info], "CFNetwork context retain");
            if let Some(table) = CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
            {
                if let Some(stored) = table.get_mut(&key) {
                    stored.info = retained;
                }
            }
        }
    }
    key
}

extern "C" fn context_release_trampoline(key: usize) {
    let removed = CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    if let Some(entry) = removed {
        if entry.release != 0 && entry.info != 0 {
            invoke_guest(entry.release, &[entry.info], "CFNetwork context release");
        }
    }
}

extern "C" fn host_callback_trampoline(host: usize, info_type: i32, error: *const CFStreamError, key: usize) {
    let Some(entry) = lookup_callback(key) else {
        return;
    };
    let guest_error = write_guest_stream_error(error);
    invoke_guest(
        entry.callback,
        &[object_to_guest(host), info_type as u32, guest_error, entry.info],
        "CFHost client callback",
    );
    if guest_error != 0 {
        super::super::free(guest_error);
    }
}

extern "C" fn service_callback_trampoline(service: usize, error: *mut CFStreamError, key: usize) {
    let Some(entry) = lookup_callback(key) else {
        return;
    };
    let guest_error = write_guest_stream_error(error);
    invoke_guest(
        entry.callback,
        &[object_to_guest(service), guest_error, entry.info],
        "CFNetService client callback",
    );
    if guest_error != 0 {
        super::super::free(guest_error);
    }
}

extern "C" fn browser_callback_trampoline(
    browser: usize,
    flags: usize,
    item: usize,
    error: *mut CFStreamError,
    key: usize,
) {
    let Some(entry) = lookup_callback(key) else {
        return;
    };
    let guest_error = write_guest_stream_error(error);
    invoke_guest(
        entry.callback,
        &[
            object_to_guest(browser),
            flags as u32,
            object_to_guest(item),
            guest_error,
            entry.info,
        ],
        "CFNetServiceBrowser client callback",
    );
    if guest_error != 0 {
        super::super::free(guest_error);
    }
}

extern "C" fn monitor_callback_trampoline(
    monitor: usize,
    service: usize,
    record_type: i32,
    record_data: usize,
    error: *mut CFStreamError,
    key: usize,
) {
    let Some(entry) = lookup_callback(key) else {
        return;
    };
    let guest_error = write_guest_stream_error(error);
    invoke_guest(
        entry.callback,
        &[
            object_to_guest(monitor),
            object_to_guest(service),
            record_type as u32,
            object_to_guest(record_data),
            guest_error,
            entry.info,
        ],
        "CFNetServiceMonitor client callback",
    );
    if guest_error != 0 {
        super::super::free(guest_error);
    }
}

extern "C" fn proxy_callback_trampoline(key: usize, proxy_list: usize, error: usize) {
    let Some(entry) = lookup_callback(key) else {
        return;
    };
    invoke_guest(
        entry.callback,
        &[entry.info, object_to_guest(proxy_list), object_to_guest(error)],
        "CFNetwork proxy auto-config callback",
    );
}
