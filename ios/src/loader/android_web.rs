//! Joins the phone app's web viewer and the game's web views.
//!
//! The app's calls arrive here straight from Java (IosWebPages.kt). Uses `super::android` to call the activity and
//! `crate::apple::screens::web_pages`.
//!
//! Main parts, in order: the start, what the game asks of a page, news of it, and its requests.

use jni_sys::*;

use super::android::{call_activity_on, current_java_activity};
use super::java_text::java_units;
use crate::apple::screens::web_pages::{self, PageScreen, Part};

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

/// What a request of page `token` gets: `null` lets Android load it, an empty answer refuses it.
///
/// `headers` holds a line "name: value" for each. Runs on the viewer's own threads, and may wait.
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
    let part = Part {
        address: text_of(environment, address),
        method: text_of(environment, method).to_ascii_uppercase(),
        is_page: is_page != 0,
        headers: text_of(environment, headers)
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    };
    let Some(answer) = web_pages::answer(token as u64, &part) else {
        return std::ptr::null_mut();
    };
    let functions = &**environment;
    let length = answer.len() as jsize;
    let array = (functions.NewByteArray.unwrap())(environment, length);
    if !array.is_null() {
        (functions.SetByteArrayRegion.unwrap())(environment, array, 0, length, answer.as_ptr().cast());
    }
    array
}
