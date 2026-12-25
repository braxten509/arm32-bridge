//! Apple System Log messages as objects: `asl_new`, `asl_set`, `asl_get`, `asl_send`, `asl_search`.
//!
//! Used by `super::register`. Uses `super::system_log` (where a sent message goes) and
//! `crate::loader::{symbols, varargs}`.
//!
//! A message is a list of names and texts. An iPhone app can't read the system's own log, so a
//! search finds nothing.
//!
//! Main parts, in order: the message, `register`, the entry points, and sending.

use libc::c_char;

use super::system_log::ios_asl_log_impl;
use crate::loader::symbols::{lasting_text, Registry};
use crate::loader::varargs::null_terminated_bytes;

const MESSAGE_KEY: &str = "Message";
const LEVEL_KEY: &str = "Level";
/// `ASL_LEVEL_DEBUG`, what a message without a level counts as.
const LEVEL_DEBUG: i32 = 7;

struct Message {
    texts: Vec<(String, String)>,
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "asl_new": new_message, "asl_free": free_message, "asl_set": set_text, "asl_get": get_text,
        "asl_unset": remove_text, "asl_key": name_at, "asl_send": send, "asl_vlog": ios_asl_log_impl,
        "asl_set_query": accept, "asl_search": find_nothing, "asl_next": find_nothing, "asl_prev": find_nothing,
        "aslresponse_next": find_nothing, "aslresponse_free": accept, "asl_release": free_message,
    );
}

extern "C" fn accept() -> i32 {
    0
}

extern "C" fn find_nothing() -> usize {
    0
}

extern "C" fn new_message(_kind: u32) -> *mut Message {
    Box::into_raw(Box::new(Message { texts: Vec::new() }))
}

unsafe extern "C" fn free_message(message: *mut Message) {
    if !message.is_null() {
        drop(Box::from_raw(message));
    }
}

unsafe fn text(pointer: *const c_char) -> String {
    String::from_utf8_lossy(null_terminated_bytes(pointer)).into_owned()
}

unsafe extern "C" fn set_text(message: *mut Message, name: *const c_char, value: *const c_char) -> i32 {
    let Some(message) = message.as_mut() else {
        return -1;
    };
    let (name, value) = (text(name), text(value));
    match message.texts.iter_mut().find(|(known, _)| *known == name) {
        Some((_, kept)) => *kept = value,
        None => message.texts.push((name, value)),
    }
    0
}

unsafe extern "C" fn remove_text(message: *mut Message, name: *const c_char) -> i32 {
    let Some(message) = message.as_mut() else {
        return -1;
    };
    let name = text(name);
    message.texts.retain(|(known, _)| *known != name);
    0
}

fn value_of<'text>(message: &'text Message, name: &str) -> Option<&'text str> {
    let found = message.texts.iter().find(|(known, _)| known == name);
    found.map(|(_, value)| value.as_str())
}

unsafe extern "C" fn get_text(message: *const Message, name: *const c_char) -> usize {
    match message.as_ref() {
        Some(message) => value_of(message, &text(name)).map_or(0, lasting_text),
        None => 0,
    }
}

unsafe extern "C" fn name_at(message: *const Message, index: u32) -> usize {
    match message.as_ref().and_then(|message| message.texts.get(index as usize)) {
        Some((name, _)) => lasting_text(name),
        None => 0,
    }
}

unsafe extern "C" fn send(client: usize, message: *const Message) -> i32 {
    let Some(message) = message.as_ref() else {
        return -1;
    };
    let level = value_of(message, LEVEL_KEY).and_then(|level| level.parse().ok());
    let body = std::ffi::CString::new(value_of(message, MESSAGE_KEY).unwrap_or_default()).unwrap_or_default();
    let arguments = [body.as_ptr() as u64];
    let format = c"%s".as_ptr();
    ios_asl_log_impl(client, 0, level.unwrap_or(LEVEL_DEBUG), format, arguments.as_ptr())
}
