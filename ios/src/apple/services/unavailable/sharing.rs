//! `UIActivityViewController`: the share sheet, which closes itself as if the player cancelled.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::{collections, run_loop}`,
//! `shared::{object, properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: `register`, the settings, and answering once the sheet is presented.
//!
//! There is nothing to share with here, so presenting one dismisses it and reports that no
//! activity was chosen.

use crate::apple::core_data::{collections, run_loop};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Registers `UIActivityViewController`.
pub(super) fn register() {
    let class = define_class("UIActivityViewController", "UIViewController", 8);
    methods(
        class,
        &[
            ("initWithActivityItems:applicationActivities:", init as usize),
            ("excludedActivityTypes", excluded as usize),
            ("setExcludedActivityTypes:", set_excluded as usize),
            ("completionHandler", completion as usize),
            ("setCompletionHandler:", set_completion as usize),
            ("completionWithItemsHandler", items_completion as usize),
            ("setCompletionWithItemsHandler:", set_items_completion as usize),
            ("popoverPresentationController", no_popover as usize),
            ("gamebridgeAnswerShown", answer_shown as usize),
        ],
    );
}

fn stored(this: Id, key: &'static str) -> usize {
    property_get(this, key).unwrap_or(0) as usize
}

/// Keeps a copy of a handler block, letting go of the one before.
fn keep_block(this: Id, key: &'static str, block: usize) {
    let kept = match block {
        0 => 0,
        block => block_copy(block as *mut _) as usize,
    };
    let previous = stored(this, key);
    property_set(this, key, kept as u64);
    if previous != 0 {
        block_release(previous as *mut _);
    }
}

extern "C" fn init(this: Id, _: Sel, items: Id, activities: Id) -> Id {
    property_set_object(
        this,
        "activityItems",
        collections::array_from(&collections::array_items(items)),
    );
    property_set_object(this, "activities", activities);
    this
}

extern "C" fn excluded(this: Id, _: Sel) -> Id {
    stored(this, "excludedActivityTypes")
}

extern "C" fn set_excluded(this: Id, _: Sel, types: Id) {
    property_set_object(this, "excludedActivityTypes", types);
}

extern "C" fn completion(this: Id, _: Sel) -> usize {
    stored(this, "completionHandler")
}

extern "C" fn set_completion(this: Id, _: Sel, block: usize) {
    keep_block(this, "completionHandler", block);
}

extern "C" fn items_completion(this: Id, _: Sel) -> usize {
    stored(this, "itemsHandler")
}

extern "C" fn set_items_completion(this: Id, _: Sel, block: usize) {
    keep_block(this, "itemsHandler", block);
}

extern "C" fn no_popover(_this: Id, _: Sel) -> Id {
    0
}

/// Dismisses the sheet and tells both kinds of completion handler that nothing was done.
extern "C" fn answer_shown(this: Id, _: Sel) {
    runtime::send(this, "retain", &[]);
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[0, 0]);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        // `void (^)(UIActivityType, BOOL completed, NSArray *items, NSError *)`.
        let block = stored(this, "itemsHandler");
        if block != 0 {
            let header = block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id, u8, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(block, 0, 0, 0, 0);
        }
        // The older `void (^)(NSString *activityType, BOOL completed)`.
        let block = stored(this, "completionHandler");
        if block != 0 {
            let header = block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id, u8) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(block, 0, 0);
        }
        // Both are let go afterwards, as iOS does, which breaks the game's retain cycles.
        keep_block(this, "itemsHandler", 0);
        keep_block(this, "completionHandler", 0);
        runtime::send(this, "release", &[]);
    })));
}
