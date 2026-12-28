//! Share-sheet activities, item providers, item configurations, and iCloud sharing.
//!
//! Used by `super::register_late`. Uses `super::{helpers, views}`, `core_data::{collections, string}`,
//! `graphics::drawing`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: submodules, `register`, base `UIActivity` methods, and the built-in copy
//! activity.

mod cloud;
mod phone;
mod providers;
mod sheet;

use super::helpers::{get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::symbol_picture;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const COPY_ACTIVITY_TYPE: &str = "com.apple.UIKit.activity.CopyToPasteboard";
const COPY_ICON_POINTS: f64 = 22.0;

/// Registers `UIActivity`, `UIActivityItemProvider`, `UIActivityItemsConfiguration`,
/// `UIActivityViewController`, and `UICloudSharingController`.
pub(super) fn register() {
    register_activity();
    register_copy_activity();
    phone::register();
    providers::register();
    sheet::register();
    cloud::register();
}

/// Returns a fresh built-in copy activity instance for the share sheet.
pub(super) fn copy_activity() -> Id {
    let class = runtime::class_named("_UICopyToPasteboardActivity");
    let instance = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    crate::apple::shared::counted::autorelease(instance)
}

fn register_activity() {
    let activity = define_class("UIActivity", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(activity, &[("activityCategory", activity_category as usize)]);
    methods(
        activity,
        &[
            ("activityType", stubs::return_nil as usize),
            ("activityTitle", stubs::return_nil as usize),
            ("activityImage", stubs::return_nil as usize),
            ("canPerformWithActivityItems:", stubs::return_false as usize),
            ("prepareWithActivityItems:", stubs::ignore_object as usize),
            ("activityViewController", stubs::return_nil as usize),
            ("performActivity", stubs::return_nothing as usize),
            ("activityDidFinish:", activity_did_finish as usize),
        ],
    );
}

fn register_copy_activity() {
    let copy = define_class("_UICopyToPasteboardActivity", "UIActivity", OBJECT_INSTANCE_SIZE);
    class_methods(copy, &[("activityCategory", activity_category as usize)]);
    methods(
        copy,
        &[
            ("activityType", copy_type as usize),
            ("activityTitle", copy_title as usize),
            ("activityImage", copy_image as usize),
            ("canPerformWithActivityItems:", copy_can_perform as usize),
            ("prepareWithActivityItems:", copy_prepare as usize),
            ("performActivity", copy_perform as usize),
        ],
    );
}

/// `UIActivityCategoryAction` (0).
extern "C" fn activity_category(_class: Class, _: Sel) -> isize {
    0
}

extern "C" fn activity_did_finish(this: Id, _: Sel, completed: u8) {
    sheet::activity_finished(this, completed & 1 != 0);
}

// ----- Built-in Copy activity -----

extern "C" fn copy_type(_this: Id, _: Sel) -> Id {
    string::hand_out(COPY_ACTIVITY_TYPE)
}

extern "C" fn copy_title(_this: Id, _: Sel) -> Id {
    string::hand_out("Copy")
}

extern "C" fn copy_image(_this: Id, _: Sel) -> Id {
    symbol_picture("doc.on.doc", COPY_ICON_POINTS, 0.0)
}

fn first_copyable(items: Id) -> Id {
    let url_class = runtime::class_named("NSURL");
    let attributed_class = runtime::class_named("NSAttributedString");
    for item in collections::array_items(items) {
        if item == 0 {
            continue;
        }
        if string::is_string(item)
            || runtime::is_kind_of(item, url_class)
            || runtime::is_kind_of(item, attributed_class)
        {
            return item;
        }
    }
    0
}

extern "C" fn copy_can_perform(_this: Id, _: Sel, items: Id) -> bool {
    first_copyable(items) != 0
}

extern "C" fn copy_prepare(this: Id, _: Sel, items: Id) {
    property_set_object(this, "copyPayload", first_copyable(items));
}

extern "C" fn copy_perform(this: Id, _: Sel) {
    let payload = get_id(this, "copyPayload");
    let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
    let mut completed = 0usize;
    if board != 0 && payload != 0 {
        let url_class = runtime::class_named("NSURL");
        let attributed_class = runtime::class_named("NSAttributedString");
        if string::is_string(payload) {
            runtime::send(board, "setString:", &[payload]);
            completed = 1;
        } else if runtime::is_kind_of(payload, attributed_class) {
            let plain = runtime::send(payload, "string", &[]);
            if plain != 0 {
                runtime::send(board, "setString:", &[plain]);
                completed = 1;
            }
        } else if runtime::is_kind_of(payload, url_class) {
            runtime::send(board, "setURL:", &[payload]);
            completed = 1;
        }
    }
    runtime::send(this, "activityDidFinish:", &[completed]);
}
