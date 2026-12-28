//! Opening links on the phone, and links that open this game.
//!
//! Used by `crate::apple::register`, which puts these in place of UIKit's answers for a device that can open
//! nothing. Uses the phone service "links" (`IosLinks.kt`), the app's `Info.plist` and `screens::touch`.
//!
//! A link leaves the game only for the player: within a short while of a touch, never by itself at the start.
//! `javascript:`, `file:` and other links into this phone's own data are never handed to Android.
//! `canOpenURL:` answers only for schemes the app declared (`LSApplicationQueriesSchemes`), as Apple documents,
//! and yes for `file:` links, as an iPhone does, with or without a phone app, though they are never opened.
//!
//! Main parts, in order: `register`, which links may go, `canOpenURL:` and `openURL:`, and a link that comes in.

use crate::apple::core_data::plist::Value;
use crate::apple::core_data::run_loop::later::call_block_on_main_queue;
use crate::apple::core_data::system_version::{app_info, sdk_of_app};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::screens::controls::tell;
use crate::apple::screens::touch;
use crate::apple::services::app;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};

const SERVICE: &str = "links";
/// How long after the player's touch a link may still be opened, as after a request the button started.
const TOUCH_SECONDS: f64 = 10.0;
/// Schemes that would hand Android this phone's own data or run a script.
const NEVER: [&str; 6] = ["javascript", "file", "content", "data", "intent", "android-app"];
/// Schemes an iPhone answers about without their being declared.
const UNDECLARED: [&str; 10] = [
    "http",
    "https",
    "sms",
    "maps",
    "app-settings",
    "ftp",
    "webcal",
    "shareddocuments",
    "calshow",
    "x-apple-reminderkit",
];
/// The first SDK whose apps must declare the schemes they ask about.
const DECLARING_SDK: u32 = 9;
/// `UIApplicationStateBackground`.
const BACKGROUND: usize = 2;

/// Puts in place `canOpenURL:` and, where the phone app can open links, its ways of opening them.
pub fn register() {
    let application = runtime::class_named("UIApplication");
    methods(application, &[("canOpenURL:", can_open as usize)]);
    if !phone_services::offers(SERVICE) {
        return;
    }
    methods(
        application,
        &[
            ("openURL:", open as usize),
            ("openURL:options:completionHandler:", open_with_options as usize),
        ],
    );
    phone_services::listen(SERVICE, heard);
}

fn address_of(url: Id) -> Option<(String, String)> {
    if url == 0 {
        return None;
    }
    let text = |message: &str| match runtime::send(url, message, &[]) {
        0 => String::new(),
        text => string::get(text),
    };
    let scheme = text("scheme").to_ascii_lowercase();
    (!scheme.is_empty()).then(|| (scheme, text("absoluteString")))
}

fn listed(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    match value {
        Some(Value::Array(items)) => items.iter(),
        _ => [].iter(),
    }
}

fn names_scheme(list: Option<&Value>, scheme: &str) -> bool {
    listed(list).any(|item| matches!(item, Value::String(name) if name.eq_ignore_ascii_case(scheme)))
}

/// Whether the app's own `CFBundleURLTypes` claim this scheme.
fn is_own(scheme: &str) -> bool {
    listed(app_info().and_then(|info| info.get("CFBundleURLTypes")))
        .any(|kind| names_scheme(kind.get("CFBundleURLSchemes"), scheme))
}

fn may_ask_about(scheme: &str) -> bool {
    UNDECLARED.contains(&scheme)
        || sdk_of_app().is_some_and(|major| major < DECLARING_SDK)
        || names_scheme(
            app_info().and_then(|info| info.get("LSApplicationQueriesSchemes")),
            scheme,
        )
}

extern "C" fn can_open(_this: Id, _: Sel, url: Id) -> bool {
    let Some((scheme, address)) = address_of(url) else {
        return false;
    };
    // A file of the game's own counts as openable; it still never goes to Android.
    if scheme == "file" {
        return true;
    }
    // Without a phone app there is nothing else to open a link with.
    if !phone_services::offers(SERVICE) || NEVER.contains(&scheme.as_str()) {
        return false;
    }
    if !may_ask_about(&scheme) {
        crate::log!("canOpenURL: the app may not ask about \"{scheme}\" (LSApplicationQueriesSchemes)");
        return false;
    }
    is_own(&scheme) || phone_services::ask_now(SERVICE, "can", &[&address]).as_deref() == Some("1")
}

/// Whether the player is using the game now.
fn players_own_call() -> bool {
    app::STATE.load(std::sync::atomic::Ordering::Acquire) != BACKGROUND
        && (touch::fingers_down() || touch::seconds_since_touch().is_some_and(|since| since < TOUCH_SECONDS))
}

/// Opens a link for the player, if something can.
fn open_link(url: Id) -> bool {
    let Some((scheme, address)) = address_of(url) else {
        return false;
    };
    if NEVER.contains(&scheme.as_str()) {
        crate::log!("game asked to open a {scheme}: link, which is never opened");
        return false;
    }
    if !players_own_call() {
        crate::log!("game asked to open a {scheme}: link without the player's touch, refused");
        return false;
    }
    // Its own scheme comes back to the game, as on an iPhone with no other app claiming it.
    if is_own(&scheme) {
        run_loop::later::later(move || arrive(&address));
        return true;
    }
    phone_services::ask_now(SERVICE, "open", &[&address]).as_deref() == Some("1")
}

extern "C" fn open(_this: Id, _: Sel, url: Id) -> bool {
    open_link(url)
}

extern "C" fn open_with_options(_this: Id, _: Sel, url: Id, options: Id, handler: usize) {
    // Whether a web address belongs to an installed app isn't known here, so none counts as such.
    let key = string::hand_out("UIApplicationOpenURLOptionUniversalLinksOnly");
    let only_apps = options != 0 && {
        let value = runtime::send(options, "objectForKey:", &[key]);
        value != 0 && runtime::send(value, "boolValue", &[]) & 0xFF != 0
    };
    let opened = !only_apps && open_link(url);
    call_block_on_main_queue(handler, [usize::from(opened), 0, 0]);
}

// ----- A link that comes in -----

fn heard(news: &News) {
    if news.event == "opened" {
        if let Some(address) = news.words.first().cloned() {
            run_loop::later::later(move || arrive(&address));
        }
    }
}

fn new_of(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

/// The delegate of the app's scene when it takes links, else nothing.
fn scene_delegate(application: Id) -> (Id, Id) {
    if !runtime::responds(application, "connectedScenes") {
        return (0, 0);
    }
    let scenes = runtime::send(application, "connectedScenes", &[]);
    let scene = runtime::send(scenes, "anyObject", &[]);
    let delegate = match scene {
        0 => 0,
        scene => runtime::send(scene, "delegate", &[]),
    };
    if delegate != 0 && runtime::responds(delegate, "scene:openURLContexts:") {
        (scene, delegate)
    } else {
        (0, 0)
    }
}

/// Hands the game a link with one of its own schemes, by whichever of UIKit's ways it has.
fn arrive(address: &str) {
    let class = runtime::class_named("NSURL");
    let url = runtime::send(class, "URLWithString:", &[string::hand_out(address)]);
    if !address_of(url).is_some_and(|(scheme, _)| is_own(&scheme)) {
        return;
    }
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let (scene, scene_delegate) = scene_delegate(application);
    if scene_delegate != 0 {
        let context = new_of("UIOpenURLContext");
        property_set_object(context, "URL", url);
        property_set_object(context, "options", new_of("UISceneOpenURLOptions"));
        let class = runtime::class_named("NSSet");
        let contexts = runtime::send(class, "setWithObject:", &[context]);
        tell(scene_delegate, "scene:openURLContexts:", &[scene, contexts]);
        return;
    }
    let delegate = runtime::send(application, "delegate", &[]);
    let none = collections::dictionary_from(&[]);
    let newest = "application:openURL:options:";
    if tell(delegate, newest, &[application, url, none]).is_none() {
        let older = "application:openURL:sourceApplication:annotation:";
        if tell(delegate, older, &[application, url, 0, 0]).is_none() {
            tell(delegate, "application:handleOpenURL:", &[application, url]);
        }
    }
    counted::release(none);
}
