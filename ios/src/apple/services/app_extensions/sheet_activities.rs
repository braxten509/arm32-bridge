//! The share and action extensions of installed apps, as rows of the share sheet.
//!
//! Used by `super::register` and, through the screens part's door, by the share sheet. Uses `activation`,
//! `hand_off` and the phone service "extensions", which names the installed extensions and runs one.
//!
//! Main parts, in order: `register`, the list, and the activity's methods.

use std::path::{Path, PathBuf};

use super::{activation, hand_off, SERVICE};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::symbol_picture;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_GameBridgeExtensionActivity";
const ICON_POINTS: f64 = 22.0;

pub(super) fn register() {
    let class = define_class(CLASS, "UIActivity", 8);
    methods(
        class,
        &[
            ("activityType", kind as usize),
            ("activityTitle", title as usize),
            ("activityImage", image as usize),
            ("canPerformWithActivityItems:", can_perform as usize),
            ("prepareWithActivityItems:", prepare as usize),
            ("performActivity", perform as usize),
        ],
    );
}

fn information(folder: &Path) -> Option<Value> {
    plist::parse(&std::fs::read(folder.join("Info.plist")).ok()?)
}

fn text_of(information: &Value, key: &str) -> Option<String> {
    match information.get(key) {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    }
}

/// A new row for each share or action extension the phone app knows.
pub fn sheet_activities() -> Vec<Id> {
    let list = phone_services::ask_now(SERVICE, "list", &[]).unwrap_or_default();
    list.split(phone_services::BETWEEN)
        .filter(|path| !path.is_empty())
        .filter_map(|path| {
            let information = information(Path::new(path))?;
            let identifier = text_of(&information, "CFBundleIdentifier")?;
            let name = text_of(&information, "CFBundleDisplayName")
                .or_else(|| text_of(&information, "CFBundleName"))
                .unwrap_or_else(|| identifier.clone());
            let made = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
            let made = counted::autorelease(runtime::send(made, "init", &[]));
            for (key, value) in [("folder", path), ("kind", &identifier), ("title", &name)] {
                property_set_object(made, key, string::hand_out(value));
            }
            Some(made)
        })
        .collect()
}

fn kept(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

extern "C" fn kind(this: Id, _: Sel) -> Id {
    kept(this, "kind")
}

extern "C" fn title(this: Id, _: Sel) -> Id {
    kept(this, "title")
}

extern "C" fn image(_this: Id, _: Sel) -> Id {
    symbol_picture("square.and.arrow.up.on.square", ICON_POINTS, 0.0)
}

fn folder_of(this: Id) -> PathBuf {
    match kept(this, "folder") {
        0 => PathBuf::new(),
        text => PathBuf::from(string::get(text)),
    }
}

/// Whether the extension's activation rule takes these items.
extern "C" fn can_perform(this: Id, _: Sel, items: Id) -> bool {
    let Some(information) = information(&folder_of(this)) else {
        return false;
    };
    let rule = information
        .get("NSExtension")
        .and_then(|extension| extension.get("NSExtensionAttributes"))
        .and_then(|attributes| attributes.get("NSExtensionActivationRule"));
    activation::accepts(rule, &collections::array_items(items))
}

extern "C" fn prepare(this: Id, _: Sel, items: Id) {
    property_set_object(this, "sharedItems", items);
}

/// Writes what is shared into a new folder and has the phone app run the extension on it.
extern "C" fn perform(this: Id, _: Sel) {
    let Some(folder) = hand_off::new_folder() else {
        finished(this, None, None);
        return;
    };
    let items = match kept(this, "sharedItems") {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    counted::retain(this);
    let request = folder.join("request");
    hand_off::write(&request, &items, move |written| {
        if !written {
            finished(this, None, None);
            counted::release(this);
            return;
        }
        let extension = folder_of(this).to_string_lossy().into_owned();
        let through = folder.to_string_lossy().into_owned();
        let reply = folder.join("reply");
        let words = [extension.as_str(), through.as_str()];
        let sent = phone_services::ask_and_wait_for_news(SERVICE, "open", &words, None, move |news| {
            later(move || {
                finished(this, news, Some(&reply));
                counted::release(this);
            });
        });
        if !sent {
            finished(this, None, None);
            counted::release(this);
        }
    });
}

fn finished(activity: Id, news: Option<News>, reply: Option<&Path>) {
    let completed = news.is_some_and(|news| news.event == "done" && news.words.first().is_some_and(|word| word == "1"));
    if let (true, Some(reply)) = (completed, reply) {
        if let Some(item) = hand_off::read(reply).item() {
            let returned = collections::array_autoreleased(&[item]);
            property_set_object(activity, "gamebridgeReturnedItems", returned);
        }
    }
    runtime::send(activity, "activityDidFinish:", &[usize::from(completed)]);
}
