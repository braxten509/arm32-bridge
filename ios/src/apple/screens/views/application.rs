//! `UIApplication` UI methods, touch-ignoring guard, and `UILocalNotification`.
//!
//! Used by `views::mod` (`register`, `register_notifications`, and `ignoring_touches` re-export)
//! and `screens::touch` (checking `ignoring_touches`).
//!
//! Uses `super::{helper_direction, screen, view, window}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::screens::controls`,
//! `crate::apple::services::app`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constants and touch-ignoring state, `ignoring_touches`, registration
//! helpers, `UIApplication` methods, and notification methods.

use std::sync::Mutex;
use std::time::Instant;

use super::helper_direction;
use super::screen::current_interface;
use super::window::{key_window, WINDOWS};
use crate::apple::core_data::run_loop::later::call_block_on_main_queue;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs::{
    ignore_bool, ignore_double, ignore_integer, ignore_object, return_false, return_false_for_object, return_nothing,
    return_true,
};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::doors::screens as doors;
use crate::loader::symbols::{leak, Registry};

/// `UIBackgroundRefreshStatusAvailable`.
const BACKGROUND_REFRESH_AVAILABLE: isize = 2;

const OBJECT_INSTANCE_SIZE: usize = 8;
const IGNORING_TIMEOUT_SECONDS: f64 = 3.0;

static IGNORING: Mutex<(usize, Option<Instant>)> = Mutex::new((0, None));

/// Reports whether new touches are currently ignored via `-beginIgnoringInteractionEvents`.
///
/// Automatically clears after 3 seconds if a game forgets to call `-endIgnoringInteractionEvents`.
pub fn ignoring_touches() -> bool {
    let mut ignoring = IGNORING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match ignoring.1 {
        Some(since) if ignoring.0 > 0 && since.elapsed().as_secs_f64() > IGNORING_TIMEOUT_SECONDS => {
            crate::log!(
                "touches were ignored for 3 s (beginIgnoringInteractionEvents without its end): taking them again"
            );
            *ignoring = (0, None);
            false
        }
        _ => ignoring.0 > 0,
    }
}

/// Defines `UILocalNotification` with stored notification properties.
pub(super) fn register_notifications() {
    let notification = define_class("UILocalNotification", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        notification,
        &[
            ("fireDate", notification_fire_date as usize),
            ("setFireDate:", notification_set_fire_date as usize),
            ("timeZone", notification_time_zone as usize),
            ("setTimeZone:", notification_set_time_zone as usize),
            ("alertBody", notification_alert_body as usize),
            ("setAlertBody:", notification_set_alert_body as usize),
            ("alertTitle", notification_alert_title as usize),
            ("setAlertTitle:", notification_set_alert_title as usize),
            ("alertAction", notification_alert_action as usize),
            ("setAlertAction:", notification_set_alert_action as usize),
            ("soundName", notification_sound_name as usize),
            ("setSoundName:", notification_set_sound_name as usize),
            ("userInfo", notification_user_info as usize),
            ("setUserInfo:", notification_set_user_info as usize),
            ("category", notification_category as usize),
            ("setCategory:", notification_set_category as usize),
            ("applicationIconBadgeNumber", notification_badge as usize),
            ("setApplicationIconBadgeNumber:", notification_set_badge as usize),
            ("repeatInterval", notification_repeat_interval as usize),
            ("setRepeatInterval:", notification_set_repeat_interval as usize),
            ("hasAction", notification_has_action as usize),
            ("setHasAction:", notification_set_has_action as usize),
        ],
    );
}

/// Registers `UIApplication` UI methods, and `UIBackgroundTaskInvalid`.
pub(super) fn register(registry: &mut Registry) {
    let application = runtime::class_named("UIApplication");
    methods(
        application,
        &[
            ("keyWindow", app_key_window as usize),
            ("windows", app_windows as usize),
            ("applicationState", app_state as usize),
            ("backgroundRefreshStatus", app_background_refresh as usize),
            ("setMinimumBackgroundFetchInterval:", ignore_double as usize),
            ("statusBarOrientation", app_status_bar_orientation as usize),
            (
                "statusBarOrientationAnimationDuration",
                app_status_bar_turn_seconds as usize,
            ),
            (
                "supportedInterfaceOrientationsForWindow:",
                app_supported_orientations as usize,
            ),
            ("statusBarFrame", app_status_bar_frame as usize),
            ("setStatusBarOrientation:", ignore_integer as usize),
            ("setStatusBarOrientation:animated:", ignore_integer_bool as usize),
            ("setStatusBarHidden:", ignore_bool as usize),
            ("setStatusBarHidden:animated:", ignore_bool_bool as usize),
            ("setStatusBarHidden:withAnimation:", ignore_bool_integer as usize),
            ("statusBarStyle", app_status_bar_style as usize),
            ("setStatusBarStyle:", app_set_status_bar_style as usize),
            (
                "setStatusBarStyle:animated:",
                app_set_status_bar_style_animated as usize,
            ),
            ("isStatusBarHidden", return_true as usize),
            ("isIdleTimerDisabled", app_idle_timer_disabled as usize),
            ("setIdleTimerDisabled:", app_set_idle_timer_disabled as usize),
            ("applicationIconBadgeNumber", app_badge as usize),
            ("setApplicationIconBadgeNumber:", app_set_badge as usize),
            ("setApplicationSupportsShakeToEdit:", ignore_bool as usize),
            ("isNetworkActivityIndicatorVisible", app_network_activity_shown as usize),
            (
                "setNetworkActivityIndicatorVisible:",
                app_set_network_activity_shown as usize,
            ),
            (
                "beginBackgroundTaskWithExpirationHandler:",
                app_begin_background_task as usize,
            ),
            ("endBackgroundTask:", app_end_background_task as usize),
            (
                "registerUserNotificationSettings:",
                controls::app_register_user_notification_settings as usize,
            ),
            (
                "currentUserNotificationSettings",
                controls::app_current_notification_settings as usize,
            ),
            ("unregisterForRemoteNotifications", return_nothing as usize),
            ("isRegisteredForRemoteNotifications", return_false as usize),
            ("enabledRemoteNotificationTypes", no_notification_types as usize),
            ("openURL:", app_open_url as usize),
            ("openURL:options:completionHandler:", app_open_url_with_options as usize),
            ("canOpenURL:", return_false_for_object as usize),
            ("scheduledLocalNotifications", app_scheduled_notifications as usize),
            ("cancelAllLocalNotifications", return_nothing as usize),
            ("cancelLocalNotification:", ignore_object as usize),
            ("scheduleLocalNotification:", ignore_object as usize),
            ("presentLocalNotificationNow:", ignore_object as usize),
            ("beginReceivingRemoteControlEvents", return_nothing as usize),
            ("endReceivingRemoteControlEvents", return_nothing as usize),
            ("beginIgnoringInteractionEvents", begin_ignoring_interaction as usize),
            ("endIgnoringInteractionEvents", end_ignoring_interaction as usize),
            ("isIgnoringInteractionEvents", is_ignoring_interaction as usize),
        ],
    );
    registry.data(
        "UIBackgroundTaskInvalid",
        leak(crate::apple::services::background_tasks::INVALID),
    );
    registry.data("UIApplicationBackgroundFetchIntervalMinimum", leak(0.0f64));
    registry.data("UIApplicationBackgroundFetchIntervalNever", leak(f64::MAX));
    registry.data(
        "UIApplicationOpenURLOptionUniversalLinksOnly",
        leak(string::make("UIApplicationOpenURLOptionUniversalLinksOnly")),
    );
}

pub(super) extern "C" fn begin_ignoring_interaction(_this: Id, _selector: Sel) {
    let mut ignoring = IGNORING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if ignoring.0 == 0 {
        ignoring.1 = Some(Instant::now());
    }
    ignoring.0 += 1;
}

pub(super) extern "C" fn end_ignoring_interaction(_this: Id, _selector: Sel) {
    let mut ignoring = IGNORING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    ignoring.0 = ignoring.0.saturating_sub(1);
}

define_property!(
    app_idle_timer_disabled,
    app_set_idle_timer_disabled,
    "idleTimerDisabled",
    bool,
    false
);
extern "C" fn app_badge(this: Id, _: Sel) -> isize {
    property_get(this, "badge").map_or(0, |count| count as isize)
}

/// A negative number leaves the badge as it was, as on an iPhone.
extern "C" fn app_set_badge(this: Id, _: Sel, count: isize) {
    if count >= 0 {
        property_set(this, "badge", count as u64);
    }
}

// There is no status bar on screen here, so its style and activity spinner are only remembered
// for the game to read back.
define_property!(
    app_status_bar_style,
    app_set_status_bar_style,
    "statusBarStyle",
    isize,
    0
);
define_property!(
    app_network_activity_shown,
    app_set_network_activity_shown,
    "networkActivityIndicatorVisible",
    bool,
    false
);

/// `-setStatusBarStyle:animated:`: as `setStatusBarStyle:` (no status bar to animate).
/// `UIRemoteNotificationTypeNone`: messages from a server never reach a game here.
extern "C" fn no_notification_types(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn app_set_status_bar_style_animated(this: Id, selector: Sel, style: isize, _animated: bool) {
    app_set_status_bar_style(this, selector, style);
}

extern "C" fn is_ignoring_interaction(_this: Id, _selector: Sel) -> bool {
    ignoring_touches()
}

extern "C" fn app_key_window(_this: Id, _selector: Sel) -> Id {
    key_window()
}

extern "C" fn app_windows(_this: Id, _selector: Sel) -> Id {
    collections::array_from(&WINDOWS.lock().unwrap().clone())
}

extern "C" fn app_state(_this: Id, _selector: Sel) -> isize {
    doors::app_state() as isize
}

/// Allowed, as on a phone whose owner left the setting alone; no refresh is ever started here.
extern "C" fn app_background_refresh(_this: Id, _selector: Sel) -> isize {
    BACKGROUND_REFRESH_AVAILABLE
}

extern "C" fn app_status_bar_orientation(_this: Id, _selector: Sel) -> isize {
    helper_direction::direction()
}

/// `-statusBarOrientationAnimationDuration`: seconds the status bar takes to make a quarter turn
/// (twice that for a half turn). Apple's UIKit returns this fixed value.
extern "C" fn app_status_bar_turn_seconds(_this: Id, _selector: Sel) -> f64 {
    0.3
}

/// Queries the app delegate for supported orientations, falling back to `Info.plist`.
extern "C" fn app_supported_orientations(this: Id, _selector: Sel, window: Id) -> usize {
    let delegate = runtime::send(this, "delegate", &[]);
    let ask = "application:supportedInterfaceOrientationsForWindow:";
    if delegate != 0 && runtime::responds(delegate, ask) {
        return runtime::send(delegate, ask, &[this, window]);
    }
    current_interface().mask
}

extern "C" fn app_status_bar_frame(_this: Id, _selector: Sel) -> Rect {
    Rect::default()
}

extern "C" fn app_begin_background_task(_this: Id, _selector: Sel, handler: usize) -> usize {
    crate::apple::services::background_tasks::begin(handler)
}

extern "C" fn app_end_background_task(_this: Id, _selector: Sel, task: usize) {
    crate::apple::services::background_tasks::end(task);
}

extern "C" fn app_open_url(_this: Id, _selector: Sel, url: Id) -> bool {
    crate::log!("game asked to open a link ({}), refused", string::describe(url));
    false
}

/// `-openURL:options:completionHandler:`: no link can be opened here, universal or not, so the
/// handler is told `NO` by the main queue, once the caller's own main queue work is done.
extern "C" fn app_open_url_with_options(this: Id, selector: Sel, url: Id, _options: Id, handler: usize) {
    app_open_url(this, selector, url);
    call_block_on_main_queue(handler, [0; 3]);
}

extern "C" fn app_scheduled_notifications(_this: Id, _selector: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn ignore_bool_bool(_this: Id, _selector: Sel, _first: u8, _second: u8) {}
extern "C" fn ignore_integer_bool(_this: Id, _selector: Sel, _value: isize, _flag: u8) {}
extern "C" fn ignore_bool_integer(_this: Id, _selector: Sel, _first: u8, _second: isize) {}

// A local notification only keeps what the game sets; scheduling one does
// nothing, so it never shows.
define_property!(notification_fire_date, notification_set_fire_date, "fireDate", id, 0);
define_property!(notification_time_zone, notification_set_time_zone, "timeZone", id, 0);
define_property!(notification_alert_body, notification_set_alert_body, "alertBody", id, 0);
define_property!(
    notification_alert_title,
    notification_set_alert_title,
    "alertTitle",
    id,
    0
);
define_property!(
    notification_alert_action,
    notification_set_alert_action,
    "alertAction",
    id,
    0
);
define_property!(notification_sound_name, notification_set_sound_name, "soundName", id, 0);
define_property!(notification_user_info, notification_set_user_info, "userInfo", id, 0);
define_property!(notification_category, notification_set_category, "category", id, 0);
define_property!(
    notification_badge,
    notification_set_badge,
    "applicationIconBadgeNumber",
    isize,
    0
);
define_property!(
    notification_repeat_interval,
    notification_set_repeat_interval,
    "repeatInterval",
    isize,
    0
);
define_property!(
    notification_has_action,
    notification_set_has_action,
    "hasAction",
    bool,
    true
);
