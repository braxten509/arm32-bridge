//! What happens when a notification is due, tapped or answered: the game's delegates are told.
//!
//! Used by `super::notifications` (which listens for the app's news) and `super::notification_store`. Uses
//! `super::notification_coding` for the objects a delegate gets.
//!
//! While the game is in front, the app says which notification is due, and it is shown only as the delegate
//! answers. While the game is away, Android shows it by itself.
//!
//! Main parts, in order: the app's news, a due notification, a tapped one, and the next time of a repeat.

use super::notification_coding::{calendar_trigger, to_local, to_request};
use super::notification_store::{self as store, Kept, APPLE_EPOCH, SERVICE};
use crate::apple::core_data::{run_loop, string};
use crate::apple::screens::controls::tell;
use crate::apple::services::app;
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::answer_blocks::{answer_block, repeating_block};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

/// `UNNotificationPresentationOptions`.
const OPTION_BADGE: usize = 1 << 0;
const OPTION_SOUND: usize = 1 << 1;
const OPTION_ALERT: usize = 1 << 2;
const OPTION_LIST: usize = 1 << 3;
const OPTION_BANNER: usize = 1 << 4;
const DEFAULT_ACTION: &str = "com.apple.UNNotificationDefaultActionIdentifier";
const DISMISS_ACTION: &str = "com.apple.UNNotificationDismissActionIdentifier";
const WILL_PRESENT: &str = "userNotificationCenter:willPresentNotification:withCompletionHandler:";
const DID_RECEIVE: &str = "userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:";
const LOCAL_RECEIVED: &str = "application:didReceiveLocalNotification:";
const LOCAL_ACTION: &str = "application:handleActionWithIdentifier:forLocalNotification:completionHandler:";
/// `UIApplicationStateBackground`.
const BACKGROUND: usize = 2;
/// How far the app's clock may run ahead of ours.
const EARLY_SECONDS: f64 = 2.0;

/// Takes the app's news, on any thread, to the main one.
pub(super) fn heard(news: &News) {
    let word = |place: usize| news.words.get(place).cloned().unwrap_or_default();
    match news.event.as_str() {
        "due" => {
            let identifier = word(0);
            run_loop::later::later(move || due(&identifier));
        }
        "response" => {
            let (identifier, action, typed) = (word(0), word(1), word(2));
            run_loop::later::later(move || response(&identifier, &action, &typed));
        }
        _ => {}
    }
}

fn center() -> Id {
    let class = runtime::class_named("UNUserNotificationCenter");
    runtime::send(class, "currentNotificationCenter", &[])
}

fn application() -> Id {
    runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[])
}

/// The delegate of `owner` when it has the method `message`, else nothing.
fn delegate_for(owner: Id, message: &str) -> Id {
    match runtime::send(owner, "delegate", &[]) {
        delegate if delegate != 0 && runtime::responds(delegate, message) => delegate,
        _ => 0,
    }
}

/// The `UNNotification` of a kept one.
pub(super) fn notification(kept: &Kept) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UNNotification"));
    property_set_object(made, "request", to_request(kept));
    property_set_object(made, "date", extras::date(kept.fire - APPLE_EPOCH));
    counted::autorelease(made)
}

/// Takes the pending notification the app says is due.
fn due(identifier: &str) {
    let due = |kept: &Kept| kept.identifier == identifier && kept.fire <= store::now() + EARLY_SECONDS;
    store::take_fired(due, false).into_iter().for_each(arrive);
}

/// A notification whose time has come, taken out of the pending ones.
pub(super) fn arrive(mut kept: Kept) {
    if app::STATE.load(std::sync::atomic::Ordering::Acquire) == BACKGROUND {
        show(&kept, true, !kept.shown[3].is_empty(), true);
        store::settle(kept, true);
        return;
    }
    if kept.local {
        let app = application();
        let delegate = delegate_for(app, LOCAL_RECEIVED);
        let object = to_local(&kept);
        store::settle(kept, false);
        tell(delegate, LOCAL_RECEIVED, &[app, object]);
        return;
    }
    let delegate = delegate_for(center(), WILL_PRESENT);
    if delegate == 0 {
        // Without a delegate that says otherwise, nothing shows over the game in front.
        kept.shown[4].clear();
        store::settle(kept, false);
        return;
    }
    let object = notification(&kept);
    let block = answer_block(Box::new(move |arguments| {
        let options = arguments[0];
        let listed = options & (OPTION_ALERT | OPTION_LIST) != 0;
        if options & (OPTION_ALERT | OPTION_LIST | OPTION_BANNER) != 0 {
            let banner = options & (OPTION_ALERT | OPTION_BANNER) != 0;
            show(&kept, banner, options & OPTION_SOUND != 0, listed);
        }
        if options & OPTION_BADGE == 0 {
            kept.shown[4].clear();
        }
        store::settle(kept, listed);
    }));
    tell(delegate, WILL_PRESENT, &[center(), object, block]);
    block_release(block as *mut BlockHeader);
}

/// Has Android show a notification now: as a banner or only in the list, with or without sound.
pub(super) fn show(kept: &Kept, banner: bool, sound: bool, stays: bool) {
    let mut words = store::words(kept);
    words.extend([banner, sound, stays].map(|yes| if yes { "1" } else { "0" }.to_string()));
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    phone_services::ask(SERVICE, "show", &words);
}

/// The player tapped a notification, one of its buttons, or swiped it away.
fn response(identifier: &str, action: &str, typed: &str) {
    store::catch_up();
    let found = store::with(|store| {
        if let Some(place) = store.delivered.iter().position(|kept| kept.identifier == identifier) {
            return (Some(store.delivered.remove(place)), true);
        }
        let pending = store.pending.iter().find(|kept| kept.identifier == identifier);
        (pending.cloned(), false)
    });
    let Some(kept) = found else {
        crate::log!("a notification that is no longer kept was tapped");
        return;
    };
    let handler = || repeating_block(Box::new(|| {}));
    if kept.local {
        let app = application();
        let object = to_local(&kept);
        if action == DEFAULT_ACTION || action.is_empty() {
            tell(delegate_for(app, LOCAL_RECEIVED), LOCAL_RECEIVED, &[app, object]);
        } else if action != DISMISS_ACTION {
            let block = handler();
            let words = [app, string::hand_out(action), object, block];
            tell(delegate_for(app, LOCAL_ACTION), LOCAL_ACTION, &words);
            block_release(block as *mut BlockHeader);
        }
        return;
    }
    let delegate = delegate_for(center(), DID_RECEIVE);
    if delegate == 0 {
        return;
    }
    let class = match typed.is_empty() {
        true => "UNNotificationResponse",
        false => "UNTextInputNotificationResponse",
    };
    let answer = runtime::alloc_instance(runtime::class_named(class));
    let action = if action.is_empty() { DEFAULT_ACTION } else { action };
    property_set_object(answer, "notification", notification(&kept));
    property_set_object(answer, "actionIdentifier", string::hand_out(action));
    if !typed.is_empty() {
        property_set_object(answer, "userText", string::hand_out(typed));
    }
    let block = handler();
    tell(delegate, DID_RECEIVE, &[center(), counted::autorelease(answer), block]);
    block_release(block as *mut BlockHeader);
}

/// When a calendar repeat comes next, after now (seconds since 1970).
pub(super) fn next_match(kept: &Kept) -> Option<f64> {
    if kept.calendar.is_empty() {
        return None;
    }
    let trigger = calendar_trigger(&kept.calendar, &kept.zone, true);
    let date = runtime::send(trigger, "nextTriggerDate", &[]);
    (date != 0).then(|| extras::date_value(date) + APPLE_EPOCH)
}
