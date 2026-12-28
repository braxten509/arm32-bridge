//! Opening links on the phone, and links that open this game, from the phone or from another app.
//!
//! Used by `crate::apple::register`, which puts these in place of UIKit's answers for a device that can open
//! nothing. Uses the phone service "links" (`IosLinks.kt`), the app's `Info.plist` and `screens::touch`.
//!
//! A link leaves the game only for the player: within a short while of a touch, never by itself at the start.
//! `javascript:`, `file:` and other links into this phone's own data are never handed to Android.
//! `canOpenURL:` answers only for schemes the app declared (`LSApplicationQueriesSchemes`), as Apple documents,
//! and yes for `file:` links, as an iPhone does, with or without a phone app, though they are never opened.
//!
//! A web link opens another installed app with an `NSUserActivity`, as a universal link, when the app claims its
//! site (associated domains) and the site's own file names the app; the phone app asks the site. The sender's
//! identifier is told only between apps of one team.
//!
//! Main parts, in order: `register`, which links may go, `canOpenURL:` and `openURL:`, a link that comes in, and
//! one the app was started with.

use std::sync::Mutex;

use crate::apple::core_data::foundation;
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
use crate::apple_system::mach::{self, block_copy, block_release};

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
/// The activity type of a web link handed to an app.
const BROWSING_WEB: &str = "NSUserActivityTypeBrowsingWeb";

/// A link another app or the phone opened this one with.
pub struct Arrival {
    address: String,
    /// The sender's identifier, empty when it isn't told.
    source: String,
    universal: bool,
}

/// The link the app is being started with, until its launch takes it.
static STARTED_WITH: Mutex<Option<Arrival>> = Mutex::new(None);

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

/// The scheme and address of a link the player may have opened now.
fn for_the_player(url: Id) -> Option<(String, String)> {
    let (scheme, address) = address_of(url)?;
    if NEVER.contains(&scheme.as_str()) {
        crate::log!("game asked to open a {scheme}: link, which is never opened");
        return None;
    }
    if !players_own_call() {
        crate::log!("game asked to open a {scheme}: link without the player's touch, refused");
        return None;
    }
    Some((scheme, address))
}

/// Opens a link for the player, if something can.
fn open_link(url: Id) -> bool {
    let Some((scheme, address)) = for_the_player(url) else {
        return false;
    };
    // Its own scheme comes back to the game, as on an iPhone with no other app claiming it.
    if is_own(&scheme) {
        run_loop::later::later(move || {
            arrive(&Arrival {
                address,
                source: String::new(),
                universal: false,
            });
        });
        return true;
    }
    // What the app wrote for the other one to read is there before it starts.
    foundation::save_changed_defaults();
    phone_services::ask_now(SERVICE, "open", &[&address]).as_deref() == Some("1")
}

extern "C" fn open(_this: Id, _: Sel, url: Id) -> bool {
    open_link(url)
}

extern "C" fn open_with_options(_this: Id, _: Sel, url: Id, options: Id, handler: usize) {
    let key = string::hand_out("UIApplicationOpenURLOptionUniversalLinksOnly");
    let only_apps = options != 0 && {
        let value = runtime::send(options, "objectForKey:", &[key]);
        value != 0 && runtime::send(value, "boolValue", &[]) & 0xFF != 0
    };
    if only_apps {
        open_in_an_app(url, handler);
    } else {
        call_block_on_main_queue(handler, [usize::from(open_link(url)), 0, 0]);
    }
}

/// "Universal links only": opened only when an installed app's website hands it the address. The website is
/// asked first, so the handler hears later.
fn open_in_an_app(url: Id, handler: usize) {
    let web = for_the_player(url).filter(|(scheme, _)| scheme == "http" || scheme == "https");
    let Some((_, address)) = web else {
        call_block_on_main_queue(handler, [0, 0, 0]);
        return;
    };
    foundation::save_changed_defaults();
    let kept = match handler {
        0 => 0,
        handler => block_copy(handler as *mut _) as usize,
    };
    let answer = move |opened: bool| {
        if kept != 0 {
            call_block_on_main_queue(kept, [usize::from(opened), 0, 0]);
            block_release(kept as *mut _);
        }
    };
    let sent = phone_services::ask_and_wait_for_news(SERVICE, "openApp", &[&address], None, move |news| {
        answer(news.is_some_and(|news| news.event == "done"));
    });
    if !sent {
        call_block_on_main_queue(handler, [0, 0, 0]);
        if kept != 0 {
            block_release(kept as *mut _);
        }
    }
}

// ----- A link that comes in -----

fn heard(news: &News) {
    if news.event != "opened" {
        return;
    }
    let word = |place: usize| news.words.get(place).cloned().unwrap_or_default();
    let arrival = Arrival {
        address: word(0),
        source: word(1),
        universal: word(2) == "universal",
    };
    if arrival.address.is_empty() {
        return;
    }
    if app::has_launched() {
        run_loop::later::later(move || arrive(&arrival));
    } else {
        *STARTED_WITH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(arrival);
    }
}

fn new_of(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

/// The delegate of the app's scene when it takes `message`, else nothing.
fn scene_delegate(application: Id, message: &str) -> (Id, Id) {
    if !runtime::responds(application, "connectedScenes") {
        return (0, 0);
    }
    let scenes = runtime::send(application, "connectedScenes", &[]);
    let scene = runtime::send(scenes, "anyObject", &[]);
    let delegate = match scene {
        0 => 0,
        scene => runtime::send(scene, "delegate", &[]),
    };
    if delegate != 0 && runtime::responds(delegate, message) {
        (scene, delegate)
    } else {
        (0, 0)
    }
}

fn url_of(address: &str) -> Id {
    let class = runtime::class_named("NSURL");
    runtime::send(class, "URLWithString:", &[string::hand_out(address)])
}

fn set_of(one: Id) -> Id {
    runtime::send(runtime::class_named("NSSet"), "setWithObject:", &[one])
}

fn open_context(arrival: &Arrival) -> Id {
    let context = new_of("UIOpenURLContext");
    property_set_object(context, "URL", url_of(&arrival.address));
    let options = new_of("UISceneOpenURLOptions");
    if !arrival.source.is_empty() {
        property_set_object(options, "sourceApplication", string::hand_out(&arrival.source));
    }
    property_set_object(context, "options", options);
    context
}

fn web_activity(address: &str) -> Id {
    let made = runtime::send(runtime::class_named("NSUserActivity"), "alloc", &[]);
    let made = runtime::send(made, "initWithActivityType:", &[string::hand_out(BROWSING_WEB)]);
    runtime::send(made, "setWebpageURL:", &[url_of(address)]);
    counted::autorelease(made)
}

fn application() -> Id {
    runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[])
}

/// Hands the app a web address one of its associated domains covers.
fn continue_web(address: &str) {
    let activity = web_activity(address);
    let application = application();
    let (scene, scene_delegate) = scene_delegate(application, "scene:continueUserActivity:");
    if scene_delegate != 0 {
        tell(scene_delegate, "scene:continueUserActivity:", &[scene, activity]);
        return;
    }
    let delegate = runtime::send(application, "delegate", &[]);
    let kind = string::hand_out(BROWSING_WEB);
    let _ = tell(
        delegate,
        "application:willContinueUserActivityWithType:",
        &[application, kind],
    );
    // The delegate may hand back the objects that restore it; there is nothing to do with them.
    let restoring = mach::closure_block(Box::new(|| {}));
    let message = "application:continueUserActivity:restorationHandler:";
    let _ = tell(delegate, message, &[application, activity, restoring]);
}

/// Hands the game a link with one of its own schemes, or a universal link, by whichever of UIKit's ways it has.
fn arrive(arrival: &Arrival) {
    if arrival.universal {
        continue_web(&arrival.address);
        return;
    }
    let url = url_of(&arrival.address);
    if !address_of(url).is_some_and(|(scheme, _)| is_own(&scheme)) {
        return;
    }
    let application = application();
    let (scene, scene_delegate) = scene_delegate(application, "scene:openURLContexts:");
    if scene_delegate != 0 {
        let contexts = set_of(open_context(arrival));
        tell(scene_delegate, "scene:openURLContexts:", &[scene, contexts]);
        return;
    }
    let delegate = runtime::send(application, "delegate", &[]);
    let source = match arrival.source.as_str() {
        "" => 0,
        source => string::hand_out(source),
    };
    // Another app's link says whether its file is to be copied first; the app's own carries nothing.
    let mut entries = Vec::new();
    if source != 0 {
        let number = counted::autorelease(collections::number_bool(false));
        entries.push((string::hand_out("UIApplicationOpenURLOptionsOpenInPlaceKey"), number));
        entries.push((
            string::hand_out("UIApplicationOpenURLOptionsSourceApplicationKey"),
            source,
        ));
    }
    let options = collections::dictionary_from(&entries);
    let newest = "application:openURL:options:";
    if tell(delegate, newest, &[application, url, options]).is_none() {
        let older = "application:openURL:sourceApplication:annotation:";
        if tell(delegate, older, &[application, url, source, 0]).is_none() {
            tell(delegate, "application:handleOpenURL:", &[application, url]);
        }
    }
    counted::release(options);
}

// ----- The link the app was started with -----

/// Takes the link the app is being started with, for its launch.
pub(crate) fn take_start_link() -> Option<Arrival> {
    STARTED_WITH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

/// The launch options that say the app was started with `arrival`; the caller's to release.
pub(crate) fn launch_options(arrival: &Arrival) -> Id {
    let mut entries = Vec::new();
    if arrival.universal {
        let activity = [
            (
                string::hand_out("UIApplicationLaunchOptionsUserActivityTypeKey"),
                string::hand_out(BROWSING_WEB),
            ),
            (
                string::hand_out("UIApplicationLaunchOptionsUserActivityKey"),
                web_activity(&arrival.address),
            ),
        ];
        let activity = counted::autorelease(collections::dictionary_from(&activity));
        entries.push((
            string::hand_out("UIApplicationLaunchOptionsUserActivityDictionaryKey"),
            activity,
        ));
    } else {
        entries.push((
            string::hand_out("UIApplicationLaunchOptionsURLKey"),
            url_of(&arrival.address),
        ));
    }
    if !arrival.source.is_empty() {
        entries.push((
            string::hand_out("UIApplicationLaunchOptionsSourceApplicationKey"),
            string::hand_out(&arrival.source),
        ));
    }
    collections::dictionary_from(&entries)
}

/// What a scene's connection options say of `arrival`: the URL contexts, the activities and the sender.
pub(crate) fn scene_options(arrival: &Arrival) -> [Id; 3] {
    let source = match arrival.source.as_str() {
        "" => 0,
        source => string::hand_out(source),
    };
    if arrival.universal {
        [0, set_of(web_activity(&arrival.address)), source]
    } else {
        [set_of(open_context(arrival)), 0, source]
    }
}

/// An app without scenes hears the link it was started with once more, after its launch.
pub(crate) fn deliver_after_launch(arrival: Arrival) {
    run_loop::later::later(move || arrive(&arrival));
}
