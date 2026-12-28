//! Running an extension's own program: its context, its first object or screen, and how its request ends.
//!
//! Used by `super::register`. Uses `hand_off`, `services::app` (the run loop without a delegate), the storyboard,
//! `screens::views` and the phone service "extensions".
//!
//! `NSExtensionMain` reads `NSExtension` from the extension's `Info.plist`, makes the storyboard's first screen or
//! the principal class, hands it the context with the shared items, and shows it. Completing or cancelling the
//! request writes what comes back and ends the process.
//!
//! Main parts, in order: the entry, the first object, the context's methods, ending, and the notification.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::{hand_off, REQUEST_SETTING, SERVICE};
use crate::apple::core_data::plist::Value;
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::system_version::app_info;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::call_block_later;
use crate::apple::screens::views;
use crate::apple::services::{app, phone_services};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::report;

/// The extension point of the screen under an opened notification.
const NOTIFICATION_CONTENT: &str = "com.apple.usernotifications.content-extension";

static CONTEXT: AtomicUsize = AtomicUsize::new(0);
static ENDED: AtomicBool = AtomicBool::new(false);

/// The folder the phone app made for this request.
fn request_folder() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os(REQUEST_SETTING)?);
    folder.is_absolute().then_some(folder)
}

/// `int NSExtensionMain(int argc, char *argv[])`, an extension's whole program.
pub(super) extern "C" fn extension_main(_argc: i32, _argv: usize) -> i32 {
    app::run_without_delegate(begin);
}

fn text_of(information: &Value, key: &str) -> String {
    match information.get(key) {
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

fn begin() {
    let Some(extension) = app_info().and_then(|information| information.get("NSExtension")) else {
        crate::log!("STOP: NSExtensionMain without NSExtension in Info.plist");
        report::finish(1);
    };
    let context = runtime::send(runtime::class_named("NSExtensionContext"), "alloc", &[]);
    let context = runtime::send(context, "init", &[]);
    give_context(context);
    let storyboard = text_of(extension, "NSExtensionMainStoryboard");
    let principal = text_of(extension, "NSExtensionPrincipalClass");
    let object = first_object(&storyboard, &principal);
    if object == 0 {
        crate::log!("STOP: the extension's first object can't be made (\"{storyboard}{principal}\")");
        end(false);
        return;
    }
    if runtime::responds(object, "beginRequestWithExtensionContext:") {
        runtime::send(object, "beginRequestWithExtensionContext:", &[context]);
    }
    if runtime::is_kind_of(object, runtime::class_named("UIViewController")) {
        show(object);
    }
    if text_of(extension, "NSExtensionPointIdentifier") == NOTIFICATION_CONTENT
        && runtime::responds(object, "didReceiveNotification:")
    {
        if let Some(notification) = notification() {
            runtime::send(object, "didReceiveNotification:", &[notification]);
        }
    }
}

/// The first screen of the storyboard, else an object of the principal class; it lives as long as the process.
fn first_object(storyboard: &str, principal: &str) -> Id {
    if !storyboard.is_empty() {
        let storyboard = runtime::send(
            runtime::class_named("UIStoryboard"),
            "storyboardWithName:bundle:",
            &[string::hand_out(storyboard), 0],
        );
        return match storyboard {
            0 => 0,
            found => counted::retain(runtime::send(found, "instantiateInitialViewController", &[])),
        };
    }
    match views::class_of_name(principal) {
        0 => 0,
        class => runtime::send(runtime::send(class, "alloc", &[]), "init", &[]),
    }
}

fn show(controller: Id) {
    let (width, height, _) = views::reported_screen_points();
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    let window = runtime::send(window, "init", &[]);
    send_struct(window, "setFrame:", Rect::new(0.0, 0.0, width, height));
    runtime::send(window, "setRootViewController:", &[controller]);
    runtime::send(window, "makeKeyAndVisible", &[]);
}

/// Puts the request's context in place: its items, its endings, and `extensionContext` on every view controller.
fn give_context(context: Id) {
    CONTEXT.store(context, Ordering::Release);
    let folder = request_folder();
    let items = folder.map(|folder| hand_off::read(&folder.join("request")));
    let items = items.and_then(|shared| shared.item()).into_iter().collect::<Vec<Id>>();
    property_set_object(context, "inputItems", collections::array_autoreleased(&items));
    methods(
        runtime::class_named("NSExtensionContext"),
        &[
            ("completeRequestReturningItems:completionHandler:", complete as usize),
            ("cancelRequestWithError:", cancel as usize),
            ("dismissNotificationContentExtension", dismiss as usize),
            ("performNotificationDefaultAction", dismiss as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[("extensionContext", context_of as usize)],
    );
}

extern "C" fn context_of(_this: Id, _: Sel) -> Id {
    CONTEXT.load(Ordering::Acquire)
}

extern "C" fn complete(_this: Id, _: Sel, items: Id, completion: usize) {
    let returned = match items {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    match request_folder() {
        Some(folder) if !ENDED.load(Ordering::Acquire) => {
            // Given up on when a returned thing never arrives: the request is cancelled.
            hand_off::write(&folder.join("reply"), &returned, end);
        }
        _ => end(true),
    }
    // `expired` is NO: the extension still had its time.
    call_block_later(completion, [0, 0, 0]);
}

extern "C" fn cancel(_this: Id, _: Sel, _error: Id) {
    end(false);
}

/// A notification's view asks to be closed.
extern "C" fn dismiss(_this: Id, _: Sel) {
    end(false);
}

/// Tells the phone app the request is over, once; it closes the extension's screen and process.
fn end(completed: bool) {
    if ENDED.swap(true, Ordering::AcqRel) {
        return;
    }
    later(move || {
        let word = if completed { "1" } else { "0" };
        if !phone_services::ask(SERVICE, "done", &[word]) {
            report::finish(0);
        }
    });
}

/// The notification the screen was opened for, from the words the phone app wrote.
fn notification() -> Option<Id> {
    let words = std::fs::read_to_string(request_folder()?.join("notification")).ok()?;
    let mut words = words.split(phone_services::BETWEEN);
    let mut next = || string::hand_out(words.next().unwrap_or_default());
    let identifier = next();
    let content = runtime::send(runtime::class_named("UNMutableNotificationContent"), "alloc", &[]);
    let content = counted::autorelease(runtime::send(content, "init", &[]));
    for message in ["setTitle:", "setSubtitle:", "setBody:", "setCategoryIdentifier:"] {
        runtime::send(content, message, &[next()]);
    }
    let request = runtime::send(
        runtime::class_named("UNNotificationRequest"),
        "requestWithIdentifier:content:trigger:",
        &[identifier, content, 0],
    );
    let notification = runtime::alloc_instance(runtime::class_named("UNNotification"));
    property_set_object(notification, "request", request);
    let date = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    property_set_object(notification, "date", date);
    Some(counted::autorelease(notification))
}
