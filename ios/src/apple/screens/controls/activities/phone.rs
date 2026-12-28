//! The share sheet's "More…", which hands what is shared to Android's own share sheet.
//!
//! Used by `super::sheet`, which offers it where the phone has a share sheet. Uses `super::super::phone_share`.
//!
//! When Android's sheet closes the activity finishes: completed when the player chose an app, with that app's
//! name as the activity type (Apple's own name for mail and messages).
//!
//! Main parts, in order: `register`, `activity`, and the activity's methods.

use super::super::phone_share::{self, SERVICE};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::drawing::symbol_picture;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_UIShareWithPhoneActivity";
const ICON_POINTS: f64 = 22.0;

pub(super) fn register() {
    let class = define_class(CLASS, "UIActivity", 8);
    methods(
        class,
        &[
            ("activityType", chosen_type as usize),
            ("activityTitle", title as usize),
            ("activityImage", image as usize),
            ("canPerformWithActivityItems:", can_perform as usize),
            ("prepareWithActivityItems:", prepare as usize),
            ("performActivity", perform as usize),
        ],
    );
}

/// A new one for a sheet, where the phone can take what is shared.
pub(super) fn activity() -> Option<Id> {
    if !phone_share::on_phone() {
        return None;
    }
    let made = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
    Some(counted::autorelease(runtime::send(made, "init", &[])))
}

extern "C" fn chosen_type(this: Id, _: Sel) -> Id {
    property_get(this, "chosenType").unwrap_or(0) as Id
}

extern "C" fn title(_this: Id, _: Sel) -> Id {
    string::hand_out("More…")
}

extern "C" fn image(_this: Id, _: Sel) -> Id {
    symbol_picture("ellipsis.circle", ICON_POINTS, 0.0)
}

extern "C" fn can_perform(_this: Id, _: Sel, items: Id) -> bool {
    collections::array_items(items).into_iter().any(|item| {
        item != 0
            && (string::is_string(item)
                || ["NSURL", "NSAttributedString", "UIImage", "NSData"]
                    .iter()
                    .any(|class| runtime::is_kind_of(item, runtime::class_named(class))))
    })
}

extern "C" fn prepare(this: Id, _: Sel, items: Id) {
    property_set_object(this, "sharedItems", items);
}

extern "C" fn perform(this: Id, _: Sel) {
    let items = property_get(this, "sharedItems").unwrap_or(0) as Id;
    let parts = phone_share::parts(&collections::array_items(items));
    let words = phone_share::words(&parts);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    counted::retain(this);
    let sent = phone_services::ask_and_wait_for_news(SERVICE, "share", &words, None, move |news| {
        run_loop::later::later(move || finished(this, news));
    });
    if !sent {
        finished(this, None);
    }
}

fn finished(activity: Id, news: Option<News>) {
    let chosen = news
        .filter(|news| news.event == "done")
        .and_then(|news| news.words.first().cloned());
    if let Some(kind) = chosen.as_deref() {
        property_set_object(activity, "chosenType", string::hand_out(kind));
    }
    runtime::send(activity, "activityDidFinish:", &[usize::from(chosen.is_some())]);
    counted::release(activity);
}
