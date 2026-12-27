//! What the user rearranged in a tab bar controller, kept in the app's settings between runs.
//!
//! Used by `super::{controller, sidebar_rows}`. Uses `super::{controller, model}`, `controls::helpers`,
//! `core_data::{collections, string}` and `apple_objects::runtime`.
//!
//! Only a controller given a `customizationIdentifier` keeps anything: which tabs are hidden and the order
//! within each group.
//!
//! Main parts, in order: the settings' key, `save`, and `restore`.

use super::{controller, model};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_id, text_of};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id};

const HIDDEN: &str = "hidden";

fn settings() -> Id {
    runtime::send(runtime::class_named("NSUserDefaults"), "standardUserDefaults", &[])
}

fn key_of(owner: Id) -> Option<Id> {
    let name = text_of(get_id(owner, "customizationIdentifier"));
    (!name.is_empty()).then(|| string::hand_out(&format!("UITabBarController.{name}")))
}

/// Writes down what is hidden and how the groups are ordered.
pub(super) fn save(owner: Id) {
    let Some(key) = key_of(owner) else {
        return;
    };
    let every = model::every_tab(&controller::tabs_of(owner));
    let hidden: Vec<Id> = every
        .iter()
        .filter(|&&tab| model::hidden(tab))
        .map(|&tab| get_id(tab, "identifier"))
        .collect();
    let mut pairs = vec![(string::hand_out(HIDDEN), collections::array_autoreleased(&hidden))];
    for &group in every.iter().filter(|&&tab| model::is_group(tab)) {
        let order = get_id(group, "displayOrderIdentifiers");
        if order != 0 {
            pairs.push((get_id(group, "identifier"), order));
        }
    }
    let kept = collections::dictionary_from(&pairs);
    runtime::send(settings(), "setObject:forKey:", &[kept, key]);
    runtime::send(kept, "release", &[]);
}

/// Puts the tabs as the user left them.
pub(super) fn restore(owner: Id) {
    let Some(key) = key_of(owner) else {
        return;
    };
    let kept = runtime::send(settings(), "objectForKey:", &[key]);
    if kept == 0 {
        return;
    }
    let hidden = runtime::send(kept, "objectForKey:", &[string::hand_out(HIDDEN)]);
    let hidden: Vec<String> = collections::array_items(hidden).into_iter().map(string::get).collect();
    for tab in model::every_tab(&controller::tabs_of(owner)) {
        let name = text_of(get_id(tab, "identifier"));
        if runtime::send(tab, "allowsHiding", &[]) & 0xFF != 0 {
            property_set(tab, "hidden", hidden.contains(&name).into());
        }
        if model::is_group(tab) {
            let order = runtime::send(kept, "objectForKey:", &[get_id(tab, "identifier")]);
            if order != 0 {
                model::keep(tab, "displayOrderIdentifiers", order, true);
            }
        }
    }
}
