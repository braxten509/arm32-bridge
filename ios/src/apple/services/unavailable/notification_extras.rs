//! The last additions of `UserNotifications`: message contexts, category forms and localized strings.
//!
//! Used by `super::register`. Uses `shared::{described, object, counted}`, `core_data::string` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes written as tables, `register`, and its functions.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASSES: &[Described] = &[Described {
    name: "UNNotificationAttributedMessageContext",
    of_class: &[("contextWithSendMessageIntent:attributedContent:", Make(&[]))],
    ..BARE
}];

const EXTENSIONS: &[Described] = &[Described {
    name: "UNNotificationCategory",
    of_class: &[(
        "categoryWithIdentifier:actions:intentIdentifiers:hiddenPreviewsBodyPlaceholder:categorySummaryFormat:options:",
        Make(&[]),
    )],
    ..BARE
}];

/// Makes the class and adds the methods.
pub(super) fn register() {
    describe(CLASSES);
    extend(EXTENSIONS);
    let string_class = runtime::class_named("NSString");
    if string_class != 0 {
        class_methods(
            string_class,
            &[(
                "localizedUserNotificationStringForKey:arguments:",
                localized_notification_string as usize,
            )],
        );
    }
    let content = runtime::class_named("UNNotificationContent");
    if content != 0 {
        methods(
            content,
            &[(
                "contentByUpdatingWithProvider:error:",
                content_by_updating_provider as usize,
            )],
        );
    }
}

extern "C" fn localized_notification_string(_class: Class, _: Sel, key: Id, _arguments: Id) -> Id {
    if key != 0 {
        counted::autorelease(runtime::send(key, "copy", &[]))
    } else {
        string::hand_out("")
    }
}

extern "C" fn content_by_updating_provider(this: Id, _: Sel, _provider: Id, _error_out: usize) -> Id {
    counted::autorelease(runtime::send(this, "copy", &[]))
}
