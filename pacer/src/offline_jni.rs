//! Android JNI entry points for `dev.braxten.gamebridge.Offline` inside `libgamebridge_pacer.so`.
//!
//! Used by 64-bit Android games whose `Offline.java` helper loads `libgamebridge_pacer.so`.
//! Forwards every JNI call straight to the shared `gamebridge_offline::android_jni` module so
//! 64-bit games share the exact same vault, crawler, and diagnostics engine as 32-bit games.
//!
//! Main parts, in order: exported `Java_dev_braxten_gamebridge_Offline_*` JNI wrappers.

#![cfg(target_os = "android")]

use gamebridge_offline::android_jni;
use jni_sys::{jboolean, jbyteArray, jclass, jint, jobjectArray, jstring, JNIEnv};

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeInit(
    environment: *mut JNIEnv,
    class: jclass,
    files_folder: jstring,
    library_folder: jstring,
    apk_path: jstring,
    build_id: jstring,
) -> jint {
    android_jni::native_init(environment, class, files_folder, library_folder, apk_path, build_id)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeMode(environment: *mut JNIEnv, class: jclass) -> jint {
    android_jni::native_mode(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeAnswer(
    environment: *mut JNIEnv,
    class: jclass,
    scheme: jstring,
    host: jstring,
    port: jint,
    method: jstring,
    uri: jstring,
    headers: jobjectArray,
    body: jbyteArray,
) -> jbyteArray {
    android_jni::native_answer(environment, class, scheme, host, port, method, uri, headers, body)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeRecord(
    environment: *mut JNIEnv,
    class: jclass,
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
    android_jni::native_record(
        environment,
        class,
        scheme,
        host,
        port,
        method,
        uri,
        request_headers,
        request_body,
        status,
        response_headers,
        response_body,
    )
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeRecordDiagnostic(
    environment: *mut JNIEnv,
    class: jclass,
    kind: jstring,
    target: jstring,
    detail: jstring,
    blocking: jboolean,
) {
    android_jni::native_record_diagnostic(environment, class, kind, target, detail, blocking);
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeStatusJson(
    environment: *mut JNIEnv,
    class: jclass,
) -> jstring {
    android_jni::native_status_json(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeDiagnosticsJson(
    environment: *mut JNIEnv,
    class: jclass,
) -> jstring {
    android_jni::native_diagnostics_json(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeSetMode(
    environment: *mut JNIEnv,
    class: jclass,
    mode_code: jint,
) -> jboolean {
    android_jni::native_set_mode(environment, class, mode_code)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeSetModeOptions(
    environment: *mut JNIEnv,
    class: jclass,
    mode_code: jint,
    manual_user_choice: jboolean,
    auto_switched: jboolean,
) -> jboolean {
    android_jni::native_set_mode_options(environment, class, mode_code, manual_user_choice, auto_switched)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeTryAutoSwitchOffline(
    environment: *mut JNIEnv,
    class: jclass,
    require_quiet_window: jboolean,
) -> jboolean {
    android_jni::native_try_auto_switch_offline(environment, class, require_quiet_window)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeDismissReminder(
    environment: *mut JNIEnv,
    class: jclass,
) -> jboolean {
    android_jni::native_dismiss_reminder(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeScanApk(
    environment: *mut JNIEnv,
    class: jclass,
    apk_path: jstring,
) -> jint {
    android_jni::native_scan_apk(environment, class, apk_path)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativePopCrawlBatch(
    environment: *mut JNIEnv,
    class: jclass,
    limit: jint,
) -> jstring {
    android_jni::native_pop_crawl_batch(environment, class, limit)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeReportCrawlResult(
    environment: *mut JNIEnv,
    class: jclass,
    url: jstring,
    http_status: jint,
    headers: jobjectArray,
    body: jbyteArray,
    error_message: jstring,
) -> jboolean {
    android_jni::native_report_crawl_result(environment, class, url, http_status, headers, body, error_message)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeRetryFailedCrawl(
    environment: *mut JNIEnv,
    class: jclass,
) -> jint {
    android_jni::native_retry_failed_crawl(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeExportVault(
    environment: *mut JNIEnv,
    class: jclass,
    output_path: jstring,
) -> jboolean {
    android_jni::native_export_vault(environment, class, output_path)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeImportVault(
    environment: *mut JNIEnv,
    class: jclass,
    input_path: jstring,
) -> jboolean {
    android_jni::native_import_vault(environment, class, input_path)
}
