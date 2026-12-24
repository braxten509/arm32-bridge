//! SafariServices (`SFSafariViewController`) stand-in closing presented web pages immediately.
//!
//! Used by `super::register`. Reports an unsuccessful initial load and immediately finishes
//! when a game presents an `SFSafariViewController`.
//!
//! Uses `super::{delegate, get_id}`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{controls, string}`.
//!
//! Main parts, in order: `register`, `SFSafariViewController` methods, and its configuration.

use super::{delegate, get_id};
use crate::apple::core_data::string;
use crate::apple::screens::controls::{not_drawn, tell};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `SFSafariViewController` and its delegate/lifecycle methods.
pub(super) fn register() {
    register_configuration();
    let safari = define_class("SFSafariViewController", "UIViewController", 8);
    methods(
        safari,
        &[
            ("initWithURL:", safari_init as usize),
            ("initWithURL:entersReaderIfAvailable:", safari_init_reader as usize),
            ("initWithURL:configuration:", safari_init_configured as usize),
            ("configuration", safari_configuration as usize),
            ("dismissButtonStyle", safari_dismiss_style as usize),
            ("setDismissButtonStyle:", safari_set_dismiss_style as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", safari_set_delegate as usize),
            ("setPreferredBarTintColor:", stubs::ignore_object as usize),
            ("setPreferredControlTintColor:", stubs::ignore_object as usize),
            ("gamebridgeAnswerShown", safari_answer_shown as usize),
        ],
    );
}

extern "C" fn safari_init(this: Id, _: Sel, url: Id) -> Id {
    property_set_held(this, "URL", url);
    this
}

extern "C" fn safari_init_reader(this: Id, selector: Sel, url: Id, _reader: u8) -> Id {
    safari_init(this, selector, url)
}

/// Keeps the game's configuration, or makes the default one when it is first asked for.
extern "C" fn safari_init_configured(this: Id, selector: Sel, url: Id, configuration: Id) -> Id {
    property_set_object(this, "safariConfiguration", configuration);
    safari_init(this, selector, url)
}

extern "C" fn safari_configuration(this: Id, _: Sel) -> Id {
    match get_id(this, "safariConfiguration") {
        0 => {
            let class = runtime::class_named("SFSafariViewControllerConfiguration");
            let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
            property_set_object(this, "safariConfiguration", made);
            made
        }
        made => made,
    }
}

extern "C" fn safari_dismiss_style(this: Id, _: Sel) -> isize {
    property_get(this, "dismissButtonStyle").unwrap_or(0) as isize
}

extern "C" fn safari_set_dismiss_style(this: Id, _: Sel, style: isize) {
    property_set(this, "dismissButtonStyle", style as u64);
}

fn register_configuration() {
    let class = define_class("SFSafariViewControllerConfiguration", "NSObject", 8);
    methods(
        class,
        &[
            ("entersReaderIfAvailable", enters_reader as usize),
            ("setEntersReaderIfAvailable:", set_enters_reader as usize),
            ("barCollapsingEnabled", bar_collapses as usize),
            ("setBarCollapsingEnabled:", set_bar_collapses as usize),
            ("activityButton", activity_button as usize),
            ("setActivityButton:", set_activity_button as usize),
            ("eventAttribution", event_attribution as usize),
            ("setEventAttribution:", set_event_attribution as usize),
        ],
    );
}

define_property!(enters_reader, set_enters_reader, "entersReader", bool, false);
define_property!(bar_collapses, set_bar_collapses, "barCollapses", bool, true);
define_property!(activity_button, set_activity_button, "activityButton", id, 0);
define_property!(event_attribution, set_event_attribution, "eventAttribution", id, 0);

extern "C" fn safari_set_delegate(this: Id, _: Sel, delegate_object: Id) {
    property_set(this, "delegate", delegate_object as u64);
}

/// Reports a failed initial load and dismissal when `SFSafariViewController` is shown.
extern "C" fn safari_answer_shown(this: Id, _: Sel) {
    let address = string::describe(runtime::send(get_id(this, "URL"), "absoluteString", &[]));
    not_drawn(&format!("web page {address}"));
    let delegate_object = get_id(this, "delegate");
    tell(
        delegate_object,
        "safariViewController:didCompleteInitialLoad:",
        &[this, 0],
    );
    tell(delegate_object, "safariViewControllerDidFinish:", &[this]);
}
