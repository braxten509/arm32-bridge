//! Answers an iPhone always gives later: how asking for a push address went.
//!
//! A game may wait for them before it goes on. Used by `super::register`. Uses
//! `crate::apple::screens::controls::later`, `crate::apple::services::extras` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` and push messages.

use crate::apple::screens::controls::{later, tell};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// What a device without a push address says (`NSCocoaErrorDomain`).
const NO_PUSH_ADDRESS: isize = 3010;

pub(super) fn register() {
    methods(
        runtime::class_named("UIApplication"),
        &[
            ("registerForRemoteNotifications", register_for_push as usize),
            ("registerForRemoteNotificationTypes:", register_for_push_kinds as usize),
        ],
    );
}

// ----- Push messages: this device has no address for them -----

extern "C" fn register_for_push(this: Id, _: Sel) {
    later(move || {
        let delegate = runtime::send(this, "delegate", &[]);
        let reason = "remote notifications are not supported here";
        let error = counted::autorelease(extras::error("NSCocoaErrorDomain", NO_PUSH_ADDRESS, reason));
        let message = "application:didFailToRegisterForRemoteNotificationsWithError:";
        tell(delegate, message, &[this, error]);
    });
}

extern "C" fn register_for_push_kinds(this: Id, selector: Sel, _kinds: usize) {
    register_for_push(this, selector)
}
