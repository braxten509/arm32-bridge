//! 64-bit native C/C++ network hooks (`libssl`, `libcurl`, POSIX sockets, and DNS) for `pacer`.
//!
//! Used by `hooks.rs` to patch game-library GOT/PLT slots and `dlsym` lookups in 64-bit Android
//! games. In `Off` mode every hook performs one lock-free atomic check and calls the real library
//! function directly; in `Record` and `Offline` modes it delegates to `gamebridge_offline::native_http`
//! and `gamebridge_offline::socket_http` (with `AF_UNIX` allocated right at `socket()` time).
//!
//! Main parts, in order: hooked symbol table and slot swapper (`wants`, `swap`), POSIX socket and
//! DNS stand-ins, dynamic `libssl` hooks, and dynamic `libcurl` hooks.

use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_long, c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::{native_http, socket_http, OfflineMode};

const SYMBOLS: &[&str] = &[
    "socket",
    "connect",
    "close",
    "getsockopt",
    "setsockopt",
    "getpeername",
    "getaddrinfo",
    "freeaddrinfo",
    "gethostbyname",
    "SSL_set_tlsext_host_name",
    "SSL_ctrl",
    "SSL_connect",
    "SSL_read",
    "SSL_write",
    "SSL_free",
    "curl_easy_init",
    "curl_easy_setopt",
    "curl_easy_perform",
    "curl_easy_getinfo",
    "curl_easy_cleanup",
];

const INDEX_SOCKET: usize = 0;
const INDEX_CONNECT: usize = 1;
const INDEX_CLOSE: usize = 2;
const INDEX_GETSOCKOPT: usize = 3;
const INDEX_SETSOCKOPT: usize = 4;
const INDEX_GETPEERNAME: usize = 5;
const INDEX_GETADDRINFO: usize = 6;
const INDEX_FREEADDRINFO: usize = 7;
const INDEX_GETHOSTBYNAME: usize = 8;
const INDEX_SSL_SET_SNI: usize = 9;
const INDEX_SSL_CTRL: usize = 10;
const INDEX_SSL_CONNECT: usize = 11;
const INDEX_SSL_READ: usize = 12;
const INDEX_SSL_WRITE: usize = 13;
const INDEX_SSL_FREE: usize = 14;
const INDEX_CURL_INIT: usize = 15;
const INDEX_CURL_SETOPT: usize = 16;
const INDEX_CURL_PERFORM: usize = 17;
const INDEX_CURL_GETINFO: usize = 18;
const INDEX_CURL_CLEANUP: usize = 19;

const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_long = 55;
const CURLOPT_URL: c_int = 10002;
const CURLOPT_WRITEDATA: c_int = 10001;
const CURLOPT_WRITEFUNCTION: c_int = 20011;
const CURLOPT_HEADERDATA: c_int = 10029;
const CURLOPT_HEADERFUNCTION: c_int = 20079;
const CURLOPT_POSTFIELDS: c_int = 10015;
const CURLOPT_POSTFIELDSIZE: c_int = 60;
const CURLOPT_CUSTOMREQUEST: c_int = 10036;
const CURLINFO_RESPONSE_CODE: c_int = 0x200002;

static REAL: [AtomicUsize; 20] = [const { AtomicUsize::new(0) }; 20];

fn synthetic_addrinfos() -> &'static Mutex<HashSet<usize>> {
    static SET: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// True when `symbol` is one of the native network/TLS/curl functions hooked by the offline layer.
pub fn wants(symbol: &str) -> bool {
    symbol_index(symbol).is_some()
}

/// Remembers `found` as the real implementation for `symbol` and returns our replacement address.
pub fn swap(symbol: &str, found: usize) -> Option<usize> {
    let slot = symbol_index(symbol)?;
    let replacement = replacement_address(slot);
    if found == 0 || found == replacement {
        return None;
    }
    match REAL[slot].compare_exchange(0, found, Ordering::SeqCst, Ordering::SeqCst) {
        Ok(_) => Some(replacement),
        Err(known) if known == found => Some(replacement),
        Err(_) => None,
    }
}

fn symbol_index(symbol: &str) -> Option<usize> {
    SYMBOLS.iter().position(|known| *known == symbol)
}

fn replacement_address(slot: usize) -> usize {
    match slot {
        INDEX_SOCKET => hook_socket as *const () as usize,
        INDEX_CONNECT => hook_connect as *const () as usize,
        INDEX_CLOSE => hook_close as *const () as usize,
        INDEX_GETSOCKOPT => hook_getsockopt as *const () as usize,
        INDEX_SETSOCKOPT => hook_setsockopt as *const () as usize,
        INDEX_GETPEERNAME => hook_getpeername as *const () as usize,
        INDEX_GETADDRINFO => hook_getaddrinfo as *const () as usize,
        INDEX_FREEADDRINFO => hook_freeaddrinfo as *const () as usize,
        INDEX_GETHOSTBYNAME => hook_gethostbyname as *const () as usize,
        INDEX_SSL_SET_SNI => hook_ssl_set_sni as *const () as usize,
        INDEX_SSL_CTRL => hook_ssl_ctrl as *const () as usize,
        INDEX_SSL_CONNECT => hook_ssl_connect as *const () as usize,
        INDEX_SSL_READ => hook_ssl_read as *const () as usize,
        INDEX_SSL_WRITE => hook_ssl_write as *const () as usize,
        INDEX_SSL_FREE => hook_ssl_free as *const () as usize,
        INDEX_CURL_INIT => hook_curl_easy_init as *const () as usize,
        INDEX_CURL_SETOPT => hook_curl_easy_setopt as *const () as usize,
        INDEX_CURL_PERFORM => hook_curl_easy_perform as *const () as usize,
        INDEX_CURL_GETINFO => hook_curl_easy_getinfo as *const () as usize,
        INDEX_CURL_CLEANUP => hook_curl_easy_cleanup as *const () as usize,
        _ => unreachable!(),
    }
}

fn real<T: Copy>(slot: usize) -> T {
    let address = REAL[slot].load(Ordering::SeqCst);
    assert!(address != 0, "offline hook {} used before bound", SYMBOLS[slot]);
    unsafe { std::mem::transmute_copy(&address) }
}

#[cfg(target_os = "android")]
fn set_errno(code: c_int) {
    unsafe { *libc::__errno() = code };
}

#[cfg(not(target_os = "android"))]
fn set_errno(code: c_int) {
    unsafe { *libc::__errno_location() = code };
}

// ---- POSIX Socket & DNS Hooks ----

extern "C" fn hook_socket(domain: c_int, socket_type: c_int, protocol: c_int) -> c_int {
    if let Some(descriptor) = socket_http::create_offline_socket(domain, socket_type) {
        return descriptor;
    }
    let call: extern "C" fn(c_int, c_int, c_int) -> c_int = real(INDEX_SOCKET);
    call(domain, socket_type, protocol)
}

extern "C" fn hook_connect(descriptor: c_int, address: *const libc::sockaddr, length: libc::socklen_t) -> c_int {
    if socket_http::is_offline_socket(descriptor) {
        let Some((ipv4, port)) = extract_ipv4_port(address, length) else {
            set_errno(libc::EAFNOSUPPORT);
            return -1;
        };
        if let Some(outcome) = socket_http::connect_offline_socket(descriptor, ipv4, port) {
            return match outcome {
                Ok(code) => code,
                Err(error_code) => {
                    set_errno(error_code);
                    -1
                }
            };
        }
    }
    let call: extern "C" fn(c_int, *const libc::sockaddr, libc::socklen_t) -> c_int = real(INDEX_CONNECT);
    call(descriptor, address, length)
}

extern "C" fn hook_close(descriptor: c_int) -> c_int {
    socket_http::close_offline_socket(descriptor);
    let call: extern "C" fn(c_int) -> c_int = real(INDEX_CLOSE);
    call(descriptor)
}

extern "C" fn hook_getsockopt(
    descriptor: c_int,
    level: c_int,
    option_name: c_int,
    option_value: *mut c_void,
    option_length: *mut libc::socklen_t,
) -> c_int {
    if level == libc::SOL_SOCKET && option_name == libc::SO_ERROR {
        if let Some(error_code) = socket_http::take_offline_socket_error(descriptor) {
            if !option_value.is_null() {
                unsafe { *(option_value as *mut c_int) = error_code };
            }
            if !option_length.is_null() {
                unsafe { *option_length = std::mem::size_of::<c_int>() as libc::socklen_t };
            }
            return 0;
        }
    }
    let call: extern "C" fn(c_int, c_int, c_int, *mut c_void, *mut libc::socklen_t) -> c_int = real(INDEX_GETSOCKOPT);
    call(descriptor, level, option_name, option_value, option_length)
}

extern "C" fn hook_setsockopt(
    descriptor: c_int,
    level: c_int,
    option_name: c_int,
    option_value: *const c_void,
    option_length: libc::socklen_t,
) -> c_int {
    if level == libc::IPPROTO_TCP && socket_http::is_offline_socket(descriptor) {
        return 0;
    }
    let call: extern "C" fn(c_int, c_int, c_int, *const c_void, libc::socklen_t) -> c_int = real(INDEX_SETSOCKOPT);
    call(descriptor, level, option_name, option_value, option_length)
}

extern "C" fn hook_getpeername(descriptor: c_int, address: *mut libc::sockaddr, length: *mut libc::socklen_t) -> c_int {
    if let Some((ipv4, port)) = socket_http::offline_peer_address(descriptor) {
        if !address.is_null() && !length.is_null() {
            let mut sockaddr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
            sockaddr.sin_port = port.to_be();
            sockaddr.sin_addr = libc::in_addr {
                s_addr: u32::from_ne_bytes(ipv4),
            };
            let size = std::mem::size_of::<libc::sockaddr_in>();
            let capacity = unsafe { *length } as usize;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    (&sockaddr as *const libc::sockaddr_in).cast::<u8>(),
                    address.cast::<u8>(),
                    size.min(capacity),
                );
                *length = size as libc::socklen_t;
            }
            return 0;
        }
    }
    let call: extern "C" fn(c_int, *mut libc::sockaddr, *mut libc::socklen_t) -> c_int = real(INDEX_GETPEERNAME);
    call(descriptor, address, length)
}

extern "C" fn hook_getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const libc::addrinfo,
    result: *mut *mut libc::addrinfo,
) -> c_int {
    if socket_http::offline_sockets_active() && !node.is_null() && !result.is_null() {
        if let Ok(hostname) = unsafe { CStr::from_ptr(node) }.to_str() {
            if !hostname.is_empty() {
                let Some(ipv4) = socket_http::resolve_synthetic_host(hostname) else {
                    return libc::EAI_NONAME;
                };
                let port = parse_service(service);
                let mut sockaddr: Box<libc::sockaddr_in> = Box::new(unsafe { std::mem::zeroed() });
                sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
                sockaddr.sin_port = port.to_be();
                sockaddr.sin_addr = libc::in_addr {
                    s_addr: u32::from_ne_bytes(ipv4),
                };
                let sockaddr_pointer = Box::into_raw(sockaddr);
                let mut info: Box<libc::addrinfo> = Box::new(unsafe { std::mem::zeroed() });
                info.ai_family = libc::AF_INET;
                info.ai_socktype = libc::SOCK_STREAM;
                info.ai_protocol = libc::IPPROTO_TCP;
                info.ai_addrlen = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
                info.ai_addr = sockaddr_pointer.cast();
                let info_pointer = Box::into_raw(info);
                synthetic_addrinfos()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .insert(info_pointer as usize);
                unsafe { *result = info_pointer };
                return 0;
            }
        }
    }
    let call: extern "C" fn(*const c_char, *const c_char, *const libc::addrinfo, *mut *mut libc::addrinfo) -> c_int =
        real(INDEX_GETADDRINFO);
    call(node, service, hints, result)
}

extern "C" fn hook_freeaddrinfo(list: *mut libc::addrinfo) {
    if !list.is_null() {
        let owned = synthetic_addrinfos()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&(list as usize));
        if owned {
            unsafe {
                let boxed = Box::from_raw(list);
                if !boxed.ai_addr.is_null() {
                    let _ = Box::from_raw(boxed.ai_addr as *mut libc::sockaddr_in);
                }
            }
            return;
        }
    }
    let call: extern "C" fn(*mut libc::addrinfo) = real(INDEX_FREEADDRINFO);
    call(list)
}

extern "C" fn hook_gethostbyname(name: *const c_char) -> *mut libc::hostent {
    if socket_http::offline_sockets_active() && !name.is_null() {
        if let Ok(hostname) = unsafe { CStr::from_ptr(name) }.to_str() {
            if socket_http::resolve_synthetic_host(hostname).is_none() {
                return std::ptr::null_mut();
            }
        }
    }
    let call: extern "C" fn(*const c_char) -> *mut libc::hostent = real(INDEX_GETHOSTBYNAME);
    call(name)
}

// ---- Dynamic libssl / BoringSSL Hooks ----

extern "C" fn hook_ssl_set_sni(ssl: *mut c_void, hostname: *const c_char) -> c_long {
    if !ssl.is_null() && !hostname.is_null() {
        if let Ok(text) = unsafe { CStr::from_ptr(hostname) }.to_str() {
            native_http::tls_note_hostname(ssl as usize, text.to_string());
        }
    }
    if gamebridge_offline::global_mode() == OfflineMode::Offline {
        return 1;
    }
    let call: extern "C" fn(*mut c_void, *const c_char) -> c_long = real(INDEX_SSL_SET_SNI);
    call(ssl, hostname)
}

extern "C" fn hook_ssl_ctrl(
    ssl: *mut c_void,
    command: c_int,
    long_argument: c_long,
    pointer_argument: *mut c_void,
) -> c_long {
    if command as c_long == SSL_CTRL_SET_TLSEXT_HOSTNAME && !ssl.is_null() && !pointer_argument.is_null() {
        if let Ok(text) = unsafe { CStr::from_ptr(pointer_argument as *const c_char) }.to_str() {
            native_http::tls_note_hostname(ssl as usize, text.to_string());
        }
        if gamebridge_offline::global_mode() == OfflineMode::Offline {
            return 1;
        }
    }
    let call: extern "C" fn(*mut c_void, c_int, c_long, *mut c_void) -> c_long = real(INDEX_SSL_CTRL);
    call(ssl, command, long_argument, pointer_argument)
}

extern "C" fn hook_ssl_connect(ssl: *mut c_void) -> c_int {
    if gamebridge_offline::global_mode() == OfflineMode::Offline {
        return 1;
    }
    let call: extern "C" fn(*mut c_void) -> c_int = real(INDEX_SSL_CONNECT);
    call(ssl)
}

extern "C" fn hook_ssl_write(ssl: *mut c_void, buffer: *const c_void, length: c_int) -> c_int {
    if !ssl.is_null() && !buffer.is_null() && length > 0 {
        let slice = unsafe { std::slice::from_raw_parts(buffer as *const u8, length as usize) };
        if let Some(handled) = native_http::tls_on_write(ssl as usize, slice) {
            return handled as c_int;
        }
    }
    let call: extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int = real(INDEX_SSL_WRITE);
    call(ssl, buffer, length)
}

extern "C" fn hook_ssl_read(ssl: *mut c_void, buffer: *mut c_void, length: c_int) -> c_int {
    if !ssl.is_null() && !buffer.is_null() && length > 0 {
        let slice = unsafe { std::slice::from_raw_parts_mut(buffer as *mut u8, length as usize) };
        if let Some(read_count) = native_http::tls_offline_read(ssl as usize, slice) {
            return read_count as c_int;
        }
    }
    let call: extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int = real(INDEX_SSL_READ);
    let result = call(ssl, buffer, length);
    if result > 0 && !ssl.is_null() && !buffer.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(buffer as *const u8, result as usize) };
        native_http::tls_record_read(ssl as usize, slice);
    }
    result
}

extern "C" fn hook_ssl_free(ssl: *mut c_void) {
    native_http::tls_remove(ssl as usize);
    let call: extern "C" fn(*mut c_void) = real(INDEX_SSL_FREE);
    call(ssl)
}

// ---- Dynamic libcurl Hooks ----

extern "C" fn hook_curl_easy_init() -> *mut c_void {
    let call: extern "C" fn() -> *mut c_void = real(INDEX_CURL_INIT);
    let handle = call();
    if !handle.is_null() {
        native_http::curl_update(handle as usize, |_| {});
    }
    handle
}

extern "C" fn hook_curl_easy_setopt(handle: *mut c_void, option: c_int, parameter: usize) -> c_int {
    if !handle.is_null() && gamebridge_offline::is_global_active() {
        match option {
            CURLOPT_URL if parameter != 0 => {
                if let Ok(url) = unsafe { CStr::from_ptr(parameter as *const c_char) }.to_str() {
                    native_http::curl_update(handle as usize, |session| session.url = url.to_string());
                }
            }
            CURLOPT_CUSTOMREQUEST if parameter != 0 => {
                if let Ok(method) = unsafe { CStr::from_ptr(parameter as *const c_char) }.to_str() {
                    native_http::curl_update(handle as usize, |session| session.method = method.to_string());
                }
            }
            CURLOPT_WRITEFUNCTION => {
                native_http::curl_update(handle as usize, |session| session.write_function = parameter);
            }
            CURLOPT_WRITEDATA => {
                native_http::curl_update(handle as usize, |session| session.write_userdata = parameter);
            }
            CURLOPT_HEADERFUNCTION => {
                native_http::curl_update(handle as usize, |session| session.header_function = parameter);
            }
            CURLOPT_HEADERDATA => {
                native_http::curl_update(handle as usize, |session| session.header_userdata = parameter);
            }
            CURLOPT_POSTFIELDS if parameter != 0 => {
                if let Ok(text) = unsafe { CStr::from_ptr(parameter as *const c_char) }.to_str() {
                    native_http::curl_update(handle as usize, |session| {
                        session.request_body = text.as_bytes().to_vec();
                    });
                }
            }
            CURLOPT_POSTFIELDSIZE => {
                let _ = parameter;
            }
            _ => {}
        }
    }
    let call: extern "C" fn(*mut c_void, c_int, usize) -> c_int = real(INDEX_CURL_SETOPT);
    call(handle, option, parameter)
}

extern "C" fn hook_curl_easy_perform(handle: *mut c_void) -> c_int {
    if !handle.is_null() && gamebridge_offline::global_mode() == OfflineMode::Offline {
        if let Some((response, write_callback, write_data, header_callback, header_data)) =
            native_http::curl_answer_offline(handle as usize)
        {
            if header_callback != 0 {
                let callback: extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize =
                    unsafe { std::mem::transmute(header_callback) };
                let status_line = format!("HTTP/1.1 {} {}\r\n", response.status, response.reason);
                callback(status_line.as_ptr(), 1, status_line.len(), header_data as *mut c_void);
                for (name, value) in &response.headers {
                    let line = format!("{name}: {value}\r\n");
                    callback(line.as_ptr(), 1, line.len(), header_data as *mut c_void);
                }
                callback(b"\r\n".as_ptr(), 1, 2, header_data as *mut c_void);
            }
            if write_callback != 0 {
                let body = response.materialized_body();
                let callback: extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize =
                    unsafe { std::mem::transmute(write_callback) };
                if !body.is_empty() {
                    callback(body.as_ptr(), 1, body.len(), write_data as *mut c_void);
                }
            }
            return 0;
        }
        return 6; // CURLE_COULDNT_RESOLVE_HOST
    }
    let recording = !handle.is_null() && gamebridge_offline::global_mode() == OfflineMode::Record;
    let saved_callbacks = if recording {
        let (write_callback, write_userdata, header_callback, header_userdata) =
            native_http::curl_update(handle as usize, |session| {
                session.captured_headers.clear();
                session.captured_body.clear();
                (
                    session.write_function,
                    session.write_userdata,
                    session.header_function,
                    session.header_userdata,
                )
            });
        let setopt: extern "C" fn(*mut c_void, c_int, usize) -> c_int = real(INDEX_CURL_SETOPT);
        if write_callback != 0 {
            let _ = setopt(handle, CURLOPT_WRITEFUNCTION, record_curl_write as *const () as usize);
            let _ = setopt(handle, CURLOPT_WRITEDATA, handle as usize);
        }
        let _ = setopt(handle, CURLOPT_HEADERFUNCTION, record_curl_header as *const () as usize);
        let _ = setopt(handle, CURLOPT_HEADERDATA, handle as usize);
        Some((write_callback, write_userdata, header_callback, header_userdata))
    } else {
        None
    };

    let call: extern "C" fn(*mut c_void) -> c_int = real(INDEX_CURL_PERFORM);
    let result = call(handle);

    if let Some((write_callback, write_userdata, header_callback, header_userdata)) = saved_callbacks {
        let setopt: extern "C" fn(*mut c_void, c_int, usize) -> c_int = real(INDEX_CURL_SETOPT);
        if write_callback != 0 {
            let _ = setopt(handle, CURLOPT_WRITEFUNCTION, write_callback);
            let _ = setopt(handle, CURLOPT_WRITEDATA, write_userdata);
        }
        let _ = setopt(handle, CURLOPT_HEADERFUNCTION, header_callback);
        let _ = setopt(handle, CURLOPT_HEADERDATA, header_userdata);
        if result == 0 {
            let mut code: c_long = 200;
            if REAL[INDEX_CURL_GETINFO].load(Ordering::SeqCst) != 0 {
                let getinfo: extern "C" fn(*mut c_void, c_int, *mut c_long) -> c_int = real(INDEX_CURL_GETINFO);
                let _ = getinfo(handle, CURLINFO_RESPONSE_CODE, &mut code);
            }
            native_http::curl_finish_record(handle as usize, code);
        }
    }
    result
}

extern "C" fn record_curl_write(data: *const u8, size: usize, count: usize, userdata: *mut c_void) -> usize {
    let total = size.saturating_mul(count);
    let (write_callback, write_data) = native_http::curl_update(userdata as usize, |session| {
        if !data.is_null() && total > 0 && session.captured_body.len() + total <= 16 * 1024 * 1024 {
            let slice = unsafe { std::slice::from_raw_parts(data, total) };
            session.captured_body.extend_from_slice(slice);
        }
        (session.write_function, session.write_userdata)
    });
    if write_callback != 0 {
        let callback: extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize =
            unsafe { std::mem::transmute(write_callback) };
        callback(data, size, count, write_data as *mut c_void)
    } else {
        total
    }
}

extern "C" fn record_curl_header(data: *const u8, size: usize, count: usize, userdata: *mut c_void) -> usize {
    let total = size.saturating_mul(count);
    let (header_callback, header_data) = native_http::curl_update(userdata as usize, |session| {
        if !data.is_null() && total > 0 {
            let slice = unsafe { std::slice::from_raw_parts(data, total) };
            if let Ok(line) = std::str::from_utf8(slice) {
                let trimmed = line.trim();
                if let Some((name, value)) = trimmed.split_once(':') {
                    session
                        .captured_headers
                        .push((name.trim().to_string(), value.trim().to_string()));
                }
            }
        }
        (session.header_function, session.header_userdata)
    });
    if header_callback != 0 {
        let callback: extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize =
            unsafe { std::mem::transmute(header_callback) };
        callback(data, size, count, header_data as *mut c_void)
    } else {
        total
    }
}

extern "C" fn hook_curl_easy_getinfo(handle: *mut c_void, info: c_int, output: *mut c_void) -> c_int {
    if info == CURLINFO_RESPONSE_CODE
        && !handle.is_null()
        && !output.is_null()
        && gamebridge_offline::global_mode() == OfflineMode::Offline
    {
        let code = native_http::curl_update(handle as usize, |session| session.last_http_code);
        if code > 0 {
            unsafe { *(output as *mut c_long) = code as c_long };
            return 0;
        }
    }
    let call: extern "C" fn(*mut c_void, c_int, *mut c_void) -> c_int = real(INDEX_CURL_GETINFO);
    call(handle, info, output)
}

extern "C" fn hook_curl_easy_cleanup(handle: *mut c_void) {
    native_http::curl_remove(handle as usize);
    let call: extern "C" fn(*mut c_void) = real(INDEX_CURL_CLEANUP);
    call(handle)
}

fn extract_ipv4_port(address: *const libc::sockaddr, length: libc::socklen_t) -> Option<([u8; 4], u16)> {
    if address.is_null() || (length as usize) < 8 {
        return None;
    }
    let family = unsafe { (*address).sa_family } as c_int;
    if family == libc::AF_INET && (length as usize) >= std::mem::size_of::<libc::sockaddr_in>() {
        let ipv4_address = unsafe { &*(address as *const libc::sockaddr_in) };
        let octets = ipv4_address.sin_addr.s_addr.to_ne_bytes();
        let port = u16::from_be(ipv4_address.sin_port);
        return Some((octets, port));
    }
    if family == libc::AF_INET6 && (length as usize) >= std::mem::size_of::<libc::sockaddr_in6>() {
        let ipv6_address = unsafe { &*(address as *const libc::sockaddr_in6) };
        let bytes = ipv6_address.sin6_addr.s6_addr;
        if bytes[..10] == [0; 10] && bytes[10] == 0xFF && bytes[11] == 0xFF {
            let port = u16::from_be(ipv6_address.sin6_port);
            return Some(([bytes[12], bytes[13], bytes[14], bytes[15]], port));
        }
    }
    None
}

fn parse_service(service: *const c_char) -> u16 {
    if service.is_null() {
        return 80;
    }
    let Ok(text) = unsafe { CStr::from_ptr(service) }.to_str() else {
        return 80;
    };
    if let Ok(port) = text.trim().parse::<u16>() {
        return port;
    }
    if text.trim().eq_ignore_ascii_case("https") {
        443
    } else {
        80
    }
}
