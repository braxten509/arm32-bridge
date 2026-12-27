//! `UIDocumentBrowserAction`, and what holding a document offers.
//!
//! Used by `super::browser`. Uses `super::{browser, files, url_of}`, `controls::{helpers, menus}`,
//! `core_data`, `apple_system::mach`, `shared` and `apple_objects::runtime`.
//!
//! The app's own actions come first in a row's menu, filtered by the kinds of file they take, then renaming
//! and deleting.
//!
//! Main parts, in order: `register`, the app's actions, a document's menu, and renaming and deleting.

use std::path::Path;

use super::{browser, files, url_of};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_id, text_of};
use crate::apple::screens::controls::menus;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const ACTION: &str = "UIDocumentBrowserAction";
/// `UIDocumentBrowserActionAvailability`.
pub(super) const IN_MENU: usize = 1;
pub(super) const IN_BAR: usize = 2;
/// `UIMenuElementAttributesDestructive`.
const DESTRUCTIVE: usize = 2;

type Work = Box<dyn FnOnce([usize; 3]) + Send>;

const ACTIONS: &[Described] = &[Described {
    name: ACTION,
    properties: &[
        ("identifier", Copied),
        ("localizedTitle", Copied),
        ("availability", Whole(0)),
        ("image", Strong),
        ("handler", Copied),
        ("supportedContentTypes", Copied),
        ("supportsMultipleItems", Flag(false)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(ACTIONS);
    methods(
        runtime::class_named(ACTION),
        &[(
            "initWithIdentifier:localizedTitle:availability:handler:",
            init_action as usize,
        )],
    );
}

// ----- The app's actions -----

extern "C" fn init_action(this: Id, _: Sel, identifier: Id, title: Id, availability: usize, handler: Id) -> Id {
    runtime::send(this, "setIdentifier:", &[identifier]);
    runtime::send(this, "setLocalizedTitle:", &[title]);
    runtime::send(this, "setAvailability:", &[availability]);
    runtime::send(this, "setHandler:", &[handler]);
    this
}

/// Whether an action takes files with this name.
fn takes(action: Id, document: &str) -> bool {
    let types = collections::array_items(runtime::send(action, "supportedContentTypes", &[]));
    if types.is_empty() {
        return true;
    }
    let extension = Path::new(document)
        .extension()
        .and_then(|own| own.to_str())
        .unwrap_or("");
    types.into_iter().any(|kind| {
        let text = text_of(kind);
        matches!(text.as_str(), "public.item" | "public.data" | "public.content")
            || text
                .rsplit('.')
                .next()
                .is_some_and(|last| last.eq_ignore_ascii_case(extension))
    })
}

/// The app's actions for these documents in one of the two places.
pub(super) fn custom(browser: Id, documents: &[String], place: usize) -> Vec<Id> {
    collections::array_items(get_id(browser, "customActions"))
        .into_iter()
        .filter(|&action| {
            let many = runtime::send(action, "supportsMultipleItems", &[]) & 0xFF != 0;
            runtime::send(action, "availability", &[]) & place != 0
                && (documents.len() < 2 || many)
                && documents.iter().all(|document| takes(action, document))
        })
        .collect()
}

/// Runs an action's handler on the documents at these paths.
fn perform(action: Id, documents: &[String]) {
    let handler = runtime::send(action, "handler", &[]);
    if handler == 0 || documents.is_empty() {
        return;
    }
    let urls: Vec<Id> = documents.iter().map(|path| url_of(path)).collect();
    let urls = collections::array_autoreleased(&urls);
    // SAFETY: a `void (^)(NSArray<NSURL *> *)`, which starts with a block's header.
    let invoke: extern "C" fn(usize, Id) =
        unsafe { std::mem::transmute((*(handler as *const mach::BlockHeader)).invoke) };
    invoke(handler, urls);
}

/// A `UIAction` that runs `work` once.
fn made_action(title: Id, picture: Id, work: Work) -> Id {
    let block = answer_block(work);
    let class = runtime::class_named("UIAction");
    let message = "actionWithTitle:image:identifier:handler:";
    let made = runtime::send(class, message, &[title, picture, 0, block]);
    mach::block_release(block as *mut _);
    made
}

/// A bar button that runs the action on the rows chosen when it is tapped.
pub(super) fn bar_button(browser: Id, action: Id) -> Id {
    let title = runtime::send(action, "localizedTitle", &[]);
    let block = answer_block(Box::new(move |_| {
        perform(action, &browser::selected(browser));
        browser::stop_selecting(browser);
    }));
    let class = runtime::class_named("UIAction");
    let message = "actionWithTitle:image:identifier:handler:";
    let run = runtime::send(class, message, &[title, 0, 0, block]);
    mach::block_release(block as *mut _);
    let made = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithPrimaryAction:", &[run]))
}

// ----- A row's menu -----

fn element(title: &str, symbol: &str, attributes: usize, work: Work) -> Id {
    let images = runtime::class_named("UIImage");
    let picture = runtime::send(images, "systemImageNamed:", &[string::hand_out(symbol)]);
    let made = made_action(string::hand_out(title), picture, work);
    runtime::send(made, "setAttributes:", &[attributes]);
    made
}

fn elements_of(browser: Id, document: &str) -> Vec<Id> {
    let mut list = Vec::new();
    for action in custom(browser, &[document.to_string()], IN_MENU) {
        let title = text_of(runtime::send(action, "localizedTitle", &[]));
        let path = document.to_string();
        let work: Work = Box::new(move |_| perform(action, std::slice::from_ref(&path)));
        list.push(element(&title, "ellipsis.circle", 0, work));
    }
    let path = document.to_string();
    let work: Work = Box::new(move |_| ask_new_name(browser, &path));
    list.push(element("Rename", "pencil", 0, work));
    let path = document.to_string();
    let work: Work = Box::new(move |_| delete(browser, &path));
    list.push(element("Delete", "trash", DESTRUCTIVE, work));
    list
}

/// The configuration of a row's menu.
pub(super) fn menu(browser: Id, document: &str) -> Id {
    let children = collections::array_autoreleased(&elements_of(browser, document));
    let class = runtime::class_named("UIMenu");
    let menu = runtime::send(class, "menuWithTitle:children:", &[string::hand_out(""), children]);
    let class = runtime::class_named("UIContextMenuConfiguration");
    let message = "configurationWithIdentifier:previewProvider:actionProvider:";
    let configuration = runtime::send(class, message, &[0, 0, 0]);
    property_set_object(configuration, menus::READY_MENU, menu);
    configuration
}

// ----- Renaming and deleting -----

fn delete(browser: Id, document: &str) {
    let path = Path::new(document);
    // The list only shows the app's own documents folder, so nothing outside it is ever removed.
    if !path.starts_with(files::documents_folder()) {
        return;
    }
    let done = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    if done.is_ok() {
        browser::reload(browser);
    }
}

/// Asks for a new name in an alert, then renames as the browser's own method does.
fn ask_new_name(browser: Id, document: &str) {
    let class = runtime::class_named("UIAlertController");
    let message = "alertControllerWithTitle:message:preferredStyle:";
    let alert = runtime::send(class, message, &[string::hand_out("Rename"), 0, 1]);
    runtime::send(alert, "addTextFieldWithConfigurationHandler:", &[0]);
    let fields = collections::array_items(runtime::send(alert, "textFields", &[]));
    let field = fields.first().copied().unwrap_or(0);
    let stem = Path::new(document)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    runtime::send(field, "setText:", &[string::hand_out(stem)]);
    let path = document.to_string();
    let block = answer_block(Box::new(move |_| {
        let name = runtime::send(field, "text", &[]);
        let done = answer_block(Box::new(move |_| browser::reload(browser)));
        let message = "renameDocumentAtURL:proposedName:completionHandler:";
        runtime::send(browser, message, &[url_of(&path), name, done]);
        mach::block_release(done as *mut _);
    }));
    let actions = runtime::class_named("UIAlertAction");
    let message = "actionWithTitle:style:handler:";
    // `UIAlertActionStyleCancel` and `Default`.
    let cancel = runtime::send(actions, message, &[string::hand_out("Cancel"), 1, 0]);
    let rename = runtime::send(actions, message, &[string::hand_out("Rename"), 0, block]);
    mach::block_release(block as *mut _);
    runtime::send(alert, "addAction:", &[cancel]);
    runtime::send(alert, "addAction:", &[rename]);
    runtime::send(browser, "presentViewController:animated:completion:", &[alert, 1, 0]);
}
