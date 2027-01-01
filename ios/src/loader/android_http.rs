//! Android JNI live HTTP/HTTPS helper for iPhone Record mode.
//!
//! Used by `crate::apple::media::web::transport` on Android when an iPhone game is explicitly in
//! `OfflineMode::Record` and `Online`. Invokes `IosGameActivity.performLiveHttp()` over JNI so iPhone games use
//! Android's native TLS stack and root certificates without adding TLS crates to `ios/`.
//!
//! Main parts, in order: `perform_live_http()` JNI bridge and `decode_live_http_envelope()`.

use jni_sys::*;
use std::ffi::CString;
use std::path::Path;

use super::android::current_java_activity;
use crate::apple::media::web::session_transfer::{self, Failure, Limits};

/// Runs a live HTTP/HTTPS request through `IosGameActivity.performLiveHttp` in Record and Online mode.
pub(crate) fn perform_live_http(
    request: &gamebridge_offline::Request,
    limits: Limits,
    destination: Option<&Path>,
    task: usize,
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
    let destination = destination
        .map(|path| CString::new(path.as_os_str().as_encoded_bytes()))
        .transpose()
        .map_err(|_| Failure::CreateFile)?;
    unsafe {
        let java = current_java_activity().ok_or(Failure::Connect)?;
        let (environment, activity) = (java.environment, java.activity);
        let functions = &**environment;
        let class = (functions.GetObjectClass.unwrap())(environment, activity);
        let method = (functions.GetMethodID.unwrap())(
            environment,
            class,
            c"performLiveHttp".as_ptr(),
            c"(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[BIILjava/lang/String;J)[B".as_ptr(),
        );
        (functions.DeleteLocalRef.unwrap())(environment, class);
        if method.is_null() {
            (functions.ExceptionClear.unwrap())(environment);
            return Err(Failure::Connect);
        }
        let java_method = (functions.NewStringUTF.unwrap())(environment, method_text.as_ptr());
        let java_url = (functions.NewStringUTF.unwrap())(environment, url_text.as_ptr());
        let java_headers = (functions.NewStringUTF.unwrap())(environment, headers_text.as_ptr());
        let java_body = if request.body.is_empty() {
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
            jvalue { j: task as jlong },
        ];
        let result_object = (functions.CallObjectMethodA.unwrap())(environment, activity, method, arguments.as_ptr());
        (functions.DeleteLocalRef.unwrap())(environment, java_method);
        (functions.DeleteLocalRef.unwrap())(environment, java_url);
        (functions.DeleteLocalRef.unwrap())(environment, java_headers);
        (functions.DeleteLocalRef.unwrap())(environment, java_path);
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
            Some(-1001) => Err(Failure::Timeout),
            Some(-1003) => Err(Failure::UnknownHost),
            Some(-3003) => Err(Failure::WriteFile),
            _ => decode_live_http_envelope(&bytes).ok_or(Failure::Connect),
        }
    }
}

fn decode_live_http_envelope(bytes: &[u8]) -> Option<gamebridge_offline::Response> {
    let mut cursor = 0usize;
    let read_word = |offset: &mut usize| -> Option<usize> {
        let end = offset.checked_add(4)?;
        let word = u32::from_be_bytes(bytes.get(*offset..end)?.try_into().ok()?) as usize;
        *offset = end;
        Some(word)
    };
    let status = read_word(&mut cursor)? as u16;
    let header_count = read_word(&mut cursor)?;
    let mut headers = Vec::with_capacity(header_count.min(256));
    for _ in 0..header_count {
        let name_length = read_word(&mut cursor)?;
        let name_end = cursor.checked_add(name_length)?;
        let name = String::from_utf8_lossy(bytes.get(cursor..name_end)?).into_owned();
        cursor = name_end;
        let value_length = read_word(&mut cursor)?;
        let value_end = cursor.checked_add(value_length)?;
        let value = String::from_utf8_lossy(bytes.get(cursor..value_end)?).into_owned();
        cursor = value_end;
        headers.push((name, value));
    }
    let body_length = read_word(&mut cursor)?;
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
