//! Joins the phone app's web viewer and the game's web views.
//!
//! The app's calls arrive here straight from Java (`IosPhoneViews.kt` / `IosWebPages.kt`). Uses
//! `super::android` to call the activity and `crate::apple::screens::web_pages` for commands,
//! streaming responses, staged request bodies, and fetch credentials hints.
//!
//! Main parts, in order: the start, commands to Android, news from Android, streaming requests, and
//! staged request-body / credentials transfers.

use jni_sys::*;

use super::android::{call_activity_on, current_java_activity};
use super::java_text::java_units;
use crate::apple::screens::web_pages::{self, bodies, streams, PageScreen};

/// Stands between the words of a command; no address, script or header holds it.
const BETWEEN: &str = "\u{1f}";

/// Tells before the game starts that this phone has a web viewer.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_available(_environment: *mut JNIEnv, _natives: jobject) {
    web_pages::set_page_screen(PageScreen { ask });
}

/// The text of a Java string.
unsafe fn text_of(environment: *mut JNIEnv, text: jstring) -> String {
    String::from_utf16_lossy(&java_units(environment, text))
}

/// A Java text of any letters; `NewStringUTF` can't take those beyond 16 bits.
unsafe fn java_text(environment: *mut JNIEnv, text: &str) -> jstring {
    let units: Vec<u16> = text.encode_utf16().collect();
    ((**environment).NewString.unwrap())(environment, units.as_ptr(), units.len() as jsize)
}

fn ask(token: u64, command: &str, words: &[&str]) -> bool {
    unsafe {
        let Some(java) = current_java_activity() else {
            return false;
        };
        let environment = java.environment;
        let texts = [
            java_text(environment, command),
            java_text(environment, &words.join(BETWEEN)),
        ];
        let done = texts.iter().all(|text| !text.is_null())
            && call_activity_on(
                &java,
                c"webPage",
                c"(JLjava/lang/String;Ljava/lang/String;)V",
                &[
                    jvalue { j: token as jlong },
                    jvalue { l: texts[0] },
                    jvalue { l: texts[1] },
                ],
            );
        for text in texts.into_iter().filter(|text| !text.is_null()) {
            ((**environment).DeleteLocalRef.unwrap())(environment, text);
        }
        done
    }
}

/// News of page `token`: its kind, and its words with `BETWEEN` between them.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_news(
    environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    kind: jstring,
    words: jstring,
) {
    let words = text_of(environment, words);
    let words = words.split(BETWEEN).map(str::to_string).collect();
    web_pages::told(token as u64, &text_of(environment, kind), words);
}

/// Opens a request of page `token`: `null` lets Android load it, otherwise a tagged response packet.
///
/// Tag `0` = network failure, `1` = complete buffered response, `2` = streaming response head.
/// Runs on the viewer's own threads and may wait for response headers.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_request(
    environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    address: jstring,
    method: jstring,
    is_page: jboolean,
    headers: jstring,
) -> jbyteArray {
    let header_pairs: Vec<(String, String)> = text_of(environment, headers)
        .lines()
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let Some(packet) = web_pages::open_request(
        token as u64,
        &text_of(environment, address),
        &text_of(environment, method),
        is_page != 0,
        header_pairs,
    ) else {
        return std::ptr::null_mut();
    };
    let functions = &**environment;
    let length = packet.len() as jsize;
    let array = (functions.NewByteArray.unwrap())(environment, length);
    if !array.is_null() {
        (functions.SetByteArrayRegion.unwrap())(environment, array, 0, length, packet.as_ptr().cast());
    }
    array
}

/// Reads the next chunk from streaming request `stream_id` into Java `buffer[offset..offset+length]`.
///
/// Returns bytes read (`>= 0`), `-1` on EOF, or `-2` on mid-stream error.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_requestRead(
    environment: *mut JNIEnv,
    _natives: jobject,
    stream_id: jlong,
    buffer: jbyteArray,
    offset: jint,
    length: jint,
) -> jint {
    if buffer.is_null() || offset < 0 || length <= 0 {
        return 0;
    }
    let functions = &**environment;
    let total = (functions.GetArrayLength.unwrap())(environment, buffer);
    if offset >= total {
        return 0;
    }
    let count = (length as usize).min((total - offset) as usize);
    let mut chunk = vec![0u8; count];
    let read = streams::read_stream(stream_id as u64, &mut chunk);
    if read > 0 {
        (functions.SetByteArrayRegion.unwrap())(environment, buffer, offset, read, chunk.as_ptr().cast());
    }
    read
}

/// Closes streaming request `stream_id`, invoking `stopURLSchemeTask:` if still active.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_requestClose(
    _environment: *mut JNIEnv,
    _natives: jobject,
    stream_id: jlong,
) {
    streams::close_stream(stream_id as u64);
}

/// Stores a document-bound staged request body and returns whether it fit within the 32 MiB limit.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_stageBody(
    environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    body_id: jlong,
    document_id: jlong,
    origin: jstring,
    method: jstring,
    address: jstring,
    content_type: jstring,
    bytes: jbyteArray,
) -> jboolean {
    let payload = if bytes.is_null() {
        Vec::new()
    } else {
        let functions = &**environment;
        let length = (functions.GetArrayLength.unwrap())(environment, bytes).max(0) as usize;
        let mut out = vec![0u8; length];
        if length > 0 {
            (functions.GetByteArrayRegion.unwrap())(environment, bytes, 0, length as jsize, out.as_mut_ptr().cast());
        }
        out
    };
    let accepted = bodies::stage_body(
        token as u64,
        body_id as u64,
        document_id as u64,
        text_of(environment, origin),
        text_of(environment, method),
        text_of(environment, address),
        text_of(environment, content_type),
        payload,
    );
    jboolean::from(accepted)
}

/// Marks upload `body_id` refused early on Android so any waiting sync request fails immediately.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_refuseBody(
    _environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    body_id: jlong,
) {
    bodies::refuse_body(token as u64, body_id as u64);
}

/// Drops an aborted staged request body before it is claimed.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_dropBody(
    _environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    body_id: jlong,
) {
    bodies::drop_body(token as u64, body_id as u64);
}

/// Clears unclaimed staged bodies and credentials hints for a document that navigated away.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_clearDocumentBodies(
    _environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    document_id: jlong,
) {
    bodies::clear_document_bodies(token as u64, document_id as u64);
}

/// Records the fetch/XHR credentials mode for an upcoming natively fetched request.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWebNatives_recordCredentials(
    environment: *mut JNIEnv,
    _natives: jobject,
    token: jlong,
    document_id: jlong,
    origin: jstring,
    method: jstring,
    address: jstring,
    mode: jstring,
) {
    bodies::record_credentials(
        token as u64,
        document_id as u64,
        text_of(environment, origin),
        text_of(environment, method),
        text_of(environment, address),
        &text_of(environment, mode),
    );
}
