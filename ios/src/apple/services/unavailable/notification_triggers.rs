//! UserNotifications trigger subclasses: `UNPushNotificationTrigger` and `UNLocationNotificationTrigger`.
//!
//! Used by `super::notification_items::register`. Uses `super::notification_items::retain_self_copy`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{counted, object, properties, stubs}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, push trigger coding, and location trigger factory/properties.

use super::notification_items::retain_self_copy;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

/// Registers `UNPushNotificationTrigger` and `UNLocationNotificationTrigger`.
pub(super) fn register() {
    let push = define_class(
        "UNPushNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(push, &[("supportsSecureCoding", stubs::return_true as usize)]);
    methods(
        push,
        &[
            ("copyWithZone:", retain_self_copy as usize),
            ("encodeWithCoder:", trigger_encode as usize),
            ("initWithCoder:", trigger_decode as usize),
        ],
    );

    let location = define_class(
        "UNLocationNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        location,
        &[
            ("supportsSecureCoding", stubs::return_true as usize),
            ("triggerWithRegion:repeats:", location_trigger_create as usize),
        ],
    );
    methods(
        location,
        &[
            ("region", location_trigger_region as usize),
            ("copyWithZone:", retain_self_copy as usize),
            ("encodeWithCoder:", location_trigger_encode as usize),
            ("initWithCoder:", location_trigger_decode as usize),
        ],
    );
}

extern "C" fn trigger_encode(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let repeats = property_get(this, "repeats").unwrap_or(0) != 0;
    runtime::send(
        coder,
        "encodeBool:forKey:",
        &[usize::from(repeats), string::hand_out("repeats")],
    );
}

extern "C" fn trigger_decode(this: Id, _: Sel, coder: Id) -> Id {
    if coder != 0 {
        let repeats = runtime::send(coder, "decodeBoolForKey:", &[string::hand_out("repeats")]) & 0xFF != 0;
        property_set(this, "repeats", u64::from(repeats));
    }
    this
}

extern "C" fn location_trigger_create(class: Class, _: Sel, region: Id, repeats: u8) -> Id {
    if region == 0 {
        return 0;
    }
    let trigger = runtime::alloc_instance(class);
    let copied = runtime::send(region, "copy", &[]);
    let stored = if copied != 0 { copied } else { counted::retain(region) };
    property_set_object(trigger, "region", stored);
    counted::release(stored);
    property_set(trigger, "repeats", u64::from(repeats != 0));
    counted::autorelease(trigger)
}

extern "C" fn location_trigger_region(this: Id, _: Sel) -> Id {
    property_get(this, "region").unwrap_or(0) as Id
}

extern "C" fn location_trigger_encode(this: Id, selector: Sel, coder: Id) {
    trigger_encode(this, selector, coder);
    if coder == 0 {
        return;
    }
    let region = location_trigger_region(this, 0);
    if region != 0 {
        runtime::send(coder, "encodeObject:forKey:", &[region, string::hand_out("region")]);
    }
}

extern "C" fn location_trigger_decode(this: Id, selector: Sel, coder: Id) -> Id {
    trigger_decode(this, selector, coder);
    if coder != 0 {
        let region = runtime::send(
            coder,
            "decodeObjectOfClass:forKey:",
            &[runtime::class_named("CLRegion"), string::hand_out("region")],
        );
        if region != 0 {
            property_set_object(this, "region", region);
        }
    }
    this
}
