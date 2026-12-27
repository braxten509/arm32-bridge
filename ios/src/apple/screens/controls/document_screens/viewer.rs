//! `UIDocumentViewController`: opens a document and shows it, or a launch screen while there is none.
//!
//! Used by `super`. Uses `super::launching`, `controls::helpers`, `core_data`, `apple_system::mach`,
//! `shared` and `apple_objects::runtime`.
//!
//! The navigation item takes its title, renaming and undo buttons from the document. Outside a navigation
//! controller the screen carries a bar of its own.
//!
//! Main parts, in order: `register`, the document, opening, the navigation item, and the screen.

use super::launching;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{
    call_block_later, frame_of, get_id, new_view_named, set_frame, Insets, OBJECT_INSTANCE_SIZE,
};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const VIEWER: &str = "UIDocumentViewController";
const BAR_HEIGHT: f64 = 44.0;
/// `UIDocumentStateClosed`.
const CLOSED: usize = 1;

pub(super) fn register() {
    let viewer = define_class(VIEWER, "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        viewer,
        &[
            ("initWithDocument:", init_with_document as usize),
            ("document", document as usize),
            ("setDocument:", set_document as usize),
            ("openDocumentWithCompletionHandler:", open as usize),
            ("documentDidOpen", nothing as usize),
            ("navigationItemDidUpdate", nothing as usize),
            ("undoRedoItemGroup", undo_redo_group as usize),
            ("launchOptions", launch_options as usize),
            ("viewWillAppear:", will_appear as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("gamebridgeViewerUndo:", undo as usize),
            ("gamebridgeViewerRedo:", redo as usize),
            ("gamebridgeViewerClose:", close as usize),
        ],
    );
    launching::register();
}

// ----- The document -----

extern "C" fn nothing(_this: Id, _: Sel) {}

extern "C" fn init_with_document(this: Id, _: Sel, document: Id) -> Id {
    property_set_object(this, "document", document);
    this
}

extern "C" fn document(this: Id, _: Sel) -> Id {
    get_id(this, "document")
}

fn is_shown(viewer: Id) -> bool {
    runtime::send(viewer, "isViewLoaded", &[]) & 0xFF != 0
}

extern "C" fn set_document(this: Id, _: Sel, document: Id) {
    if get_id(this, "document") == document {
        return;
    }
    property_set_object(this, "document", document);
    property_set(this, "openedDocument", 0);
    if is_shown(this) {
        show(this);
    }
}

extern "C" fn launch_options(this: Id, _: Sel) -> Id {
    launching::options(this)
}

// ----- Opening -----

fn is_closed(document: Id) -> bool {
    runtime::send(document, "documentState", &[]) & CLOSED != 0
}

/// Lets the program fill its views, once for each document.
fn opened(viewer: Id) {
    let document = get_id(viewer, "document");
    if document == 0 || get_id(viewer, "openedDocument") == document {
        return;
    }
    property_set(viewer, "openedDocument", document as u64);
    update_navigation(viewer);
    runtime::send(viewer, "documentDidOpen", &[]);
}

extern "C" fn open(this: Id, _: Sel, completion: usize) {
    let document = get_id(this, "document");
    if document == 0 {
        return call_block_later(completion, [0, 0, 0]);
    }
    if !is_closed(document) {
        opened(this);
        return call_block_later(completion, [1, 0, 0]);
    }
    // The program's block may live on its stack, so a copy waits for the answer.
    let kept = match completion {
        0 => 0,
        block => mach::block_copy(block as *mut _) as usize,
    };
    counted::retain(this);
    let after = answer_block(Box::new(move |[success, ..]| {
        let success = success & 0xFF != 0;
        if success {
            opened(this);
        }
        call_block_later(kept, [usize::from(success), 0, 0]);
        if kept != 0 {
            mach::block_release(kept as *mut _);
        }
        counted::release(this);
    }));
    runtime::send(document, "openWithCompletionHandler:", &[after]);
    mach::block_release(after as *mut _);
}

// ----- The navigation item -----

fn system_item(viewer: Id, symbol: &str, action: &str) -> Id {
    let images = runtime::class_named("UIImage");
    let picture = runtime::send(images, "systemImageNamed:", &[string::hand_out(symbol)]);
    let made = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
    let arguments = [picture, 0, viewer, runtime::sel(action) as usize];
    counted::autorelease(runtime::send(made, "initWithImage:style:target:action:", &arguments))
}

extern "C" fn undo_redo_group(this: Id, _: Sel) -> Id {
    let known = get_id(this, "undoRedoItemGroup");
    if known != 0 {
        return known;
    }
    let items = collections::array_autoreleased(&[
        system_item(this, "arrow.uturn.backward", "gamebridgeViewerUndo:"),
        system_item(this, "arrow.uturn.forward", "gamebridgeViewerRedo:"),
    ]);
    let made = runtime::send(runtime::class_named("UIBarButtonItemGroup"), "alloc", &[]);
    let group = runtime::send(made, "initWithBarButtonItems:representativeItem:", &[items, 0]);
    property_set_object(this, "undoRedoItemGroup", group);
    counted::release(group);
    group
}

fn undo_manager(viewer: Id) -> Id {
    match get_id(viewer, "document") {
        0 => 0,
        document => runtime::send(document, "undoManager", &[]),
    }
}

extern "C" fn undo(this: Id, _: Sel, _sender: Id) {
    runtime::send(undo_manager(this), "undo", &[]);
}

extern "C" fn redo(this: Id, _: Sel, _sender: Id) {
    runtime::send(undo_manager(this), "redo", &[]);
}

/// Takes the title, the renaming and the undo buttons from the document.
fn update_navigation(viewer: Id) {
    let document = get_id(viewer, "document");
    let item = runtime::send(viewer, "navigationItem", &[]);
    let name = runtime::send(document, "localizedName", &[]);
    runtime::send(item, "setTitle:", &[name]);
    if runtime::responds(document, "navigationItem:didEndRenamingWithTitle:") {
        runtime::send(item, "setRenameDelegate:", &[document]);
    }
    let made = runtime::send(runtime::class_named("UIDocumentProperties"), "alloc", &[]);
    let url = runtime::send(document, "fileURL", &[]);
    let properties = runtime::send(made, "initWithURL:", &[url]);
    runtime::send(item, "setDocumentProperties:", &[properties]);
    counted::release(properties);
    if undo_manager(viewer) != 0 {
        let group = runtime::send(viewer, "undoRedoItemGroup", &[]);
        let groups = collections::array_autoreleased(&[group]);
        runtime::send(item, "setTrailingItemGroups:", &[groups]);
    }
    runtime::send(viewer, "navigationItemDidUpdate", &[]);
}

// ----- The screen -----

extern "C" fn will_appear(this: Id, _: Sel, _animated: bool) {
    show(this);
}

/// Opens the document there is, or shows the launch screen.
fn show(viewer: Id) {
    let view = runtime::send(viewer, "view", &[]);
    if get_id(viewer, "document") == 0 {
        launching::show(viewer, view);
    } else {
        launching::hide(viewer);
        runtime::send(viewer, "openDocumentWithCompletionHandler:", &[0]);
    }
    update_bar(viewer, view);
}

/// A bar of the screen's own, for a viewer no navigation controller holds.
fn update_bar(viewer: Id, view: Id) {
    let needed = get_id(viewer, "document") != 0 && runtime::send(viewer, "navigationController", &[]) == 0;
    let known = get_id(viewer, "ownBar");
    if !needed {
        if known != 0 {
            runtime::send(known, "removeFromSuperview", &[]);
            property_set(viewer, "ownBar", 0);
        }
        return;
    }
    if known != 0 {
        return;
    }
    let bar = new_view_named(
        "UINavigationBar",
        Rect::new(0.0, 0.0, frame_of(view).size.width, BAR_HEIGHT),
    );
    let item = runtime::send(viewer, "navigationItem", &[]);
    let leave = system_item(viewer, "xmark", "gamebridgeViewerClose:");
    runtime::send(item, "setLeftBarButtonItem:", &[leave]);
    runtime::send(bar, "pushNavigationItem:animated:", &[item, 0]);
    runtime::send(view, "addSubview:", &[bar]);
    counted::release(bar);
    property_set(viewer, "ownBar", bar as u64);
    runtime::send(view, "setNeedsLayout", &[]);
}

extern "C" fn close(this: Id, _: Sel, _sender: Id) {
    let document = get_id(this, "document");
    if document != 0 {
        runtime::send(document, "closeWithCompletionHandler:", &[0]);
    }
    runtime::send(this, "setDocument:", &[0]);
}

extern "C" fn will_layout(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let bar = get_id(this, "ownBar");
    if bar != 0 {
        let top = ask::<Insets>(view, "safeAreaInsets").top;
        set_frame(bar, Rect::new(0.0, top, frame_of(view).size.width, BAR_HEIGHT));
        runtime::send(view, "bringSubviewToFront:", &[bar]);
    }
    launching::lay_out(this, view);
}
