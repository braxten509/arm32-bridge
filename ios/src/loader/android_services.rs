//! Joins the phone app's services (`IosPhoneServices.kt`) to the game's side of them.
//!
//! Uses `super::android` to call the activity and `crate::apple::services::phone_services`, the one door every
//! kit uses; so a new service needs no code here.
//!
//! Java leaves an exception when it has no room for a new object, and no further call may be made while it
//! stands: each step is looked at, and a failed one is reported, cleared and ends the work as failed.
//!
//! Main parts, in order: taking and giving values, the start, what the game asks of the app, and the app's news.

use jni_sys::*;

use super::android::{call_activity_on, current_java_activity};
use super::java_text::java_units;
use crate::apple::services::phone_services::{self, Link};

/// Whether the call before left a Java exception; it is reported and cleared.
unsafe fn failed(environment: *mut JNIEnv) -> bool {
    let functions = &**environment;
    if (functions.ExceptionCheck.unwrap())(environment) == 0 {
        return false;
    }
    (functions.ExceptionDescribe.unwrap())(environment);
    (functions.ExceptionClear.unwrap())(environment);
    crate::log!("phone services: Java could not take or give a value");
    true
}

/// The text of a Java string; none when Java cannot hand it over.
unsafe fn text_of(environment: *mut JNIEnv, text: jstring) -> Option<String> {
    if text.is_null() {
        return Some(String::new());
    }
    let units = java_units(environment, text);
    (!failed(environment)).then(|| String::from_utf16_lossy(&units))
}

/// Lets go of the local references that were made; those never made are null.
unsafe fn let_go(environment: *mut JNIEnv, made: &[jobject]) {
    let delete = (**environment).DeleteLocalRef.unwrap();
    made.iter()
        .filter(|object| !object.is_null())
        .for_each(|&object| delete(environment, object));
}

/// Java strings of `texts`, which may hold any character; none, with those made let go, when Java has no room.
unsafe fn java_texts(environment: *mut JNIEnv, texts: [&str; 3]) -> Option<[jstring; 3]> {
    let mut made: [jstring; 3] = [std::ptr::null_mut(); 3];
    for (place, text) in texts.into_iter().enumerate() {
        let units: Vec<u16> = text.encode_utf16().collect();
        made[place] = ((**environment).NewString.unwrap())(environment, units.as_ptr(), units.len() as jsize);
        if failed(environment) || made[place].is_null() {
            let_go(environment, &made);
            return None;
        }
    }
    Some(made)
}

/// A Java array of `bytes`; none when Java has no room.
unsafe fn java_bytes(environment: *mut JNIEnv, bytes: &[u8]) -> Option<jbyteArray> {
    let functions = &**environment;
    let length = jsize::try_from(bytes.len()).ok()?;
    let array = (functions.NewByteArray.unwrap())(environment, length);
    if failed(environment) || array.is_null() {
        let_go(environment, &[array]);
        return None;
    }
    (functions.SetByteArrayRegion.unwrap())(environment, array, 0, length, bytes.as_ptr() as *const jbyte);
    if failed(environment) {
        let_go(environment, &[array]);
        return None;
    }
    Some(array)
}

/// Tells before the game starts which services the app offers.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosServiceNatives_available(
    environment: *mut JNIEnv,
    _natives: jobject,
    names: jstring,
) {
    if let Some(names) = text_of(environment, names) {
        phone_services::set_phone(&names, Link { ask, ask_now });
    }
}

fn ask(service: &str, command: &str, words: &str, bytes: Option<&[u8]>, request: u64) -> bool {
    unsafe {
        let Some(java) = current_java_activity() else {
            return false;
        };
        let environment = java.environment;
        let Some(texts) = java_texts(environment, [service, command, words]) else {
            return false;
        };
        let array = match bytes.map(|bytes| java_bytes(environment, bytes)) {
            Some(None) => {
                let_go(environment, &texts);
                return false;
            }
            made => made.flatten().unwrap_or(std::ptr::null_mut()),
        };
        let done = call_activity_on(
            &java,
            c"phoneService",
            c"(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[BJ)V",
            &[
                jvalue { l: texts[0] },
                jvalue { l: texts[1] },
                jvalue { l: texts[2] },
                jvalue { l: array },
                jvalue { j: request as jlong },
            ],
        );
        let_go(environment, &texts);
        let_go(environment, &[array]);
        done
    }
}

fn ask_now(service: &str, command: &str, words: &str) -> Option<String> {
    let name = c"phoneServiceNow";
    let signature = c"(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";
    unsafe {
        let java = current_java_activity()?;
        let (environment, activity) = (java.environment, java.activity);
        let functions = &**environment;
        let class = (functions.GetObjectClass.unwrap())(environment, activity);
        let method = (functions.GetMethodID.unwrap())(environment, class, name.as_ptr(), signature.as_ptr());
        let_go(environment, &[class]);
        if failed(environment) || method.is_null() {
            return None;
        }
        let texts = java_texts(environment, [service, command, words])?;
        let values = texts.map(|text| jvalue { l: text });
        let answer = (functions.CallObjectMethodA.unwrap())(environment, activity, method, values.as_ptr());
        let thrown = failed(environment);
        let_go(environment, &texts);
        if thrown || answer.is_null() {
            return None;
        }
        let text = text_of(environment, answer as jstring);
        let_go(environment, &[answer]);
        text
    }
}

/// The bytes of a Java array, none for no array; `None` when Java cannot hand them over.
unsafe fn bytes_of(environment: *mut JNIEnv, array: jbyteArray) -> Option<Vec<u8>> {
    if array.is_null() {
        return Some(Vec::new());
    }
    let functions = &**environment;
    let length = (functions.GetArrayLength.unwrap())(environment, array);
    let mut bytes = vec![0u8; length.max(0) as usize];
    (functions.GetByteArrayRegion.unwrap())(environment, array, 0, length, bytes.as_mut_ptr() as *mut jbyte);
    (!failed(environment)).then_some(bytes)
}

/// News of request `request`, or (0) by itself.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosServiceNatives_news(
    environment: *mut JNIEnv,
    _natives: jobject,
    service: jstring,
    request: jlong,
    event: jstring,
    words: jstring,
    bytes: jbyteArray,
) {
    // Each is read only if the one before could be.
    let read = || {
        let service = text_of(environment, service)?;
        let event = text_of(environment, event)?;
        let words = text_of(environment, words)?;
        Some((service, event, words, bytes_of(environment, bytes)?))
    };
    match read() {
        Some((service, event, words, blob)) => {
            phone_services::news_came(&service, request as u64, &event, &words, blob);
        }
        // The request still ends: an answer that cannot be read is none.
        None if request != 0 => {
            phone_services::news_came("", request as u64, "cancelled", "", Vec::new());
        }
        None => {}
    }
}
