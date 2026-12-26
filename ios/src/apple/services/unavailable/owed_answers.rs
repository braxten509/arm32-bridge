//! Answers an iPhone always gives later: how asking for a push address and starting Bluetooth went.
//!
//! A game may wait for them before it goes on. Used by `super::register`. Uses
//! `crate::apple::screens::controls::later`, `crate::apple::services::extras`,
//! `super::super::game_controller` for the queue a game asks for, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, push messages, and Bluetooth.

use crate::apple::screens::controls::{later, tell};
use crate::apple::services::{extras, game_controller};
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
    for class in ["CBCentralManager", "CBPeripheralManager"] {
        methods(
            runtime::class_named(class),
            &[
                ("initWithDelegate:queue:", start_bluetooth as usize),
                ("initWithDelegate:queue:options:", start_bluetooth_with as usize),
            ],
        );
    }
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

// ----- Bluetooth: there is none, and the manager says so once -----

extern "C" fn start_bluetooth(this: Id, _: Sel, delegate: Id, queue: Id) -> Id {
    runtime::send(this, "setDelegate:", &[delegate]);
    counted::retain(this);
    game_controller::dispatch_on_queue(
        queue,
        Box::new(move || {
            // As the game may have set another one meanwhile.
            let delegate = runtime::send(this, "delegate", &[]);
            tell(delegate, "centralManagerDidUpdateState:", &[this]);
            tell(delegate, "peripheralManagerDidUpdateState:", &[this]);
            counted::release(this);
        }),
    );
    this
}

extern "C" fn start_bluetooth_with(this: Id, selector: Sel, delegate: Id, queue: Id, _options: Id) -> Id {
    start_bluetooth(this, selector, delegate, queue)
}
