//! `RPPreviewViewController`: the finished recording, which the player watches, saves or shares.
//!
//! Used by `super::recorder`. Replaces the closing-at-once stand-in of `services::unavailable`: the screen is
//! the phone's own, shown when the game presents this controller, and the game's delegate hears when the
//! player is done.
//!
//! Main parts, in order: making the controller, showing it, and `register`.

use super::SERVICE;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::phone_services;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIActivityTypeSaveToCameraRoll`.
const SAVED_ACTIVITY: &str = "com.apple.UIKit.activity.SaveToCameraRoll";

/// An autoreleased preview of the film at `path`.
pub(super) fn make(path: &str) -> Id {
    let controller = runtime::alloc_instance(runtime::class_named("RPPreviewViewController"));
    let controller = runtime::send(controller, "init", &[]);
    property_set_object(controller, "film", string::hand_out(path));
    counted::autorelease(controller)
}

fn finished(controller: Id, kept: bool) {
    let delegate = property_get(controller, "previewControllerDelegate").unwrap_or(0) as Id;
    if delegate == 0 {
        return;
    }
    const WITH_ACTIVITIES: &str = "previewController:didFinishWithActivityTypes:";
    if runtime::responds(delegate, WITH_ACTIVITIES) {
        let activities: Vec<Id> = kept.then(|| string::hand_out(SAVED_ACTIVITY)).into_iter().collect();
        let list = collections::array_autoreleased(&activities);
        let set = runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list]);
        runtime::send(delegate, WITH_ACTIVITIES, &[controller, set]);
    }
    if runtime::responds(delegate, "previewControllerDidFinish:") {
        runtime::send(delegate, "previewControllerDidFinish:", &[controller]);
    }
}

extern "C" fn shown(this: Id, _: Sel) {
    let film = property_get(this, "film").unwrap_or(0) as Id;
    if film == 0 {
        // A preview of the game's own making has nothing to show.
        return finished(this, false);
    }
    counted::retain(this);
    let film = string::get(film);
    phone_services::ask_and_wait_for_news(SERVICE, "preview", &[&film], None, move |news| {
        let kept = news.is_some_and(|news| news.words.first().is_some_and(|word| !word.is_empty()));
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            finished(this, kept);
            counted::release(this);
        })));
    });
}

pub(super) fn register() {
    methods(
        runtime::class_named("RPPreviewViewController"),
        &[("gamebridgeAnswerShown", shown as usize)],
    );
}
