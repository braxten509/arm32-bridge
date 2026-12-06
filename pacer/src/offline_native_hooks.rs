//! Dynamic `libssl`/BoringSSL and `libcurl` hooks for 64-bit Android games in `pacer`.
//!
//! Used by `offline_hooks.rs` as the replacement targets for TLS and `libcurl` symbols. In `Off`
//! mode every hook performs one lock-free atomic check and forwards directly to the real function;
//! in `Record` and `Offline` modes it delegates to `gamebridge_offline::native_http`.
//!
//! Main parts, in order: TLS/curl option constants, `libssl` hooks (`SSL_*`), `libcurl` hooks
//! (`curl_easy_*`), recording callbacks, and binary `CURLOPT_POSTFIELDS` snapshot helper.

use std::ffi::{c_char, c_int, c_long, c_void, CStr};

use gamebridge_offline::{native_http, OfflineMode};

use super::offline_hooks::{
    has_real, real, INDEX_CURL_CLEANUP, INDEX_CURL_GETINFO, INDEX_CURL_INIT, INDEX_CURL_PERFORM, INDEX_CURL_SETOPT,
    INDEX_SSL_CONNECT, INDEX_SSL_CTRL, INDEX_SSL_FREE, INDEX_SSL_READ, INDEX_SSL_SET_SNI, INDEX_SSL_WRITE,
};

const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_long = 55;
const CURLOPT_URL: c_int = 10002;
const CURLOPT_WRITEDATA: c_int = 10001;
const CURLOPT_WRITEFUNCTION: c_int = 20011;
const CURLOPT_HEADERDATA: c_int = 10029;
const CURLOPT_HEADERFUNCTION: c_int = 20079;
const CURLOPT_POSTFIELDS: c_int = 10015;
const CURLOPT_POSTFIELDSIZE: c_int = 60;
const CURLOPT_POSTFIELDSIZE_LARGE: c_int = 30120;
const CURLOPT_CUSTOMREQUEST: c_int = 10036;
const CURLINFO_RESPONSE_CODE: c_int = 0x200002;
const MAX_POSTFIELDS_BYTES: usize = 16 * 1024 * 1024;

// ---- Dynamic libssl / BoringSSL Hooks ----

pub(super) extern "C" fn hook_ssl_set_sni(ssl: *mut c_void, hostname: *const c_char) -> c_long {
    if gamebridge_offline::is_global_active() && !ssl.is_null() && !hostname.is_null() {
        if let Ok(text) = unsafe { CStr::from_ptr(hostname) }.to_str() {
            native_http::tls_note_hostname(ssl as usize, text.to_string());
        }
        if gamebridge_offline::global_mode() == OfflineMode::Offline {
            return 1;
        }
    }
    let call: extern "C" fn(*mut c_void, *const c_char) -> c_long = real(INDEX_SSL_SET_SNI);
    call(ssl, hostname)
}

pub(super) extern "C" fn hook_ssl_ctrl(
    ssl: *mut c_void,
    command: c_int,
    long_argument: c_long,
    pointer_argument: *mut c_void,
) -> c_long {
    if gamebridge_offline::is_global_active()
        && command as c_long == SSL_CTRL_SET_TLSEXT_HOSTNAME
        && !ssl.is_null()
        && !pointer_argument.is_null()
    {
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

pub(super) extern "C" fn hook_ssl_connect(ssl: *mut c_void) -> c_int {
    if gamebridge_offline::global_mode() == OfflineMode::Offline {
        return 1;
    }
    let call: extern "C" fn(*mut c_void) -> c_int = real(INDEX_SSL_CONNECT);
    call(ssl)
}

pub(super) extern "C" fn hook_ssl_write(ssl: *mut c_void, buffer: *const c_void, length: c_int) -> c_int {
    if !ssl.is_null() && !buffer.is_null() && length > 0 {
        let slice = unsafe { std::slice::from_raw_parts(buffer as *const u8, length as usize) };
        if let Some(handled) = native_http::tls_on_write(ssl as usize, slice) {
            return handled as c_int;
        }
    }
    let call: extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int = real(INDEX_SSL_WRITE);
    call(ssl, buffer, length)
}

pub(super) extern "C" fn hook_ssl_read(ssl: *mut c_void, buffer: *mut c_void, length: c_int) -> c_int {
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

pub(super) extern "C" fn hook_ssl_free(ssl: *mut c_void) {
    if gamebridge_offline::is_global_active() {
        native_http::tls_remove(ssl as usize);
    }
    let call: extern "C" fn(*mut c_void) = real(INDEX_SSL_FREE);
    call(ssl)
}

// ---- Dynamic libcurl Hooks ----

pub(super) extern "C" fn hook_curl_easy_init() -> *mut c_void {
    let call: extern "C" fn() -> *mut c_void = real(INDEX_CURL_INIT);
    let handle = call();
    if gamebridge_offline::is_global_active() && !handle.is_null() {
        native_http::curl_update(handle as usize, |_| {});
    }
    handle
}

pub(super) extern "C" fn hook_curl_easy_setopt(handle: *mut c_void, option: c_int, parameter: usize) -> c_int {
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
            CURLOPT_POSTFIELDS => {
                native_http::curl_update(handle as usize, |session| {
                    session.postfields_pointer = parameter;
                    if parameter == 0 {
                        session.request_body.clear();
                    }
                });
            }
            CURLOPT_POSTFIELDSIZE | CURLOPT_POSTFIELDSIZE_LARGE => {
                let signed = parameter as isize;
                native_http::curl_update(handle as usize, |session| {
                    session.postfields_size = if signed < 0 { None } else { Some(signed as usize) };
                });
            }
            _ => {}
        }
    }
    let call: extern "C" fn(*mut c_void, c_int, usize) -> c_int = real(INDEX_CURL_SETOPT);
    call(handle, option, parameter)
}

pub(super) extern "C" fn hook_curl_easy_perform(handle: *mut c_void) -> c_int {
    if !handle.is_null() && gamebridge_offline::is_global_active() {
        snapshot_curl_postfields(handle as usize);
    }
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
            if has_real(INDEX_CURL_GETINFO) {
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

pub(super) extern "C" fn hook_curl_easy_getinfo(handle: *mut c_void, info: c_int, output: *mut c_void) -> c_int {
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

pub(super) extern "C" fn hook_curl_easy_cleanup(handle: *mut c_void) {
    if gamebridge_offline::is_global_active() {
        native_http::curl_remove(handle as usize);
    }
    let call: extern "C" fn(*mut c_void) = real(INDEX_CURL_CLEANUP);
    call(handle)
}

fn snapshot_curl_postfields(handle: usize) {
    let (pointer, explicit_size) =
        native_http::curl_update(handle, |session| (session.postfields_pointer, session.postfields_size));
    if pointer == 0 {
        return;
    }
    let bytes = match explicit_size {
        Some(length) => {
            let clamped = length.min(MAX_POSTFIELDS_BYTES);
            unsafe { std::slice::from_raw_parts(pointer as *const u8, clamped) }.to_vec()
        }
        None => unsafe { CStr::from_ptr(pointer as *const c_char) }.to_bytes().to_vec(),
    };
    native_http::curl_update(handle, |session| {
        session.request_body = bytes;
    });
}
