//! Shared Android JNI bindings for `dev.braxten.gamebridge.Offline` (32-bit bridge and 64-bit pacer).
//!
//! Used by thin `#[no_mangle]` JNI wrappers in `src/offline_servers/jni.rs` and `pacer/src/offline_jni.rs`
//! so both `libarm32_bridge.so` and `libgamebridge_pacer.so` expose the exact same Java bridge without
//! duplicating any code. Uses `jni_sys`, `crate::diagnostics`, `crate::engine`, and `crate::http`.
//!
//! Main parts, in order: JNI marshaling helpers (`read_string`, `read_bytes`, `read_headers`,
//! `make_string`, `make_bytes`), then the 13 JNI handler functions invoked by `Offline.java`.

#![cfg(target_os = "android")]

use std::ffi::{CStr, CString};
use std::path::PathBuf;

use jni_sys::{jboolean, jbyteArray, jclass, jint, jobjectArray, jsize, jstring, JNIEnv};

use crate::config::OfflineMode;
use crate::diagnostics::DiagnosticKind;
use crate::engine::EngineOptions;
use crate::http::{Request, Response};
use crate::{
    answer_global, dismiss_global_network_reminder, export_global_vault, global_diagnostics_json, global_mode,
    global_status_json, import_global_vault, init_global, pop_global_crawl_batch, record_global_diagnostic,
    record_global_exchange, report_global_crawl_result, retry_global_failed_crawl, scan_global_apk, set_global_mode,
    set_global_mode_with_options, try_auto_switch_global_offline,
};

macro_rules! jcall {
    ($environment:expr, $function:ident $(, $argument:expr)*) => {
        unsafe { ((**$environment).$function.unwrap())($environment $(, $argument)*) }
    };
}

/// Initializes or reloads the shared vault from real Android `Context.getFilesDir()`.
pub fn native_init(
    environment: *mut JNIEnv,
    _class: jclass,
    files_folder: jstring,
    library_folder: jstring,
    apk_path: jstring,
    build_id: jstring,
) -> jint {
    let files_text = read_string(environment, files_folder);
    if files_text.is_empty() {
        return OfflineMode::Off.as_code() as jint;
    }
    let library_text = read_string(environment, library_folder);
    let apk_text = read_string(environment, apk_path);
    let build_text = read_string(environment, build_id);
    let options = EngineOptions {
        files_folder: PathBuf::from(files_text),
        library_folder: (!library_text.is_empty()).then(|| PathBuf::from(library_text)),
        apk_path: (!apk_text.is_empty()).then(|| PathBuf::from(apk_text)),
        build_id: build_text,
    };
    match init_global(options) {
        Ok(mode) => mode.as_code() as jint,
        Err(_) => OfflineMode::Off.as_code() as jint,
    }
}

/// Returns the active mode (`0 = off`, `1 = record`, `2 = offline`) via a lock-free atomic load.
pub fn native_mode(_environment: *mut JNIEnv, _class: jclass) -> jint {
    global_mode().as_code() as jint
}

/// Answers one HTTP request during Offline Play mode, returning HTTP/1.1 bytes or `null`.
pub fn native_answer(
    environment: *mut JNIEnv,
    _class: jclass,
    scheme: jstring,
    host: jstring,
    port: jint,
    method: jstring,
    uri: jstring,
    headers: jobjectArray,
    body: jbyteArray,
) -> jbyteArray {
    let request = Request {
        scheme: read_string(environment, scheme),
        host: read_string(environment, host),
        port,
        method: read_string(environment, method),
        uri: read_string(environment, uri),
        headers: read_headers(environment, headers),
        body: read_bytes(environment, body),
    };
    if jcall!(environment, ExceptionCheck) != 0 {
        return std::ptr::null_mut();
    }
    let Some(response) = answer_global(&request) else {
        return std::ptr::null_mut();
    };
    make_bytes(environment, &response.to_bytes())
}

/// Records one live server request/response exchange during Record mode.
pub fn native_record(
    environment: *mut JNIEnv,
    _class: jclass,
    scheme: jstring,
    host: jstring,
    port: jint,
    method: jstring,
    uri: jstring,
    request_headers: jobjectArray,
    request_body: jbyteArray,
    status: jint,
    response_headers: jobjectArray,
    response_body: jbyteArray,
) -> jboolean {
    let request = Request {
        scheme: read_string(environment, scheme),
        host: read_string(environment, host),
        port,
        method: read_string(environment, method),
        uri: read_string(environment, uri),
        headers: read_headers(environment, request_headers),
        body: read_bytes(environment, request_body),
    };
    let response = Response::from_parts(
        status.clamp(0, u16::MAX as jint) as u16,
        read_headers(environment, response_headers),
        read_bytes(environment, response_body),
    );
    if jcall!(environment, ExceptionCheck) != 0 {
        return 0;
    }
    match record_global_exchange(&request, &response) {
        Ok(true) => 1,
        _ => 0,
    }
}

/// Records a structured diagnostic event from Java adapters (skipped DEX, WebView limit, TLS lock).
pub fn native_record_diagnostic(
    environment: *mut JNIEnv,
    _class: jclass,
    kind: jstring,
    target: jstring,
    detail: jstring,
    blocking: jboolean,
) {
    let parsed_kind = DiagnosticKind::from_name(&read_string(environment, kind));
    let target_text = read_string(environment, target);
    let detail_text = read_string(environment, detail);
    if jcall!(environment, ExceptionCheck) != 0 {
        return;
    }
    record_global_diagnostic(parsed_kind, target_text, detail_text, blocking != 0);
}

/// Returns a JSON summary of mode, readiness, crawl counts, vault size, and diagnostics.
pub fn native_status_json(environment: *mut JNIEnv, _class: jclass) -> jstring {
    let text = global_status_json().to_string();
    make_string(environment, &text)
}

/// Returns the JSON diagnostics report directly.
pub fn native_diagnostics_json(environment: *mut JNIEnv, _class: jclass) -> jstring {
    let text = global_diagnostics_json().to_string();
    make_string(environment, &text)
}

/// Persists a new per-game offline mode (`0`, `1`, `2`) into `config.json`.
pub fn native_set_mode(_environment: *mut JNIEnv, _class: jclass, mode_code: jint) -> jboolean {
    let mode = OfflineMode::from_code(mode_code.clamp(0, 2) as u8);
    if set_global_mode(mode).is_ok() {
        1
    } else {
        0
    }
}

/// Persists a new per-game offline mode with manual-override and auto-switch flags.
pub fn native_set_mode_options(
    _environment: *mut JNIEnv,
    _class: jclass,
    mode_code: jint,
    manual_user_choice: jboolean,
    auto_switched: jboolean,
) -> jboolean {
    let mode = OfflineMode::from_code(mode_code.clamp(0, 2) as u8);
    if set_global_mode_with_options(mode, manual_user_choice != 0, auto_switched != 0).is_ok() {
        1
    } else {
        0
    }
}

/// Switches `Record` to `Offline` automatically when downloads appear complete and opt-out is unset.
pub fn native_try_auto_switch_offline(
    _environment: *mut JNIEnv,
    _class: jclass,
    require_quiet_window: jboolean,
) -> jboolean {
    if try_auto_switch_global_offline(require_quiet_window != 0).unwrap_or(false) {
        1
    } else {
        0
    }
}

/// Marks the "turn Network back off" reminder dismissed in `config.json`.
pub fn native_dismiss_reminder(_environment: *mut JNIEnv, _class: jclass) -> jboolean {
    if dismiss_global_network_reminder().is_ok() {
        1
    } else {
        0
    }
}

/// Scans `apk_path` to mark bundled APK assets as `AlreadyInApk` in the crawl queue.
pub fn native_scan_apk(environment: *mut JNIEnv, _class: jclass, apk_path: jstring) -> jint {
    let path_text = read_string(environment, apk_path);
    if path_text.is_empty() {
        return 0;
    }
    scan_global_apk(&PathBuf::from(path_text)).unwrap_or(0) as jint
}

/// Returns up to `limit` pending crawl URLs as a JSON string array.
pub fn native_pop_crawl_batch(environment: *mut JNIEnv, _class: jclass, limit: jint) -> jstring {
    let urls = pop_global_crawl_batch(limit.max(1) as usize);
    let encoded = serde_json::to_string(&urls).unwrap_or_else(|_| "[]".to_string());
    make_string(environment, &encoded)
}

/// Records the outcome of one crawled asset URL download into the vault and crawl queue.
pub fn native_report_crawl_result(
    environment: *mut JNIEnv,
    _class: jclass,
    url: jstring,
    http_status: jint,
    headers: jobjectArray,
    body: jbyteArray,
    error_message: jstring,
) -> jboolean {
    let url_text = read_string(environment, url);
    let header_list = read_headers(environment, headers);
    let body_bytes = read_bytes(environment, body);
    let error_text = read_string(environment, error_message);
    if jcall!(environment, ExceptionCheck) != 0 {
        return 0;
    }
    let error_option = (!error_text.is_empty()).then_some(error_text);
    if report_global_crawl_result(
        &url_text,
        http_status.clamp(0, u16::MAX as jint) as u16,
        header_list,
        body_bytes,
        error_option,
    )
    .is_ok()
    {
        1
    } else {
        0
    }
}

/// Resets `FailedRetryable` crawl queue items back to `Pending`.
pub fn native_retry_failed_crawl(_environment: *mut JNIEnv, _class: jclass) -> jint {
    retry_global_failed_crawl().unwrap_or(0) as jint
}

/// Streams the full writable vault into `output_path`.
pub fn native_export_vault(environment: *mut JNIEnv, _class: jclass, output_path: jstring) -> jboolean {
    let path_text = read_string(environment, output_path);
    if path_text.is_empty() {
        return 0;
    }
    if export_global_vault(&PathBuf::from(path_text)).is_ok() {
        1
    } else {
        0
    }
}

/// Atomically imports a vault backup archive from `input_path` and reloads the engine.
pub fn native_import_vault(environment: *mut JNIEnv, _class: jclass, input_path: jstring) -> jboolean {
    let path_text = read_string(environment, input_path);
    if path_text.is_empty() {
        return 0;
    }
    if import_global_vault(&PathBuf::from(path_text)).is_ok() {
        1
    } else {
        0
    }
}

fn read_string(environment: *mut JNIEnv, text: jstring) -> String {
    if text.is_null() {
        return String::new();
    }
    let chars = jcall!(environment, GetStringUTFChars, text, std::ptr::null_mut());
    if chars.is_null() {
        return String::new();
    }
    let owned = unsafe { CStr::from_ptr(chars) }.to_string_lossy().into_owned();
    jcall!(environment, ReleaseStringUTFChars, text, chars);
    owned
}

fn read_bytes(environment: *mut JNIEnv, array: jbyteArray) -> Vec<u8> {
    if array.is_null() {
        return Vec::new();
    }
    let length = jcall!(environment, GetArrayLength, array) as usize;
    let mut output = vec![0u8; length];
    if length > 0 {
        jcall!(
            environment,
            GetByteArrayRegion,
            array,
            0,
            length as jsize,
            output.as_mut_ptr() as *mut i8
        );
    }
    output
}

fn read_headers(environment: *mut JNIEnv, array: jobjectArray) -> Vec<(String, String)> {
    if array.is_null() {
        return Vec::new();
    }
    let count = jcall!(environment, GetArrayLength, array);
    let mut headers = Vec::with_capacity(count.max(0) as usize);
    for i in 0..count {
        let element = jcall!(environment, GetObjectArrayElement, array, i);
        let line = read_string(environment, element as jstring);
        jcall!(environment, DeleteLocalRef, element);
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    headers
}

fn make_string(environment: *mut JNIEnv, text: &str) -> jstring {
    let sanitized = text.replace('\0', "");
    let Ok(cstring) = CString::new(sanitized) else {
        return std::ptr::null_mut();
    };
    jcall!(environment, NewStringUTF, cstring.as_ptr())
}

fn make_bytes(environment: *mut JNIEnv, bytes: &[u8]) -> jbyteArray {
    let array = jcall!(environment, NewByteArray, bytes.len() as jsize);
    if array.is_null() {
        return array;
    }
    if !bytes.is_empty() {
        jcall!(
            environment,
            SetByteArrayRegion,
            array,
            0,
            bytes.len() as jsize,
            bytes.as_ptr() as *const i8
        );
    }
    array
}
