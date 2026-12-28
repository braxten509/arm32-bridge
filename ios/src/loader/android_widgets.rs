//! Runs a widget extension on the phone without a screen, and asks it for its widgets and their pictures.
//!
//! Used by `IosWidgetWorker.kt`, in the process ":ioswidget". Uses `super::{android, android_home, start}`, the loaded files'
//! C names (`apple_system::mach`) and our WidgetKit and ActivityKit libraries' calls, found by name.
//!
//! The extension runs on a thread of its own, as a game does. Each question goes to its main thread and the
//! caller waits for the answer a limited time: a widget that never answers leaves its picture as it was.
//!
//! Main parts, in order: starting, waiting for a call to be there, the answers, and the three questions.

use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jni_sys::*;

use super::android::java_string;
use super::android_home::prepare_home;
use crate::apple_system::mach::find_symbol;

/// How long the extension's program may take to load.
const LOAD_TIME: Duration = Duration::from_secs(20);
const LOAD_PAUSE: Duration = Duration::from_millis(50);
/// How long one answer may take; the library itself gives a provider thirty seconds.
const ANSWER_TIME: Duration = Duration::from_secs(35);

/// What a question answers: bytes (a list's JSON or a picture), when to ask again, and the link of a touch.
struct Answer {
    bytes: Vec<u8>,
    next: f64,
    link: String,
}

static WAITING: Mutex<Option<HashMap<usize, SyncSender<Answer>>>> = Mutex::new(None);

/// Starts the program of a widget extension, headless, with its home folder, size in pixels and settings.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWidgetNatives_start(
    environment: *mut JNIEnv,
    _class: jclass,
    app_path: jstring,
    home_path: jstring,
    settings: jstring,
) -> jboolean {
    let app = java_string(environment, app_path);
    let home = java_string(environment, home_path);
    for pair in java_string(environment, settings).split(';') {
        if let Some((key, value)) = pair.split_once('=') {
            std::env::set_var(key.trim(), value.trim());
        }
    }
    prepare_home(&home, "ios-widget");
    let started = std::thread::Builder::new()
        .name("ios-main".into())
        .stack_size(16 << 20)
        .spawn(move || {
            if let Err(error) = super::start::run(&app) {
                crate::log!("widgets: can't start {app}: {error}");
            }
        });
    jboolean::from(started.is_ok())
}

/// The address of a call of our libraries, once the program that links them is loaded.
fn wait_for(name: &str) -> Option<usize> {
    let until = Instant::now() + LOAD_TIME;
    loop {
        if let Some(address) = find_symbol(None, name) {
            return Some(address);
        }
        if Instant::now() >= until {
            crate::log!("widgets: {name} is not in this program");
            return None;
        }
        std::thread::sleep(LOAD_PAUSE);
    }
}

fn expect() -> (usize, Receiver<Answer>) {
    static NUMBER: AtomicUsize = AtomicUsize::new(1);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let (send, receive) = sync_channel(1);
    let mut waiting = WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    waiting.get_or_insert_with(HashMap::new).insert(number, send);
    (number, receive)
}

/// An answer for question `number`; one that comes too late finds nobody.
fn answer(number: usize, answer: Answer) {
    let mut waiting = WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(send) = waiting.as_mut().and_then(|all| all.remove(&number)) {
        let _ = send.send(answer);
    }
}

unsafe fn text(address: *const c_char) -> String {
    if address.is_null() {
        return String::new();
    }
    CStr::from_ptr(address).to_string_lossy().into_owned()
}

extern "C" fn listed(number: usize, json: *const c_char) {
    // SAFETY: the library hands a C string that lasts as long as this call.
    let json = unsafe { text(json) };
    answer(
        number,
        Answer {
            bytes: json.into_bytes(),
            next: -1.0,
            link: String::new(),
        },
    );
}

extern "C" fn drawn(number: usize, picture: *const u8, count: isize, next: f64, link: *const c_char) {
    let count = usize::try_from(count).unwrap_or(0);
    let bytes = match picture.is_null() {
        true => Vec::new(),
        // SAFETY: the library hands `count` bytes that last as long as this call.
        false => unsafe { std::slice::from_raw_parts(picture, count) }.to_vec(),
    };
    // SAFETY: the library hands a C string or null.
    let link = unsafe { text(link) };
    answer(number, Answer { bytes, next, link });
}

unsafe fn java_bytes(environment: *mut JNIEnv, bytes: &[u8]) -> jbyteArray {
    let functions = &**environment;
    let length = jsize::try_from(bytes.len()).unwrap_or(0);
    let array = (functions.NewByteArray.unwrap())(environment, length);
    if !array.is_null() {
        (functions.SetByteArrayRegion.unwrap())(environment, array, 0, length, bytes.as_ptr().cast());
    }
    array
}

/// The extension's widgets as the library's JSON; null when it does not answer.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWidgetNatives_list(
    environment: *mut JNIEnv,
    _class: jclass,
) -> jbyteArray {
    let Some(address) = wait_for("gamebridge_widget_list") else {
        return std::ptr::null_mut();
    };
    // SAFETY: `gamebridge_widget_list(context, done(context, json))`.
    let call: extern "C" fn(usize, extern "C" fn(usize, *const c_char)) = std::mem::transmute(address);
    let (number, receive) = expect();
    call(number, listed);
    match receive.recv_timeout(ANSWER_TIME) {
        Ok(found) => java_bytes(environment, &found.bytes),
        Err(_) => std::ptr::null_mut(),
    }
}

/// An answer as Kotlin reads it: next (8 bytes), the link's length (4) and UTF-8, then the picture, little end first.
unsafe fn packed(environment: *mut JNIEnv, receive: Receiver<Answer>) -> jbyteArray {
    let Ok(found) = receive.recv_timeout(ANSWER_TIME) else {
        return std::ptr::null_mut();
    };
    let mut bytes = found.next.to_le_bytes().to_vec();
    bytes.extend_from_slice(&(found.link.len() as u32).to_le_bytes());
    bytes.extend_from_slice(found.link.as_bytes());
    bytes.extend_from_slice(&found.bytes);
    java_bytes(environment, &bytes)
}

type Drawn = extern "C" fn(usize, *const u8, isize, f64, *const c_char);

/// The picture of a timeline widget of `width` by `height` points at `time` (seconds since 1970).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWidgetNatives_picture(
    environment: *mut JNIEnv,
    _class: jclass,
    kind: jstring,
    family: jint,
    width: jdouble,
    height: jdouble,
    scale: jdouble,
    time: jdouble,
) -> jbyteArray {
    let kind = CString::new(java_string(environment, kind)).unwrap_or_default();
    let Some(address) = wait_for("gamebridge_widget_picture") else {
        return std::ptr::null_mut();
    };
    type Picture = extern "C" fn(*const c_char, i32, f64, f64, f64, f64, usize, Drawn);
    // SAFETY: `gamebridge_widget_picture(kind, family, width, height, scale, time, context, done)`.
    let call: Picture = std::mem::transmute(address);
    let (number, receive) = expect();
    call(kind.as_ptr(), family, width, height, scale, time, number, drawn);
    packed(environment, receive)
}

/// The lock screen view of a live activity, `width` points wide.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosWidgetNatives_activity(
    environment: *mut JNIEnv,
    _class: jclass,
    type_name: jstring,
    identifier: jstring,
    attributes: jstring,
    content: jstring,
    stale: jboolean,
    width: jdouble,
    scale: jdouble,
) -> jbyteArray {
    let native_text = |value| CString::new(java_string(environment, value)).unwrap_or_default();
    let (type_name, identifier) = (native_text(type_name), native_text(identifier));
    let (attributes, content) = (native_text(attributes), native_text(content));
    let Some(address) = wait_for("gamebridge_activity_picture") else {
        return std::ptr::null_mut();
    };
    type Activity =
        extern "C" fn(*const c_char, *const c_char, *const c_char, *const c_char, bool, f64, f64, usize, Drawn);
    // SAFETY: `gamebridge_activity_picture(type, id, attributes, content, stale, width, scale, context, done)`.
    let call: Activity = std::mem::transmute(address);
    let (number, receive) = expect();
    call(
        type_name.as_ptr(),
        identifier.as_ptr(),
        attributes.as_ptr(),
        content.as_ptr(),
        stale != 0,
        width,
        scale,
        number,
        drawn,
    );
    packed(environment, receive)
}
