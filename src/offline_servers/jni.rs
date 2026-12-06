//! Android JNI entry points for `dev.braxten.gamebridge.Offline` inside `libarm32_bridge.so`.
//!
//! Called from the Java offline layer (`offline/java`) in converted 32-bit Android games. Registers
//! the isolated game-family stand-ins (`super::register_families`) and forwards all calls to the
//! shared `gamebridge_offline::android_jni` module so 32-bit and 64-bit games share one engine.
//!
//! Main parts, in order: family registration helper, legacy pack-only fallback initializer, and
//! exported `Java_dev_braxten_gamebridge_Offline_*` JNI entry points.

use gamebridge_offline::android_jni;
use gamebridge_offline::EngineOptions;
use jni_sys::{jboolean, jbyteArray, jclass, jint, jobjectArray, jstring, JNIEnv};

/// Ensures built-in game families (such as Storm8) are registered before any offline call runs.
fn ensure_families() {
    super::register_families();
}

/// Initializes a legacy embedded pack if an old converted APK calls `nativeAnswer` before `nativeInit`.
fn ensure_legacy_pack_if_uninitialized() {
    if gamebridge_offline::global_engine().is_some() {
        return;
    }
    let library_directory = crate::android::app::library_directory().clone();
    if !library_directory.join(gamebridge_offline::PACK_FILE).is_file() {
        return;
    }
    let fallback_files = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let _ = gamebridge_offline::init_global(EngineOptions {
        files_folder: fallback_files,
        library_folder: Some(library_directory),
        apk_path: None,
        build_id: String::new(),
    });
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeInit(
    environment: *mut JNIEnv,
    class: jclass,
    files_folder: jstring,
    library_folder: jstring,
    apk_path: jstring,
    build_id: jstring,
) -> jint {
    ensure_families();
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
    ensure_families();
    ensure_legacy_pack_if_uninitialized();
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
    ensure_families();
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
    ensure_families();
    android_jni::native_record_diagnostic(environment, class, kind, target, detail, blocking);
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeStatusJson(
    environment: *mut JNIEnv,
    class: jclass,
) -> jstring {
    ensure_families();
    android_jni::native_status_json(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeDiagnosticsJson(
    environment: *mut JNIEnv,
    class: jclass,
) -> jstring {
    ensure_families();
    android_jni::native_diagnostics_json(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeSetMode(
    environment: *mut JNIEnv,
    class: jclass,
    mode_code: jint,
) -> jboolean {
    ensure_families();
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
    ensure_families();
    android_jni::native_set_mode_options(environment, class, mode_code, manual_user_choice, auto_switched)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeTryAutoSwitchOffline(
    environment: *mut JNIEnv,
    class: jclass,
    require_quiet_window: jboolean,
) -> jboolean {
    ensure_families();
    android_jni::native_try_auto_switch_offline(environment, class, require_quiet_window)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeDismissReminder(
    environment: *mut JNIEnv,
    class: jclass,
) -> jboolean {
    ensure_families();
    android_jni::native_dismiss_reminder(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeScanApk(
    environment: *mut JNIEnv,
    class: jclass,
    apk_path: jstring,
) -> jint {
    ensure_families();
    android_jni::native_scan_apk(environment, class, apk_path)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativePopCrawlBatch(
    environment: *mut JNIEnv,
    class: jclass,
    limit: jint,
) -> jstring {
    ensure_families();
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
    ensure_families();
    android_jni::native_report_crawl_result(environment, class, url, http_status, headers, body, error_message)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeRetryFailedCrawl(
    environment: *mut JNIEnv,
    class: jclass,
) -> jint {
    ensure_families();
    android_jni::native_retry_failed_crawl(environment, class)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeExportVault(
    environment: *mut JNIEnv,
    class: jclass,
    output_path: jstring,
) -> jboolean {
    ensure_families();
    android_jni::native_export_vault(environment, class, output_path)
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_Offline_nativeImportVault(
    environment: *mut JNIEnv,
    class: jclass,
    input_path: jstring,
) -> jboolean {
    ensure_families();
    android_jni::native_import_vault(environment, class, input_path)
}
