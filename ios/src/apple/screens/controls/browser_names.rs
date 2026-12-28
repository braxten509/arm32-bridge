//! The browser name (`User-Agent`) a web view tells servers, and the ways ad kits ask for it.
//!
//! No web engine runs here, but many kits only make a web view to read this name: with
//! `valueForKey:` or with the script `navigator.userAgent`. Both get what WebKit answers.
//!
//! Used by `super::{register, web_kit_calls, web_views}`. Uses
//! `crate::apple::{core_data::string, screens::views, shared}`, `crate::apple_objects::runtime`
//! and `crate::apple_system::system_information`.
//!
//! Main parts, in order: `register`, `script_answer`, and how the name is made.

use super::helpers::copied;
use crate::apple::core_data::{string, system_version};
use crate::apple::screens::views::reported_system_version;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::system_information;

const OWN_NAME: &str = "customUserAgent";
const USUAL_ENDING: &str = "Mobile/15E148";
/// The version WebKit puts in the browser's name from iOS 26 on.
const FROZEN_BROWSER_VERSION: &str = "18_7";

/// Adds the name's methods to `WKWebView`.
pub(super) fn register() {
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("_userAgent", web_kit_name as usize),
            ("customUserAgent", own_name as usize),
            ("setCustomUserAgent:", set_own_name as usize),
        ],
    );
}

/// The answer to `script` when all it does is ask for the browser name of `web`.
pub(super) fn script_answer(web: Id, script: Id) -> Option<Id> {
    if script == 0 {
        return None;
    }
    let text = string::get(script);
    let wanted = text.trim().trim_end_matches(';').trim_end();
    let wanted = wanted.strip_prefix("return ").unwrap_or(wanted);
    let asks = matches!(wanted, "navigator.userAgent" | "window.navigator.userAgent");
    asks.then(|| web_kit_name(web, 0))
}

/// The browser name of a web view.
pub(super) fn name_of(web: Id) -> String {
    string::get(web_kit_name(web, 0))
}

extern "C" fn web_kit_name(this: Id, _: Sel) -> Id {
    let own = own_name(this, 0);
    if !string::get(own).is_empty() {
        return own;
    }
    let mut ending = USUAL_ENDING.to_string();
    if runtime::responds(this, "configuration") {
        let configuration = runtime::send(this, "configuration", &[]);
        let name = runtime::send(configuration, "applicationNameForUserAgent", &[]);
        ending = if name == 0 { String::new() } else { string::get(name) };
    }
    let device = if system_information::device_model().starts_with("iPad") {
        "iPad; CPU OS"
    } else {
        "iPhone; CPU iPhone OS"
    };
    // From iOS 26 on the browser's name no longer counts up: it stays at the last iOS 18.
    let version = match system_version::newer_rules() {
        true => FROZEN_BROWSER_VERSION.to_string(),
        false => reported_system_version().replace('.', "_"),
    };
    let name =
        format!("Mozilla/5.0 ({device} {version} like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) {ending}");
    counted::autorelease(string::make(name.trim_end()))
}

extern "C" fn own_name(this: Id, _: Sel) -> Id {
    match property_get(this, OWN_NAME).unwrap_or(0) as Id {
        0 => counted::autorelease(string::make("")),
        name => name,
    }
}

extern "C" fn set_own_name(this: Id, _: Sel, name: Id) {
    let copy = copied(name);
    property_set_object(this, OWN_NAME, copy);
    counted::release(copy);
}
