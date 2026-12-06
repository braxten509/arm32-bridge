//! Android JNI live HTTP/HTTPS helper for iPhone Record mode.
//!
//! Used by `crate::apple::media::web::transport` on Android when an iPhone game is explicitly in
//! `OfflineMode::Record`. Invokes `IosGameActivity.performLiveHttp()` over JNI so iPhone games use
//! Android's native TLS stack and root certificates without adding TLS crates to `ios/`.
//!
//! Main parts, in order: `perform_live_http()` JNI bridge and `decode_live_http_envelope()`.

use jni_sys::*;
use std::ffi::CString;

use super::android::current_java_environment;

/// Runs a live HTTP/HTTPS request through `IosGameActivity.performLiveHttp` in Record mode.
pub(crate) fn perform_live_http(request: &gamebridge_offline::Request) -> Option<gamebridge_offline::Response> {
    unsafe {
        let (environment, activity) = current_java_environment()?;
        let functions = &**environment;
        let class = (functions.GetObjectClass.unwrap())(environment, activity);
        let method = (functions.GetMethodID.unwrap())(
            environment,
            class,
            c"performLiveHttp".as_ptr(),
            c"(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[B)[B".as_ptr(),
        );
        (functions.DeleteLocalRef.unwrap())(environment, class);
        if method.is_null() {
            (functions.ExceptionClear.unwrap())(environment);
            return None;
        }
        let method_text = CString::new(request.method.as_str()).ok()?;
        let url_text = CString::new(format_request_url(request)).ok()?;
        let header_block: String = request
            .headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let headers_text = CString::new(header_block).ok()?;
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
        let arguments = [
            jvalue { l: java_method },
            jvalue { l: java_url },
            jvalue { l: java_headers },
            jvalue { l: java_body },
        ];
        let result_object = (functions.CallObjectMethodA.unwrap())(environment, activity, method, arguments.as_ptr());
        (functions.DeleteLocalRef.unwrap())(environment, java_method);
        (functions.DeleteLocalRef.unwrap())(environment, java_url);
        (functions.DeleteLocalRef.unwrap())(environment, java_headers);
        if !java_body.is_null() {
            (functions.DeleteLocalRef.unwrap())(environment, java_body);
        }
        if (functions.ExceptionCheck.unwrap())(environment) != 0 {
            (functions.ExceptionClear.unwrap())(environment);
            return None;
        }
        if result_object.is_null() {
            return None;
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
        decode_live_http_envelope(&bytes)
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
