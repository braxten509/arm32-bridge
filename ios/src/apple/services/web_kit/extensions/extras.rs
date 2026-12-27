//! The smaller extension classes: action, commands, data records, message ports, new tabs and windows.
//!
//! Used by `super` for registration and by the context's action and command calls. Uses
//! `crate::apple::shared::described`.
//!
//! Main parts, in order: the table, `register`, a context's action and commands, and message ports.

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::shared::described::Answer::{Nothing, Whole};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

use super::extension::icon_from;
use super::part;

const CLASSES: &[Described] = &[
    Described {
        name: "WKWebExtensionAction",
        properties: &[
            ("webExtensionContext", Weak),
            ("associatedTab", Weak),
            ("label", Copied),
            ("badgeText", Copied),
            ("hasUnreadBadgeText", Flag(false)),
            ("inspectionName", Copied),
            ("enabled", Flag(true)),
            ("menuItems", Strong),
        ],
        of_object: &[
            // No popup page can be shown without the extension running.
            ("presentsPopup", Whole(0)),
            ("popupPopover", Nothing),
            ("popupViewController", Nothing),
            ("popupWebView", Nothing),
            ("closePopup", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "WKWebExtensionCommand",
        properties: &[
            ("webExtensionContext", Weak),
            ("identifier", Copied),
            ("title", Copied),
            ("activationKey", Copied),
            ("modifierFlags", Number(0)),
        ],
        of_object: &[("menuItem", Nothing), ("keyCommand", Nothing)],
        ..BARE
    },
    Described {
        name: "WKWebExtensionDataRecord",
        properties: &[("displayName", Copied), ("uniqueIdentifier", Copied)],
        of_object: &[("totalSizeInBytes", Whole(0)), ("sizeInBytesOfTypes:", Whole(0))],
        ..BARE
    },
    Described {
        name: "WKWebExtensionMessagePort",
        properties: &[
            ("applicationIdentifier", Copied),
            ("messageHandler", Copied),
            ("disconnectHandler", Copied),
        ],
        ..BARE
    },
    Described {
        name: "WKWebExtensionTabConfiguration",
        properties: &[
            ("window", Strong),
            ("index", Number(0)),
            ("parentTab", Strong),
            ("url", Copied),
            ("shouldBeActive", Flag(true)),
            ("shouldAddToSelection", Flag(false)),
            ("shouldBePinned", Flag(false)),
            ("shouldBeMuted", Flag(false)),
            ("shouldReaderModeBeActive", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "WKWebExtensionWindowConfiguration",
        properties: &[
            ("windowType", Number(0)),
            ("windowState", Number(0)),
            ("tabURLs", Copied),
            ("tabs", Copied),
            ("shouldBeFocused", Flag(true)),
            ("shouldBePrivate", Flag(false)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("WKWebExtensionDataRecord"),
        &[
            ("containedDataTypes", no_types as usize),
            ("errors", no_errors as usize),
        ],
    );
    methods(
        runtime::class_named("WKWebExtensionAction"),
        &[("iconForSize:", action_icon as usize)],
    );
    methods(
        runtime::class_named("WKWebExtensionContext"),
        &[
            ("actionForTab:", action_for as usize),
            ("performActionForTab:", perform_action as usize),
            ("commands", commands as usize),
            ("performCommand:", perform_command as usize),
            ("performCommandForEvent:", perform_for_event as usize),
            ("menuItemsForTab:", menu_items as usize),
            ("userGesturePerformedInTab:", gesture as usize),
            ("hasActiveUserGestureInTab:", has_gesture as usize),
            ("clearUserGestureInTab:", clear_gesture as usize),
        ],
    );
    methods(
        runtime::class_named("WKWebExtensionMessagePort"),
        &[
            ("isDisconnected", disconnected as usize),
            ("sendMessage:completionHandler:", send_message as usize),
            ("disconnect", disconnect as usize),
            ("disconnectWithError:", disconnect_with as usize),
        ],
    );
}

extern "C" fn no_types(_: Id, _: Sel) -> Id {
    super::set_of(&[])
}

extern "C" fn no_errors(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

/// The context's action for a tab, showing what its manifest says.
extern "C" fn action_for(this: Id, _: Sel, tab: Id) -> Id {
    let action = crate::apple::services::web_kit::autoreleased("WKWebExtensionAction");
    property_set(action, "webExtensionContext", this as u64);
    property_set(action, "associatedTab", tab as u64);
    let label = runtime::send(part(this, "webExtension"), "displayActionLabel", &[]);
    property_set_object(action, "label", label);
    property_set_object(action, "badgeText", string::hand_out(""));
    property_set_object(action, "menuItems", collections::array_autoreleased(&[]));
    action
}

extern "C" fn action_icon(this: Id, _: Sel, width: f64, height: f64) -> Id {
    let extension = part(part(this, "webExtensionContext"), "webExtension");
    let manifest = part(extension, "manifest");
    let action = ["action", "browser_action", "page_action"]
        .into_iter()
        .map(|name| collections::dictionary_named(manifest, name))
        .find(|&found| found != 0)
        .unwrap_or(0);
    let icons = match collections::dictionary_named(action, "default_icon") {
        0 => collections::dictionary_named(manifest, "icons"),
        icons => icons,
    };
    icon_from(extension, icons, width.max(height))
}

/// A click on an action only reaches a running extension, so the app's gesture is remembered.
extern "C" fn perform_action(this: Id, selector: Sel, tab: Id) {
    gesture(this, selector, tab);
}

/// The modifier flags and key of a shortcut such as `Ctrl+Shift+Y`; on Apple devices Ctrl is Command.
fn shortcut(text: &str) -> (usize, String) {
    let mut flags = 0;
    let mut key = String::new();
    for piece in text.split('+') {
        match piece {
            "Ctrl" | "Command" => flags |= 1 << 20,
            "MacCtrl" => flags |= 1 << 18,
            "Alt" => flags |= 1 << 19,
            "Shift" => flags |= 1 << 17,
            "Comma" => key = ",".to_string(),
            "Period" => key = ".".to_string(),
            "Space" => key = " ".to_string(),
            other => key = other.to_ascii_lowercase(),
        }
    }
    (flags, key)
}

extern "C" fn commands(this: Id, _: Sel) -> Id {
    let manifest = part(part(this, "webExtension"), "manifest");
    let listed = collections::dictionary_named(manifest, "commands");
    let mut names = if listed == 0 {
        Vec::new()
    } else {
        collections::dictionary_pairs(listed)
    };
    names.sort_by_key(|&(name, _)| string::get(name));
    let made: Vec<Id> = names
        .into_iter()
        .map(|(name, details)| {
            let command = crate::apple::services::web_kit::autoreleased("WKWebExtensionCommand");
            property_set(command, "webExtensionContext", this as u64);
            property_set_object(command, "identifier", name);
            let title = collections::dictionary_named(details, "description");
            property_set_object(command, "title", title);
            let suggested = collections::dictionary_named(details, "suggested_key");
            let text = ["ios", "mac", "default"]
                .into_iter()
                .map(|platform| collections::dictionary_named(suggested, platform))
                .find(|&found| found != 0)
                .map_or_else(String::new, string::get);
            let (flags, key) = shortcut(&text);
            property_set(command, "modifierFlags", flags as u64);
            if !key.is_empty() {
                property_set_object(command, "activationKey", string::hand_out(&key));
            }
            command
        })
        .collect();
    collections::array_autoreleased(&made)
}

extern "C" fn perform_command(_: Id, _: Sel, command: Id) {
    let name = string::get(runtime::send(command, "identifier", &[]));
    crate::log!("web extension command \"{name}\": extensions can't run on this device");
}

extern "C" fn perform_for_event(_: Id, _: Sel, _event: Id) -> bool {
    false
}

extern "C" fn menu_items(_: Id, _: Sel, _tab: Id) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn gesture(this: Id, _: Sel, tab: Id) {
    property_set(this, "gestureTab", tab as u64);
}

extern "C" fn has_gesture(this: Id, _: Sel, tab: Id) -> bool {
    tab != 0 && property_get(this, "gestureTab") == Some(tab as u64)
}

extern "C" fn clear_gesture(this: Id, _: Sel, tab: Id) {
    if has_gesture(this, 0, tab) {
        property_set(this, "gestureTab", 0);
    }
}

extern "C" fn disconnected(this: Id, _: Sel) -> bool {
    property_get(this, "disconnected") == Some(1)
}

/// A port is only ever connected to a running extension, so sending fails.
extern "C" fn send_message(_: Id, _: Sel, _message: Id, handler: usize) {
    // `WKWebExtensionMessagePortErrorNotConnected`.
    let error = crate::apple::services::extras::error(
        "WKWebExtensionMessagePortErrorDomain",
        2,
        "The message port is not connected",
    );
    call_block_later_releasing(handler, [error, 0, 0], vec![error]);
}

extern "C" fn disconnect(this: Id, _: Sel) {
    property_set(this, "disconnected", 1);
}

extern "C" fn disconnect_with(this: Id, selector: Sel, _error: Id) {
    disconnect(this, selector);
}
