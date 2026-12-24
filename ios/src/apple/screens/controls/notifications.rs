//! `UIUserNotificationSettings` and `UIApplication` user-notification registration handlers.
//!
//! Used by `super::register` to define `UIUserNotificationSettings` and by `screens::views`
//! (`app_register_user_notification_settings`, `app_current_notification_settings`) on
//! `UIApplication`.
//!
//! Uses `super::helpers`, `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: public `UIApplication` notification handlers, `register`, and
//! `UIUserNotificationSettings` Objective-C class/instance methods.

use super::helpers::{get_id, later, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Handles `-[UIApplication registerUserNotificationSettings:]` by replying with none allowed.
pub extern "C" fn app_register_user_notification_settings(this: Id, _: Sel, settings: Id) {
    crate::log!(
        "notification permission asked for (types {}); answering 'none allowed'",
        if settings != 0 { settings_types(settings, 0) } else { 0 }
    );
    later(move || {
        let delegate = runtime::send(this, "delegate", &[]);
        tell(
            delegate,
            "application:didRegisterUserNotificationSettings:",
            &[this, no_notification_settings()],
        );
    });
}

/// Handles `-[UIApplication currentUserNotificationSettings]` by returning empty settings.
pub extern "C" fn app_current_notification_settings(_this: Id, _: Sel) -> Id {
    no_notification_settings()
}

/// Registers the `UIUserNotificationSettings` class and its constructor and property getters.
pub(super) fn register() {
    let settings = define_class("UIUserNotificationSettings", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        settings,
        &[("settingsForTypes:categories:", settings_for_types as usize)],
    );
    methods(
        settings,
        &[
            ("types", settings_types as usize),
            ("categories", settings_categories as usize),
        ],
    );
}

extern "C" fn settings_for_types(class: Class, _: Sel, types: usize, categories: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set(object, "types", types as u64);
    property_set_held(object, "categories", categories);
    object
}

extern "C" fn settings_types(this: Id, _: Sel) -> usize {
    property_get(this, "types").unwrap_or(0) as usize
}

extern "C" fn settings_categories(this: Id, _: Sel) -> Id {
    get_id(this, "categories")
}

fn no_notification_settings() -> Id {
    settings_for_types(runtime::class_named("UIUserNotificationSettings"), 0, 0, 0)
}
