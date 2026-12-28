//! `UNUserNotificationCenter` where the phone shows notifications: permission, settings, lists and badge.
//!
//! Used by `super::notifications`, which puts these in place of its answers for a device without
//! notifications. Uses `super::notification_store` (what is kept), `super::notification_coding` (objects) and
//! `super::notification_delivery` (due and tapped ones), and `super::notification_local` for the old calls.
//!
//! Permission is the player's answer for this game, asked through `phone_services::permission`. A game that
//! asks for provisional permission gets it without a question and its notifications arrive quietly.
//!
//! Main parts, in order: `register`, permission and settings, adding, listing and removing, categories and
//! the badge.

use super::notification_coding::{from_request, to_request};
use super::notification_delivery::{arrive, heard, notification};
use super::notification_store::{self as store, Kept, SERVICE};
use super::notifications::not_allowed;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UNAuthorizationOptions`.
const OPTION_BADGE: u64 = 1 << 0;
const OPTION_SOUND: u64 = 1 << 1;
const OPTION_ALERT: u64 = 1 << 2;
const OPTION_PROVISIONAL: u64 = 1 << 6;
/// `UNAuthorizationStatus`.
const NOT_DETERMINED: u64 = 0;
const DENIED: u64 = 1;
const AUTHORIZED: u64 = 2;
const PROVISIONAL: u64 = 3;
/// `UNNotificationSetting`.
const NOT_SUPPORTED: u64 = 0;
const DISABLED: u64 = 1;
const ENABLED: u64 = 2;
/// `UNAlertStyleBanner`.
const BANNER: u64 = 1;
/// `UNShowPreviewsSettingWhenAuthenticated`, an iPhone's usual one.
const PREVIEWS_UNLOCKED: u64 = 1;
/// What an iPhone answers for the previews before the player was asked.
const PREVIEWS_BEFORE_ASKING: u64 = 0;

/// Puts the phone's answers in place, starts hearing the app and gives it the game's notifications.
pub(super) fn register() {
    methods(
        runtime::class_named("UNUserNotificationCenter"),
        &[
            (
                "requestAuthorizationWithOptions:completionHandler:",
                request_authorization as usize,
            ),
            ("getNotificationSettingsWithCompletionHandler:", get_settings as usize),
            ("addNotificationRequest:withCompletionHandler:", add_request as usize),
            (
                "getPendingNotificationRequestsWithCompletionHandler:",
                get_pending as usize,
            ),
            (
                "removePendingNotificationRequestsWithIdentifiers:",
                remove_pending as usize,
            ),
            ("removeAllPendingNotificationRequests", remove_all_pending as usize),
            (
                "getDeliveredNotificationsWithCompletionHandler:",
                get_delivered as usize,
            ),
            (
                "removeDeliveredNotificationsWithIdentifiers:",
                remove_delivered as usize,
            ),
            ("removeAllDeliveredNotifications", remove_all_delivered as usize),
            ("setNotificationCategories:", set_categories as usize),
            ("setBadgeCount:withCompletionHandler:", set_badge_count as usize),
        ],
    );
    methods(
        runtime::class_named("UNNotificationSettings"),
        &[
            ("authorizationStatus", status as usize),
            ("soundSetting", sound_setting as usize),
            ("badgeSetting", badge_setting as usize),
            ("alertSetting", alert_setting as usize),
            ("notificationCenterSetting", center_setting as usize),
            ("lockScreenSetting", lock_screen_setting as usize),
            ("carPlaySetting", not_supported as usize),
            ("criticalAlertSetting", not_supported as usize),
            ("announcementSetting", not_supported as usize),
            ("timeSensitiveSetting", not_supported as usize),
            ("scheduledDeliverySetting", scheduled_setting as usize),
            ("directMessagesSetting", not_supported as usize),
            ("alertStyle", alert_style as usize),
            ("showPreviewsSetting", show_previews as usize),
        ],
    );
    super::notification_local::register();
    store::tell_all();
    phone_services::listen(SERVICE, heard);
}

// ----- Permission and settings -----

pub(super) fn question() -> permission::Question {
    permission::Question {
        title: format!("“{}” Would Like to Send You Notifications", permission::game_name()),
        message: "Notifications may include alerts, sounds, and icon badges. These can be configured in Settings."
            .into(),
    }
}

/// The game's `UNAuthorizationStatus`.
fn authorization() -> u64 {
    let provisional = store::with(|store| (store.provisional, false));
    match permission::state(SERVICE) {
        permission::State::Allowed => AUTHORIZED,
        permission::State::NotAsked if provisional => PROVISIONAL,
        permission::State::NotAsked => NOT_DETERMINED,
        _ => DENIED,
    }
}

/// Keeps what the game asked to do with its notifications.
pub(super) fn keep_options(options: u64) {
    store::with(|store| {
        store.options = options;
        ((), true)
    });
}

extern "C" fn request_authorization(_this: Id, _: Sel, options: u64, completion: usize) {
    keep_options(options);
    let done = DoneBlock::new(completion, &[]);
    let answer = move |granted: bool| {
        store::tell_allowed();
        if let Some(done) = done {
            done_blocks::run(0, move || done.give(&[usize::from(granted), 0]));
        }
    };
    if options & OPTION_PROVISIONAL != 0 && permission::state(SERVICE) == permission::State::NotAsked {
        store::with(|store| {
            store.provisional = true;
            ((), true)
        });
        return answer(true);
    }
    permission::request(SERVICE, question(), answer);
}

extern "C" fn get_settings(_this: Id, _: Sel, completion: usize) {
    let status = authorization();
    let options = store::with(|store| (store.options, false));
    let settings = runtime::alloc_instance(runtime::class_named("UNNotificationSettings"));
    property_set(settings, "status", status);
    property_set(settings, "options", options);
    done_blocks::tell(completion, &[settings]);
    counted::release(settings);
}

fn read(settings: Id) -> (u64, u64) {
    let status = property_get(settings, "status").unwrap_or(DENIED);
    (status, property_get(settings, "options").unwrap_or(0))
}

/// Sound, badge and alert: on when allowed and asked for, else off or never asked for.
fn asked_for(settings: Id, option: u64) -> u64 {
    match read(settings) {
        (NOT_DETERMINED, _) => NOT_SUPPORTED,
        (DENIED, _) => DISABLED,
        (_, options) if options & option == 0 => NOT_SUPPORTED,
        (PROVISIONAL, _) if option != OPTION_BADGE => DISABLED,
        _ => ENABLED,
    }
}

extern "C" fn status(this: Id, _: Sel) -> u64 {
    read(this).0
}

extern "C" fn sound_setting(this: Id, _: Sel) -> u64 {
    asked_for(this, OPTION_SOUND)
}

extern "C" fn badge_setting(this: Id, _: Sel) -> u64 {
    asked_for(this, OPTION_BADGE)
}

extern "C" fn alert_setting(this: Id, _: Sel) -> u64 {
    asked_for(this, OPTION_ALERT)
}

extern "C" fn center_setting(this: Id, _: Sel) -> u64 {
    match read(this).0 {
        NOT_DETERMINED => NOT_SUPPORTED,
        DENIED => DISABLED,
        _ => ENABLED,
    }
}

extern "C" fn lock_screen_setting(this: Id, selector: Sel) -> u64 {
    match read(this).0 {
        PROVISIONAL => DISABLED,
        _ => center_setting(this, selector),
    }
}

extern "C" fn scheduled_setting(this: Id, _: Sel) -> u64 {
    match read(this).0 {
        NOT_DETERMINED => NOT_SUPPORTED,
        _ => DISABLED,
    }
}

extern "C" fn not_supported(_this: Id, _: Sel) -> u64 {
    NOT_SUPPORTED
}

extern "C" fn alert_style(this: Id, _: Sel) -> u64 {
    match read(this) {
        (AUTHORIZED, options) if options & OPTION_ALERT != 0 => BANNER,
        _ => 0,
    }
}

extern "C" fn show_previews(this: Id, _: Sel) -> u64 {
    match read(this).0 {
        NOT_DETERMINED => PREVIEWS_BEFORE_ASKING,
        _ => PREVIEWS_UNLOCKED,
    }
}

// ----- Adding -----

/// Whether the player or a provisional permission lets the game notify.
pub(super) fn may_notify() -> bool {
    matches!(authorization(), AUTHORIZED | PROVISIONAL)
}

/// Tells an `NSError` handler how it went.
fn finish(completion: usize, error: Id) {
    done_blocks::tell_words(
        completion,
        [error, 0, 0],
        if error == 0 { Vec::new() } else { vec![error] },
    );
}

/// Keeps a notification, in place of any of the same name, and has the app wait for its time; one without a
/// trigger arrives at once.
pub(super) fn schedule(kept: Kept, at_once: bool) {
    let arriving = store::with(|store| {
        store.pending.retain(|other| other.identifier != kept.identifier);
        if at_once || !kept.fire.is_finite() {
            // The app may still wait for the time of the one replaced.
            store.cancel(std::slice::from_ref(&kept.identifier));
        }
        let arriving = if at_once {
            Some(kept)
        } else {
            if kept.fire.is_finite() {
                store.schedule(&kept);
            }
            store.pending.push(kept);
            None
        };
        (arriving, true)
    });
    if let Some(kept) = arriving {
        run_loop::later::later(move || arrive(kept));
    }
}

extern "C" fn add_request(_this: Id, _: Sel, request: Id, completion: usize) {
    if request == 0 || !may_notify() {
        return finish(completion, not_allowed());
    }
    let kept = from_request(request);
    let triggered = runtime::send(request, "trigger", &[]) != 0;
    let calendar = runtime::class_named("UNCalendarNotificationTrigger");
    let past =
        !kept.fire.is_finite() && triggered && runtime::is_kind_of(runtime::send(request, "trigger", &[]), calendar);
    // A calendar time that never comes is not kept.
    if past {
        remove(&[kept.identifier]);
    } else {
        schedule(kept, !triggered);
    }
    finish(completion, 0);
}

// ----- Listing and removing -----

extern "C" fn get_pending(_this: Id, _: Sel, completion: usize) {
    store::catch_up();
    let pending = store::with(|store| (store.pending.clone(), false));
    let requests: Vec<Id> = pending.iter().filter(|kept| !kept.local).map(to_request).collect();
    done_blocks::tell(completion, &[collections::array_autoreleased(&requests)]);
}

/// Forgets these pending notifications and takes their times from Android.
fn remove(identifiers: &[String]) {
    store::with(|store| {
        store.pending.retain(|kept| !identifiers.contains(&kept.identifier));
        store.cancel(identifiers);
        ((), true)
    });
}

fn texts(list: Id) -> Vec<String> {
    match list {
        0 => Vec::new(),
        list => collections::array_items(list)
            .into_iter()
            .filter(|&item| item != 0 && string::is_string(item))
            .map(string::get)
            .collect(),
    }
}

extern "C" fn remove_pending(_this: Id, _: Sel, identifiers: Id) {
    remove(&texts(identifiers));
}

extern "C" fn remove_all_pending(_this: Id, _: Sel) {
    store::with(|store| {
        let (gone, kept): (Vec<Kept>, Vec<Kept>) = std::mem::take(&mut store.pending)
            .into_iter()
            .partition(|kept| !kept.local);
        store.pending = kept;
        store.cancel(&gone.into_iter().map(|kept| kept.identifier).collect::<Vec<_>>());
        ((), true)
    });
}

extern "C" fn get_delivered(_this: Id, _: Sel, completion: usize) {
    store::catch_up();
    // Those still in Android's list; the player may have cleared some.
    let showing = phone_services::ask_now(SERVICE, "showing", &[]).unwrap_or_default();
    let showing: Vec<&str> = showing.split(phone_services::BETWEEN).collect();
    let delivered = store::with(|store| (store.delivered.clone(), false));
    let list: Vec<Id> = delivered
        .iter()
        .filter(|kept| !kept.local && showing.contains(&kept.identifier.as_str()))
        .map(notification)
        .collect();
    done_blocks::tell(completion, &[collections::array_autoreleased(&list)]);
}

/// Forgets these delivered notifications, or all of them for none named, and takes them off the phone.
fn remove_shown(named: Option<Vec<String>>) {
    store::catch_up();
    store::with(|store| {
        let identifiers = match named {
            Some(identifiers) => identifiers,
            None => store.delivered.iter().map(|kept| kept.identifier.clone()).collect(),
        };
        store.delivered.retain(|kept| !identifiers.contains(&kept.identifier));
        store.remove_shown(&identifiers);
        ((), true)
    });
}

extern "C" fn remove_delivered(_this: Id, _: Sel, identifiers: Id) {
    remove_shown(Some(texts(identifiers)));
}

extern "C" fn remove_all_delivered(_this: Id, _: Sel) {
    remove_shown(None);
}

// ----- Categories and the badge -----

/// The words of one button: identifier, title, `UNNotificationActionOptions`, and its typing button if any.
pub(super) fn action_words(identifier: Id, title: Id, options: usize, typing: Id) -> [String; 4] {
    let text = |object: Id| match object {
        0 => String::new(),
        object => string::get(object),
    };
    [text(identifier), text(title), options.to_string(), text(typing)]
}

/// Gives the app the buttons of each category, which it needs when it shows one.
pub(super) fn tell_categories(words: &[String]) {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    phone_services::ask(SERVICE, "categories", &words);
}

extern "C" fn set_categories(this: Id, selector: Sel, categories: Id) {
    super::notifications::center_set_categories(this, selector, categories);
    let mut words = Vec::new();
    let all = match categories {
        0 => Vec::new(),
        set => collections::array_items(runtime::send(set, "allObjects", &[])),
    };
    for category in all {
        let actions = match runtime::send(category, "actions", &[]) {
            0 => Vec::new(),
            list => collections::array_items(list),
        };
        let identifier = runtime::send(category, "identifier", &[]);
        let options = runtime::send(category, "options", &[]);
        words.extend([
            if identifier == 0 {
                String::new()
            } else {
                string::get(identifier)
            },
            options.to_string(),
            actions.len().to_string(),
        ]);
        for action in actions {
            let typing = match runtime::responds(action, "textInputButtonTitle") {
                true => runtime::send(action, "textInputButtonTitle", &[]),
                false => 0,
            };
            words.extend(action_words(
                runtime::send(action, "identifier", &[]),
                runtime::send(action, "title", &[]),
                runtime::send(action, "options", &[]),
                typing,
            ));
        }
    }
    tell_categories(&words);
}

pub(super) fn set_badge(count: i64) {
    // A negative number leaves the badge as it was, as on an iPhone.
    if count < 0 {
        return;
    }
    store::with(|store| {
        store.badge = count;
        ((), true)
    });
}

extern "C" fn set_badge_count(_this: Id, _: Sel, count: isize, completion: usize) {
    if !may_notify() {
        return finish(completion, not_allowed());
    }
    set_badge(count as i64);
    finish(completion, 0);
}
