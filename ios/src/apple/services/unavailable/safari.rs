//! SafariServices (`SFSafariViewController`) stand-in closing presented web pages immediately.
//!
//! Used by `super::register`. Reports an unsuccessful initial load and immediately finishes
//! when a game presents an `SFSafariViewController`.
//!
//! Uses `super::{delegate, get_id}`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{controls, string}`.
//!
//! Main parts, in order: `register` and `SFSafariViewController` Objective-C methods.

use super::{delegate, get_id};
use crate::apple::core_data::string;
use crate::apple::screens::controls::{not_drawn, tell};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `SFSafariViewController` and its delegate/lifecycle methods.
pub(super) fn register() {
    let safari = define_class("SFSafariViewController", "UIViewController", 8);
    methods(
        safari,
        &[
            ("initWithURL:", safari_init as usize),
            ("initWithURL:entersReaderIfAvailable:", safari_init_reader as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", safari_set_delegate as usize),
            ("setPreferredBarTintColor:", stubs::ignore_object as usize),
            ("setPreferredControlTintColor:", stubs::ignore_object as usize),
            ("gamebridgeAnswerShown", safari_answer_shown as usize),
        ],
    );
}

extern "C" fn safari_init(this: Id, _: Sel, url: Id) -> Id {
    property_set(this, "URL", url as u64);
    this
}

extern "C" fn safari_init_reader(this: Id, selector: Sel, url: Id, _reader: u8) -> Id {
    safari_init(this, selector, url)
}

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
