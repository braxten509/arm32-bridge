//! `UIDocumentProperties`: the document a navigation bar's title stands for, shared from the title's menu.
//!
//! Used by `super::{commands, title}`. Uses `controls::helpers`, `shared::{described, object, counted}`,
//! `apple_system::mach` and `apple_objects::runtime`.
//!
//! Main parts, in order: the class, and sharing the document.

use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;

const CLASSES: &[Described] = &[Described {
    name: "UIDocumentProperties",
    properties: &[
        ("url", Copied),
        ("metadata", Strong),
        ("activityViewControllerProvider", Copied),
        ("dragItemsProvider", Copied),
        ("wantsIconRepresentation", Flag(false)),
    ],
    of_object: &[
        ("initWithURL:", Fill(&["url"])),
        ("initWithMetadata:", Fill(&["metadata"])),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
}

/// Whether the document offers to be shared.
pub(super) fn shares(item: Id) -> bool {
    let properties = get_id(item, "documentProperties");
    properties != 0 && (get_id(properties, "activityViewControllerProvider") != 0 || get_id(properties, "url") != 0)
}

/// The picture a document shows beside its title: its file's own.
pub(super) fn icon(item: Id) -> Id {
    let properties = get_id(item, "documentProperties");
    if properties == 0 {
        return 0;
    }
    let image = runtime::class_named("UIImage");
    let name = crate::apple::core_data::string::hand_out("doc");
    runtime::send(image, "systemImageNamed:", &[name])
}

/// Puts up the screen that shares the document: the program's own, or the system's for the file.
pub(super) fn share(item: Id) {
    let properties = get_id(item, "documentProperties");
    if properties == 0 {
        return;
    }
    let provider = get_id(properties, "activityViewControllerProvider");
    let screen = if provider != 0 {
        // SAFETY: a `UIActivityViewController *(^)(void)`.
        let invoke: extern "C" fn(usize) -> Id =
            unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
        invoke(provider)
    } else {
        let address = get_id(properties, "url");
        let list = crate::apple::core_data::collections::array_from(&[address]);
        let alloc = runtime::send(runtime::class_named("UIActivityViewController"), "alloc", &[]);
        let made = runtime::send(alloc, "initWithActivityItems:applicationActivities:", &[list, 0]);
        crate::apple::shared::counted::release(list);
        crate::apple::shared::counted::autorelease(made)
    };
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let window = runtime::send(application, "keyWindow", &[]);
    let mut presenter = runtime::send(window, "rootViewController", &[]);
    loop {
        match runtime::send(presenter, "presentedViewController", &[]) {
            0 => break,
            next => presenter = next,
        }
    }
    if presenter != 0 && screen != 0 {
        let present = "presentViewController:animated:completion:";
        runtime::send(presenter, present, &[screen, 1, 0]);
    }
}
