//! MetricKit (`MXMetricManager`) stand-in.
//!
//! Used by `super::register`. Provides the shared `MXMetricManager` singleton, tracks
//! subscribers cleanly without delivering system metric payloads, returns empty past-payload
//! arrays, and creates real `os_log_t` handles for `+makeLogHandleWithCategory:`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: shared subscriber list, `register`, and `MXMetricManager` Objective-C
//! methods.

use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols;

const METRIC_LOG_SUBSYSTEM: &str = "com.apple.metrickit";

static SUBSCRIBERS: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Registers `MXMetricManager` and its singleton, subscriber, payload, and log-handle methods.
pub(super) fn register() {
    let manager = define_class("MXMetricManager", "NSObject", 8);
    class_methods(
        manager,
        &[
            ("sharedManager", shared_manager as usize),
            ("makeLogHandleWithCategory:", make_log_handle as usize),
        ],
    );
    methods(
        manager,
        &[
            ("pastPayloads", empty_payloads as usize),
            ("pastDiagnosticPayloads", empty_payloads as usize),
            ("addSubscriber:", add_subscriber as usize),
            ("removeSubscriber:", remove_subscriber as usize),
        ],
    );
}

extern "C" fn shared_manager(_: Class, _: Sel) -> Id {
    static INSTANCE: OnceLock<Id> = OnceLock::new();
    *INSTANCE.get_or_init(|| runtime::alloc_instance(runtime::class_named("MXMetricManager")))
}

extern "C" fn make_log_handle(_: Class, _: Sel, category: Id) -> Id {
    let category_text = if category == 0 {
        String::new()
    } else {
        string::get(category)
    };
    let Some((address, _)) = symbols::lookup("os_log_create") else {
        return 0;
    };
    let Ok(subsystem_name) = CString::new(METRIC_LOG_SUBSYSTEM) else {
        return 0;
    };
    let Ok(category_name) = CString::new(category_text) else {
        return 0;
    };
    let create: extern "C" fn(*const libc::c_char, *const libc::c_char) -> Id = unsafe { std::mem::transmute(address) };
    create(subsystem_name.as_ptr(), category_name.as_ptr())
}

extern "C" fn empty_payloads(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn add_subscriber(_this: Id, _: Sel, subscriber: Id) {
    if subscriber == 0 {
        return;
    }
    note_named(subscriber);
    let mut list = SUBSCRIBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !list.contains(&subscriber) {
        list.push(subscriber);
    }
}

extern "C" fn remove_subscriber(_this: Id, _: Sel, subscriber: Id) {
    note_named(subscriber);
    let mut list = SUBSCRIBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    list.retain(|&existing| existing != subscriber);
}
