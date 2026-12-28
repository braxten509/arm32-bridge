//! `UNUserNotificationCenter` and `UNNotificationSettings` for a device without notifications.
//!
//! Used by `super::register`. Reports notification permission denied, and so, as an iPhone without permission,
//! takes no request: adding one and setting the badge answer `UNErrorDomain` 1 and both lists stay empty.
//! Categories are kept in memory, and every completion handler runs later on a global dispatch queue. Where the
//! phone app shows notifications, `super::notification_phone` puts its own answers in place of these.
//!
//! Uses `super::notification_items`, `super::super::extras`, `crate::apple::core_data::{
//! collections, string}`, `crate::apple::media::media`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: status constants and kept categories, `register`,
//! `UNNotificationSettings` getters, and `UNUserNotificationCenter` methods.

use std::sync::{Mutex, OnceLock};

use super::super::extras;
use super::notification_items::{self, retain_self_copy};
use crate::apple::core_data::collections;
use crate::apple::media::media;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, block_copy, block_release, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;
const NOTIFICATION_ERROR_DOMAIN: &str = "UNErrorDomain";
/// `UNErrorCodeNotificationsNotAllowed`.
const ERROR_NOTIFICATIONS_NOT_ALLOWED: isize = 1;
/// `UNAuthorizationOptionProvisional`.
const OPTION_PROVISIONAL: usize = 1 << 6;
/// `UNAuthorizationStatusDenied`.
const AUTHORIZATION_STATUS_DENIED: isize = 1;
/// `UNNotificationSettingDisabled`.
const SETTING_DISABLED: isize = 1;
/// `UNAlertStyleNone`.
const ALERT_STYLE_NONE: isize = 0;
/// `UNShowPreviewsSettingNever`.
const SHOW_PREVIEWS_NEVER: isize = 2;

static CATEGORIES: Mutex<Id> = Mutex::new(0);

/// Registers all UserNotifications model, settings, and center classes.
pub(super) fn register() {
    notification_items::register();
    register_settings();
    register_center();
    if super::notification_store::on_phone() {
        super::notification_phone::register();
    }
}

fn register_settings() {
    let settings = define_class("UNNotificationSettings", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        settings,
        &[
            ("authorizationStatus", settings_denied as usize),
            ("soundSetting", settings_disabled as usize),
            ("badgeSetting", settings_disabled as usize),
            ("alertSetting", settings_disabled as usize),
            ("notificationCenterSetting", settings_disabled as usize),
            ("lockScreenSetting", settings_disabled as usize),
            ("carPlaySetting", settings_disabled as usize),
            ("criticalAlertSetting", settings_disabled as usize),
            ("announcementSetting", settings_disabled as usize),
            ("timeSensitiveSetting", settings_disabled as usize),
            ("scheduledDeliverySetting", settings_disabled as usize),
            ("directMessagesSetting", settings_disabled as usize),
            ("alertStyle", settings_alert_style as usize),
            ("showPreviewsSetting", settings_show_previews as usize),
            ("providesAppNotificationSettings", stubs::return_false as usize),
            ("copyWithZone:", retain_self_copy as usize),
        ],
    );
}

fn register_center() {
    let center = define_class("UNUserNotificationCenter", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(center, &[("currentNotificationCenter", center_current as usize)]);
    methods(
        center,
        &[
            ("delegate", center_delegate as usize),
            ("setDelegate:", center_set_delegate as usize),
            ("supportsContentExtensions", stubs::return_true as usize),
            (
                "requestAuthorizationWithOptions:completionHandler:",
                center_request_authorization as usize,
            ),
            (
                "getNotificationSettingsWithCompletionHandler:",
                center_get_settings as usize,
            ),
            (
                "addNotificationRequest:withCompletionHandler:",
                center_add_request as usize,
            ),
            (
                "getPendingNotificationRequestsWithCompletionHandler:",
                center_get_list as usize,
            ),
            (
                "removePendingNotificationRequestsWithIdentifiers:",
                stubs::ignore_object as usize,
            ),
            ("removeAllPendingNotificationRequests", stubs::return_nothing as usize),
            (
                "getDeliveredNotificationsWithCompletionHandler:",
                center_get_list as usize,
            ),
            (
                "removeDeliveredNotificationsWithIdentifiers:",
                stubs::ignore_object as usize,
            ),
            ("removeAllDeliveredNotifications", stubs::return_nothing as usize),
            ("setNotificationCategories:", center_set_categories as usize),
            (
                "getNotificationCategoriesWithCompletionHandler:",
                center_get_categories as usize,
            ),
            ("setBadgeCount:withCompletionHandler:", center_set_badge_count as usize),
        ],
    );
}

define_property!(center_delegate, center_set_delegate, "delegate", assign, 0);

extern "C" fn settings_denied(_this: Id, _: Sel) -> isize {
    AUTHORIZATION_STATUS_DENIED
}

extern "C" fn settings_disabled(_this: Id, _: Sel) -> isize {
    SETTING_DISABLED
}

extern "C" fn settings_alert_style(_this: Id, _: Sel) -> isize {
    ALERT_STYLE_NONE
}

extern "C" fn settings_show_previews(_this: Id, _: Sel) -> isize {
    SHOW_PREVIEWS_NEVER
}

extern "C" fn center_current(_: Class, _: Sel) -> Id {
    static CENTER: OnceLock<Id> = OnceLock::new();
    *CENTER.get_or_init(|| runtime::alloc_instance(runtime::class_named("UNUserNotificationCenter")))
}

fn dispatch_global_one_object(handler: usize, argument: Id, release_argument: bool) {
    if handler == 0 {
        if release_argument && argument != 0 {
            counted::release(argument);
        }
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    let payload = Box::into_raw(Box::new((copied, argument, release_argument))) as usize;
    let work = media::make_callback(payload, |raw| {
        let (block, value, should_release) = *unsafe { Box::from_raw(raw as *mut (usize, Id, bool)) };
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, value);
        if should_release && value != 0 {
            counted::release(value);
        }
        block_release(block as *mut BlockHeader);
    });
    mach::dispatch_async(mach::dispatch_get_global_queue(0, 0), work);
}

/// `-requestAuthorizationWithOptions:completionHandler:` where nothing can notify: not granted. Asked for the
/// quiet, provisional permission, Apple also says why.
extern "C" fn center_request_authorization(_this: Id, _: Sel, options: usize, completion: usize) {
    let error = if options & OPTION_PROVISIONAL != 0 {
        not_allowed()
    } else {
        0
    };
    let made = if error == 0 { Vec::new() } else { vec![error] };
    done_blocks::tell_words(completion, [0, error, 0], made);
}

extern "C" fn center_get_settings(_this: Id, _: Sel, completion: usize) {
    let settings = runtime::alloc_instance(runtime::class_named("UNNotificationSettings"));
    dispatch_global_one_object(completion, settings, true);
}

/// The error of a center the player has not allowed, with Apple's own words for it.
pub(super) fn not_allowed() -> Id {
    let error = extras::error_with_debug_description(NOTIFICATION_ERROR_DOMAIN, ERROR_NOTIFICATIONS_NOT_ALLOWED, None);
    counted::retain(error)
}

extern "C" fn center_add_request(_this: Id, _: Sel, _request: Id, completion: usize) {
    dispatch_global_one_object(completion, not_allowed(), true);
}

/// The pending list and the delivered one: nothing is ever taken, so both are empty.
extern "C" fn center_get_list(_this: Id, _: Sel, completion: usize) {
    let empty = collections::array_from(&[]);
    dispatch_global_one_object(completion, empty, true);
}

pub(super) extern "C" fn center_set_categories(_this: Id, _: Sel, categories: Id) {
    let copy = if categories == 0 {
        0
    } else {
        runtime::send(categories, "copy", &[])
    };
    let previous = {
        let mut stored = CATEGORIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut *stored, copy)
    };
    if previous != 0 {
        counted::release(previous);
    }
}

/// The categories the app set. As on an iPhone none come back while it may not notify.
extern "C" fn center_get_categories(_this: Id, _: Sel, completion: usize) {
    let allowed = super::notification_store::on_phone() && super::notification_phone::may_notify();
    let kept = if !allowed {
        0
    } else {
        let categories = CATEGORIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *categories != 0 {
            counted::retain(*categories)
        } else {
            0
        }
    };
    let value = if kept != 0 {
        kept
    } else {
        let empty = runtime::send(runtime::class_named("NSSet"), "set", &[]);
        counted::retain(empty)
    };
    dispatch_global_one_object(completion, value, value != 0);
}

extern "C" fn center_set_badge_count(_this: Id, _: Sel, _count: isize, completion: usize) {
    dispatch_global_one_object(completion, not_allowed(), true);
}
