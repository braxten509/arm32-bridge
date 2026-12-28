//! UIKit's older local notifications (`UILocalNotification`) where the phone shows notifications.
//!
//! Used by `super::notification_phone`, which puts these in place of UIKit's answers for a device without
//! notifications. Uses `super::notification_coding` and `super::notification_store`.
//!
//! An app made for a system before iOS 8 needs no registering: its first notification asks the player.
//! A later one without permission keeps nothing, as on an iPhone.
//!
//! Main parts, in order: `register`, permission, scheduling and cancelling, and the badge.

use super::notification_coding::{from_local, to_local};
use super::notification_delivery::arrive;
use super::notification_phone::{self as phone, action_words, schedule};
use super::notification_store::{self as store, SERVICE};
use crate::apple::core_data::system_version::sdk_of_app;
use crate::apple::core_data::{collections, run_loop};
use crate::apple::screens::controls::tell;
use crate::apple::services::phone_services::permission;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_held};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIUserNotificationType`: badge, sound and alert.
const ALL_TYPES: usize = 7;
/// The `UIUserNotificationActionContext` with the most buttons.
const DEFAULT_CONTEXT: usize = 0;
/// `UNNotificationActionOptionForeground`.
const OPENS_GAME: usize = 1 << 2;
/// A time this close is now.
const NOW_SECONDS: f64 = 0.5;
/// The first SDK whose apps must register before they may notify.
const REGISTERING_SDK: u32 = 8;

pub(super) fn register() {
    methods(
        runtime::class_named("UIApplication"),
        &[
            ("scheduleLocalNotification:", schedule_one as usize),
            ("presentLocalNotificationNow:", present_now as usize),
            ("scheduledLocalNotifications", scheduled as usize),
            ("setScheduledLocalNotifications:", set_scheduled as usize),
            ("cancelLocalNotification:", cancel as usize),
            ("cancelAllLocalNotifications", cancel_all as usize),
            ("registerUserNotificationSettings:", register_settings as usize),
            ("currentUserNotificationSettings", current_settings as usize),
            ("applicationIconBadgeNumber", badge as usize),
            ("setApplicationIconBadgeNumber:", set_badge as usize),
        ],
    );
}

// ----- Permission -----

/// The settings of this type, with the game's categories.
fn settings(types: usize, categories: Id) -> Id {
    let class = runtime::class_named("UIUserNotificationSettings");
    let made = runtime::alloc_instance(class);
    property_set(made, "types", types as u64);
    property_set_held(made, "categories", categories);
    counted::autorelease(made)
}

fn tell_buttons(categories: Id) {
    let all = match categories {
        0 => return,
        set => collections::array_items(runtime::send(set, "allObjects", &[])),
    };
    let asked = |object: Id, message: &str| match runtime::responds(object, message) {
        true => runtime::send(object, message, &[]),
        false => 0,
    };
    let mut words = Vec::new();
    for category in all {
        let actions = match runtime::responds(category, "actionsForContext:") {
            true => runtime::send(category, "actionsForContext:", &[DEFAULT_CONTEXT]),
            false => 0,
        };
        let actions = if actions == 0 {
            Vec::new()
        } else {
            collections::array_items(actions)
        };
        let identifier = asked(category, "identifier");
        let [identifier, ..] = action_words(identifier, 0, 0, 0);
        words.extend([identifier, "0".into(), actions.len().to_string()]);
        for action in actions {
            // `UIUserNotificationActivationModeForeground` is 0.
            let background = asked(action, "activationMode") != 0;
            let options = if background { 0 } else { OPENS_GAME };
            let title = asked(action, "title");
            words.extend(action_words(asked(action, "identifier"), title, options, 0));
        }
    }
    phone::tell_categories(&words);
}

extern "C" fn register_settings(this: Id, _: Sel, asked: Id) {
    let types = asked_types(asked);
    let categories = match asked {
        0 => 0,
        asked => runtime::send(asked, "categories", &[]),
    };
    // `UIUserNotificationType` has badge, sound and alert where `UNAuthorizationOptions` has them.
    phone::keep_options(types as u64);
    tell_buttons(categories);
    counted::retain(categories);
    counted::retain(this);
    let answer = move |granted: bool| {
        store::tell_allowed();
        run_loop::later::later(move || {
            let delegate = runtime::send(this, "delegate", &[]);
            let answered = settings(if granted { types } else { 0 }, categories);
            tell(
                delegate,
                "application:didRegisterUserNotificationSettings:",
                &[this, answered],
            );
            counted::release(categories);
            counted::release(this);
        });
    };
    if types == 0 {
        return answer(false);
    }
    permission::request(SERVICE, phone::question(), answer);
}

fn asked_types(asked: Id) -> usize {
    match asked {
        0 => 0,
        asked => runtime::send(asked, "types", &[]) & ALL_TYPES,
    }
}

extern "C" fn current_settings(_this: Id, _: Sel) -> Id {
    let allowed = permission::state(SERVICE) == permission::State::Allowed;
    let types = store::with(|store| (store.options as usize & ALL_TYPES, false));
    settings(if allowed { types } else { 0 }, 0)
}

// ----- Scheduling and cancelling -----

extern "C" fn schedule_one(_this: Id, _: Sel, notification: Id) {
    if notification == 0 || !accepted() {
        return;
    }
    let kept = from_local(notification);
    let due = kept.fire <= store::now() + NOW_SECONDS;
    match store::repeat_of(&kept) {
        // Shown now, and again at each repeat.
        Some(again) if due => {
            schedule(again, false);
            run_loop::later::later(move || arrive(kept));
        }
        _ => schedule(kept, due),
    }
}

/// Whether a notification of the app is taken. An app made for a system with registering needs permission; an
/// older one never asks for it itself, so its first notification asks the player, as Android needs.
fn accepted() -> bool {
    if sdk_of_app().is_none_or(|major| major >= REGISTERING_SDK) {
        return phone::may_notify();
    }
    if permission::state(SERVICE) == permission::State::NotAsked {
        phone::keep_options(ALL_TYPES as u64);
        permission::request(SERVICE, phone::question(), |_| store::tell_allowed());
    }
    true
}

extern "C" fn present_now(_this: Id, _: Sel, notification: Id) {
    if notification == 0 || !accepted() {
        return;
    }
    let mut kept = from_local(notification);
    (kept.fire, kept.every, kept.calendar) = (store::now(), 0.0, String::new());
    run_loop::later::later(move || arrive(kept));
}

extern "C" fn scheduled(_this: Id, _: Sel) -> Id {
    store::catch_up();
    let pending = store::with(|store| (store.pending.clone(), false));
    let list: Vec<Id> = pending.iter().filter(|kept| kept.local).map(to_local).collect();
    collections::array_autoreleased(&list)
}

fn cancel_those(identifier: Option<&str>) {
    store::with(|store| {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut store.pending)
            .into_iter()
            .partition(|kept| kept.local && identifier.is_none_or(|identifier| kept.identifier == identifier));
        store.pending = kept;
        let identifiers: Vec<String> = gone.into_iter().map(|kept| kept.identifier).collect();
        store.cancel(&identifiers);
        ((), !identifiers.is_empty())
    });
}

extern "C" fn cancel(_this: Id, _: Sel, notification: Id) {
    if notification != 0 {
        cancel_those(Some(&from_local(notification).identifier));
    }
}

extern "C" fn cancel_all(_this: Id, _: Sel) {
    cancel_those(None);
}

extern "C" fn set_scheduled(this: Id, selector: Sel, notifications: Id) {
    cancel_those(None);
    let list = match notifications {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    for notification in list {
        schedule_one(this, selector, notification);
    }
}

// ----- The badge -----

extern "C" fn badge(_this: Id, _: Sel) -> isize {
    store::catch_up();
    store::with(|store| (store.badge as isize, false))
}

extern "C" fn set_badge(_this: Id, _: Sel, count: isize) {
    phone::set_badge(count as i64);
}
