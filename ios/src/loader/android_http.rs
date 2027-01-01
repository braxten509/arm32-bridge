//! Android JNI live HTTP/HTTPS helper for iPhone Record and Online modes.
//!
//! Used by `crate::apple::media::web::{session_transfer, transport}` on Android when internet access
//! is enabled. Invokes `IosGameActivity.performLiveHttp()` and `cancelLiveHttp()` over JNI so iPhone
//! games use Android's native TLS stack, streaming uploads/responses, pause/resume, and resumable
//! downloads without adding TLS crates to `ios/`.
//!
//! Uses `super::android`, `crate::apple::media::web::{session_control, session_transfer}`, `jni_sys`,
//! and `gamebridge_offline`.
//!
//! Main parts, in order: request flags, `perform_live_http`, `cancel_live_http`, envelope decoding,
//! and JNI callbacks from `OfflineIosHttp` (`IosHttpNatives`) and `IosGameActivity`.

use jni_sys::*;
use std::ffi::CString;
use std::path::PathBuf;

use super::android::{call_activity, current_java_activity};
use crate::apple::media::web::session_control;
use crate::apple::media::web::session_transfer::{self, Failure, Limits, LiveOptions};

const FLAG_STREAM_UPLOAD: jint = 1 << 0;
const FLAG_STREAM_RESPONSE: jint = 1 << 1;
const FLAG_RECORD_SPOOL: jint = 1 << 2;

/// Runs a live HTTP/HTTPS request through `IosGameActivity.performLiveHttp` in Record and Online mode.
pub(crate) fn perform_live_http(
    request: &gamebridge_offline::Request,
    limits: Limits,
    options: LiveOptions<'_>,
) -> Result<gamebridge_offline::Response, Failure> {
    let method_text = CString::new(request.method.as_str()).map_err(|_| Failure::Connect)?;
    let url_text = CString::new(format_request_url(request)).map_err(|_| Failure::Connect)?;
    let header_block = request
        .headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let headers_text = CString::new(header_block).map_err(|_| Failure::Connect)?;
    let destination = options
        .destination
        .map(|path| CString::new(path.as_os_str().as_encoded_bytes()))
        .transpose()
        .map_err(|_| Failure::CreateFile)?;
    let spool_folder = options
        .spool_folder
        .map(|path| CString::new(path.as_os_str().as_encoded_bytes()))
        .transpose()
        .map_err(|_| Failure::CreateFile)?;
    let mut flags: jint = 0;
    if options.stream_upload {
        flags |= FLAG_STREAM_UPLOAD;
    }
    if options.stream_response {
        flags |= FLAG_STREAM_RESPONSE;
    }
    if gamebridge_offline::global_mode() == gamebridge_offline::OfflineMode::Record {
        flags |= FLAG_RECORD_SPOOL;
    }
    unsafe {
        let java = current_java_activity().ok_or(Failure::Connect)?;
        let (environment, activity) = (java.environment, java.activity);
        let functions = &**environment;
        let class = (functions.GetObjectClass.unwrap())(environment, activity);
        let method = (functions.GetMethodID.unwrap())(
            environment,
            class,
            c"performLiveHttp".as_ptr(),
            c"(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[BIILjava/lang/String;Ljava/lang/String;JJJJI)[B"
                .as_ptr(),
        );
        (functions.DeleteLocalRef.unwrap())(environment, class);
        if method.is_null() {
            (functions.ExceptionClear.unwrap())(environment);
            return Err(Failure::Connect);
        }
        let java_method = (functions.NewStringUTF.unwrap())(environment, method_text.as_ptr());
        let java_url = (functions.NewStringUTF.unwrap())(environment, url_text.as_ptr());
        let java_headers = (functions.NewStringUTF.unwrap())(environment, headers_text.as_ptr());
        let java_body = if options.stream_upload || request.body.is_empty() {
            std::ptr::null_mut()
        } else {
            let array = (functions.NewByteArray.unwrap())(environment, request.body.len() as jsize);
            if !array.is_null() {
                (functions.SetByteArrayRegion.unwrap())(
                    environment,
                    array,
                    0,
                    request.body.len() as jsize,
                    request.body.as_ptr() as *const jbyte,
                );
            }
            array
        };
        let java_path = destination.as_ref().map_or(std::ptr::null_mut(), |path| {
            (functions.NewStringUTF.unwrap())(environment, path.as_ptr())
        });
        let java_spool = spool_folder.as_ref().map_or(std::ptr::null_mut(), |path| {
            (functions.NewStringUTF.unwrap())(environment, path.as_ptr())
        });
        let arguments = [
            jvalue { l: java_method },
            jvalue { l: java_url },
            jvalue { l: java_headers },
            jvalue { l: java_body },
            jvalue {
                i: limits.idle.as_millis().clamp(1, i32::MAX as u128) as jint,
            },
            jvalue {
                i: limits.resource.as_millis().clamp(1, i32::MAX as u128) as jint,
            },
            jvalue { l: java_path },
            jvalue { l: java_spool },
            jvalue {
                j: options.task as jlong,
            },
            jvalue {
                j: options.transfer_id as jlong,
            },
            jvalue {
                j: options.upload_length as jlong,
            },
            jvalue {
                j: options.resume_offset as jlong,
            },
            jvalue { i: flags },
        ];
        let result_object = (functions.CallObjectMethodA.unwrap())(environment, activity, method, arguments.as_ptr());
        (functions.DeleteLocalRef.unwrap())(environment, java_method);
        (functions.DeleteLocalRef.unwrap())(environment, java_url);
        (functions.DeleteLocalRef.unwrap())(environment, java_headers);
        if !java_path.is_null() {
            (functions.DeleteLocalRef.unwrap())(environment, java_path);
        }
        if !java_spool.is_null() {
            (functions.DeleteLocalRef.unwrap())(environment, java_spool);
        }
        if !java_body.is_null() {
            (functions.DeleteLocalRef.unwrap())(environment, java_body);
        }
        if (functions.ExceptionCheck.unwrap())(environment) != 0 {
            (functions.ExceptionClear.unwrap())(environment);
            return Err(Failure::Connect);
        }
        if result_object.is_null() {
            return Err(Failure::Connect);
        }
        let byte_array = result_object as jbyteArray;
        let length = (functions.GetArrayLength.unwrap())(environment, byte_array).max(0) as usize;
        let mut bytes = vec![0u8; length];
        if length > 0 {
            (functions.GetByteArrayRegion.unwrap())(
                environment,
                byte_array,
                0,
                length as jsize,
                bytes.as_mut_ptr() as *mut jbyte,
            );
        }
        (functions.DeleteLocalRef.unwrap())(environment, result_object);
        match bytes
            .get(..4)
            .and_then(|value| value.try_into().ok())
            .map(i32::from_be_bytes)
        {
            Some(-999) => Err(Failure::Cancelled),
            Some(-1001) => Err(Failure::Timeout),
            Some(-1003) => Err(Failure::UnknownHost),
            Some(-1021) => Err(Failure::BodyStreamExhausted),
            Some(-2060) => Err(Failure::RestartFromZero),
            Some(-3003) => Err(Failure::WriteFile),
            _ => decode_live_http_envelope(&bytes).ok_or(Failure::Connect),
        }
    }
}

/// Disconnects an active Android HTTP connection when its task is cancelled.
pub(crate) fn cancel_live_http(task: usize) {
    if task == 0 {
        return;
    }
    unsafe {
        call_activity(c"cancelLiveHttp", c"(J)V", &[jvalue { j: task as jlong }]);
    }
}

fn decode_live_http_envelope(bytes: &[u8]) -> Option<gamebridge_offline::Response> {
    let mut cursor = 0usize;
    let read_word = |offset: &mut usize| -> Option<i32> {
        let end = offset.checked_add(4)?;
        let word = i32::from_be_bytes(bytes.get(*offset..end)?.try_into().ok()?);
        *offset = end;
        Some(word)
    };
    let status = u16::try_from(read_word(&mut cursor)?).ok()?;
    let header_count = usize::try_from(read_word(&mut cursor)?).ok()?;
    let mut headers = Vec::with_capacity(header_count.min(256));
    for _ in 0..header_count {
        let name_length = usize::try_from(read_word(&mut cursor)?).ok()?;
        let name_end = cursor.checked_add(name_length)?;
        let name = String::from_utf8_lossy(bytes.get(cursor..name_end)?).into_owned();
        cursor = name_end;
        let value_length = usize::try_from(read_word(&mut cursor)?).ok()?;
        let value_end = cursor.checked_add(value_length)?;
        let value = String::from_utf8_lossy(bytes.get(cursor..value_end)?).into_owned();
        cursor = value_end;
        headers.push((name, value));
    }
    let body_length = read_word(&mut cursor)?;
    if body_length == -1 {
        let path_length = usize::try_from(read_word(&mut cursor)?).ok()?;
        let path_end = cursor.checked_add(path_length)?;
        let path_text = String::from_utf8_lossy(bytes.get(cursor..path_end)?).into_owned();
        let mut response = gamebridge_offline::Response::from_parts(status, headers, Vec::new());
        response.blob_path = Some(PathBuf::from(path_text));
        return Some(response);
    }
    let body_length = usize::try_from(body_length).ok()?;
    let body_end = cursor.checked_add(body_length)?;
    let body = bytes.get(cursor..body_end)?.to_vec();
    Some(gamebridge_offline::Response::from_parts(status, headers, body))
}

fn format_request_url(request: &gamebridge_offline::Request) -> String {
    if request.uri.starts_with("http://") || request.uri.starts_with("https://") {
        return request.uri.clone();
    }
    let scheme = if request.scheme.is_empty() {
        "http"
    } else {
        request.scheme.as_str()
    };
    let default_port = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
    if request.port <= 0 || request.port == default_port {
        format!("{scheme}://{}{}", request.host, request.uri)
    } else {
        format!("{scheme}://{}:{}{}", request.host, request.port, request.uri)
    }
}

fn decode_headers_block(bytes: &[u8]) -> Vec<(String, String)> {
    let mut cursor = 0usize;
    let read_word = |offset: &mut usize| -> Option<usize> {
        let end = offset.checked_add(4)?;
        let word = u32::from_be_bytes(bytes.get(*offset..end)?.try_into().ok()?) as usize;
        *offset = end;
        Some(word)
    };
    let Some(count) = read_word(&mut cursor) else {
        return Vec::new();
    };
    let mut headers = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        let Some(name_length) = read_word(&mut cursor) else {
            break;
        };
        let Some(name_end) = cursor.checked_add(name_length) else {
            break;
        };
        let Some(name_slice) = bytes.get(cursor..name_end) else {
            break;
        };
        let name = String::from_utf8_lossy(name_slice).into_owned();
        cursor = name_end;
        let Some(value_length) = read_word(&mut cursor) else {
            break;
        };
        let Some(value_end) = cursor.checked_add(value_length) else {
            break;
        };
        let Some(value_slice) = bytes.get(cursor..value_end) else {
            break;
        };
        let value = String::from_utf8_lossy(value_slice).into_owned();
        cursor = value_end;
        headers.push((name, value));
    }
    headers
}

/// Reports download bytes already written by Android, and returns false after cancellation.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeDownloadProgress(
    _environment: *mut JNIEnv,
    _activity: jobject,
    task: jlong,
    count: jlong,
    total: jlong,
    expected: jlong,
) -> jboolean {
    session_transfer::android_progress(task as usize, count as u64, total as u64, u64::try_from(expected).ok())
        as jboolean
}

/// Blocks while the task is suspended; returns false if cancelled.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_waitIfSuspended(
    _environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
) -> jboolean {
    session_control::android_wait(transfer_id as usize) as jboolean
}

/// Reports whether the task is currently suspended (so a read timeout pauses instead of failing).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_isSuspended(
    _environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
) -> jboolean {
    session_control::android_is_suspended(transfer_id as usize) as jboolean
}

/// Reports whether the task has been cancelled.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_isCancelled(
    _environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
) -> jboolean {
    session_control::android_is_cancelled(transfer_id as usize) as jboolean
}

/// Reads the next chunk from an upload stream or file into `buffer`.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_readUpload(
    environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
    buffer: jbyteArray,
) -> jint {
    if buffer.is_null() {
        return 0;
    }
    let functions = &**environment;
    let capacity = (functions.GetArrayLength.unwrap())(environment, buffer).max(0) as usize;
    let mut local = vec![0u8; capacity];
    let read = session_control::android_read_upload(transfer_id as usize, &mut local);
    if read > 0 {
        (functions.SetByteArrayRegion.unwrap())(environment, buffer, 0, read as jsize, local.as_ptr() as *const jbyte);
    }
    read as jint
}

/// Resets or requests a new body stream before retrying an upload (e.g. HTTPS-to-HTTP fallback).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_resetUpload(
    _environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
) -> jboolean {
    session_control::android_reset_upload(transfer_id as usize) as jboolean
}

/// Delivers response status and headers to Rust as soon as they arrive; returns `0`, `1`, or error code.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_onHeaders(
    environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
    status: jint,
    encoded_headers: jbyteArray,
    expected_length: jlong,
) -> jint {
    let headers = if encoded_headers.is_null() {
        Vec::new()
    } else {
        let functions = &**environment;
        let length = (functions.GetArrayLength.unwrap())(environment, encoded_headers).max(0) as usize;
        let mut raw = vec![0u8; length];
        if length > 0 {
            (functions.GetByteArrayRegion.unwrap())(
                environment,
                encoded_headers,
                0,
                length as jsize,
                raw.as_mut_ptr() as *mut jbyte,
            );
        }
        decode_headers_block(&raw)
    };
    let status = u16::try_from(status).unwrap_or(0);
    session_control::android_headers(transfer_id as usize, status, headers, expected_length)
}

/// Delivers one streamed response body chunk (or byte count when `chunk` is null) to Rust.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosHttpNatives_onChunk(
    environment: *mut JNIEnv,
    _natives: jobject,
    transfer_id: jlong,
    chunk: jbyteArray,
    length: jint,
) -> jint {
    if length <= 0 {
        return 0;
    }
    let count = length as usize;
    if chunk.is_null() {
        return session_control::android_chunk(transfer_id as usize, None, count);
    }
    let functions = &**environment;
    let mut bytes = vec![0u8; count];
    (functions.GetByteArrayRegion.unwrap())(environment, chunk, 0, length as jsize, bytes.as_mut_ptr() as *mut jbyte);
    session_control::android_chunk(transfer_id as usize, Some(bytes), count)
}
