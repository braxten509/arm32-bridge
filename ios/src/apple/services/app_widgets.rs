//! An app's side of its widgets and live activities: the home screen hears of changes, the app of what is placed.
//!
//! Used by `services::app`, as the app starts. Uses the phone services "widgets" and "activities"
//! (`IosLiveActivities.kt`) and the calls of our WidgetKit and ActivityKit libraries, found by name.
//!
//! An app that links neither library has nothing to connect, and nothing changes for it.
//!
//! Main parts, in order: `connect`, reloads of widgets, and changes of live activities.

use std::ffi::{c_char, CStr, CString};

use super::phone_services;
use crate::apple_system::mach::find_symbol;

const WIDGETS: &str = "widgets";
const ACTIVITIES: &str = "activities";

/// Joins the libraries' listeners to the phone app, when the program has them and the phone app draws them.
pub fn connect() {
    if phone_services::offers(WIDGETS) {
        connect_widgets();
    }
    if phone_services::offers(ACTIVITIES) {
        if let Some(address) = find_symbol(None, "gamebridge_activities_listen") {
            type Listen = extern "C" fn(extern "C" fn(*const c_char, *const c_char, i32, *const c_char, *const c_char));
            // SAFETY: `gamebridge_activities_listen(listener)` of our ActivityKit.
            let listen: Listen = unsafe { std::mem::transmute(address) };
            listen(activity_changed);
        }
    }
}

fn connect_widgets() {
    if let Some(address) = find_symbol(None, "gamebridge_widgets_listen") {
        // SAFETY: `gamebridge_widgets_listen(listener)` of our WidgetKit.
        let listen: extern "C" fn(extern "C" fn(*const c_char)) = unsafe { std::mem::transmute(address) };
        listen(reload);
    }
    let Some(address) = find_symbol(None, "gamebridge_widgets_placed") else {
        return;
    };
    let placed = phone_services::ask_now(WIDGETS, "placed", &[]).and_then(|json| CString::new(json).ok());
    if let Some(json) = placed {
        // SAFETY: `gamebridge_widgets_placed(json)` of our WidgetKit; the string lasts through the call.
        let tell: extern "C" fn(*const c_char) = unsafe { std::mem::transmute(address) };
        tell(json.as_ptr());
    }
}

fn text(address: *const c_char) -> String {
    if address.is_null() {
        return String::new();
    }
    // SAFETY: the libraries hand C strings that last as long as the call they come with.
    unsafe { CStr::from_ptr(address) }.to_string_lossy().into_owned()
}

/// The app wants its widgets of this kind (all when empty) made anew.
extern "C" fn reload(kind: *const c_char) {
    phone_services::ask(WIDGETS, "reload", &[&text(kind)]);
}

extern "C" fn activity_changed(
    type_name: *const c_char,
    identifier: *const c_char,
    state: i32,
    attributes: *const c_char,
    content: *const c_char,
) {
    let state = state.to_string();
    let (type_name, identifier) = (text(type_name), text(identifier));
    let (attributes, content) = (text(attributes), text(content));
    let words = [
        type_name.as_str(),
        identifier.as_str(),
        state.as_str(),
        attributes.as_str(),
        content.as_str(),
    ];
    phone_services::ask(ACTIVITIES, "changed", &words);
}
