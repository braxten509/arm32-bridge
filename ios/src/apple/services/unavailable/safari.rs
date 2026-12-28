//! SafariServices' `SFSafariViewController`: what a game sets on it, and closing it where no page can show.
//!
//! Used by `super::register`. With a web viewer `super::safari_page` shows the page. Without one, as on the
//! PC, it reports an unsuccessful initial load and finishes as soon as a game presents it.
//!
//! Uses `super::{delegate, get_id}`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{controls, string}`.
//!
//! Main parts, in order: `register`, `SFSafariViewController` methods, and its configuration.

use super::{delegate, get_id, safari_page};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::{not_drawn, tell};
use crate::apple::screens::web_pages;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const PRESENTATION: &str = "modalPresentationStyle";
/// `UIModalPresentationFullScreen`.
const FULL_SCREEN: u64 = 0;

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
        ],
    );
    if web_pages::is_available() {
        safari_page::register(safari);
    } else {
        methods(safari, &[("gamebridgeAnswerShown", safari_answer_shown as usize)]);
    }
}

extern "C" fn safari_init(this: Id, _: Sel, url: Id) -> Id {
    if url != 0 {
        let scheme = string::get(runtime::send(url, "scheme", &[])).to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            // Apple documents that only web addresses may be given.
            let reason = "The specified URL has an unsupported scheme. Only HTTP and HTTPS URLs are supported.";
            collections::raise_named("NSInvalidArgumentException", reason.into());
            return 0;
        }
    }
    if web_pages::is_available() && property_get(this, PRESENTATION).is_none() {
        // Safari covers the whole screen unless the game says otherwise.
        property_set(this, PRESENTATION, FULL_SCREEN);
    }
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
