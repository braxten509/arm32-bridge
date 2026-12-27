//! Menus of table rows and collection items: the list asks its delegate, and lifts the row's cell.
//!
//! Used by `super::register`. Uses `super::context` through the list's own interaction, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the names of the questions, `register`, the menu, previews, and coming and going.

use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{get_id, tell};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INTERACTION: &str = "contextMenuInteraction";
/// The row whose menu is open.
const PATH: &str = "menuPath";

/// What a kind of list calls its questions to the delegate.
struct Names {
    path_at: &'static str,
    cell_at: &'static str,
    /// The menu of one row, and the newer one of several items or none.
    menu: &'static str,
    menu_of_many: &'static str,
    /// Previews by the row, and older ones by the configuration alone; first for the menu's coming, then its going.
    previews: [[&'static str; 2]; 2],
    follow: &'static str,
    comes: &'static str,
    goes: &'static str,
}

const TABLE: Names = Names {
    path_at: "indexPathForRowAtPoint:",
    cell_at: "cellForRowAtIndexPath:",
    menu: "tableView:contextMenuConfigurationForRowAtIndexPath:point:",
    menu_of_many: "",
    previews: [
        ["", "tableView:previewForHighlightingContextMenuWithConfiguration:"],
        ["", "tableView:previewForDismissingContextMenuWithConfiguration:"],
    ],
    follow: "tableView:willPerformPreviewActionForMenuWithConfiguration:animator:",
    comes: "tableView:willDisplayContextMenuWithConfiguration:animator:",
    goes: "tableView:willEndContextMenuInteractionWithConfiguration:animator:",
};

const COLLECTION: Names = Names {
    path_at: "indexPathForItemAtPoint:",
    cell_at: "cellForItemAtIndexPath:",
    menu: "collectionView:contextMenuConfigurationForItemAtIndexPath:point:",
    menu_of_many: "collectionView:contextMenuConfigurationForItemsAtIndexPaths:point:",
    previews: [
        [
            "collectionView:contextMenuConfiguration:highlightPreviewForItemAtIndexPath:",
            "collectionView:previewForHighlightingContextMenuWithConfiguration:",
        ],
        [
            "collectionView:contextMenuConfiguration:dismissalPreviewForItemAtIndexPath:",
            "collectionView:previewForDismissingContextMenuWithConfiguration:",
        ],
    ],
    follow: "collectionView:willPerformPreviewActionForMenuWithConfiguration:animator:",
    comes: "collectionView:willDisplayContextMenuWithConfiguration:animator:",
    goes: "collectionView:willEndContextMenuInteractionWithConfiguration:animator:",
};

pub(super) fn register() {
    for class in ["UITableView", "UICollectionView"] {
        methods(
            runtime::class_named(class),
            &[
                (INTERACTION, interaction as usize),
                ("setDelegate:", set_delegate as usize),
                (
                    "contextMenuInteraction:configurationForMenuAtLocation:",
                    configuration as usize,
                ),
                (
                    "contextMenuInteraction:previewForHighlightingMenuWithConfiguration:",
                    preview_coming as usize,
                ),
                (
                    "contextMenuInteraction:previewForDismissingMenuWithConfiguration:",
                    preview_going as usize,
                ),
                (
                    "contextMenuInteraction:willPerformPreviewActionForMenuWithConfiguration:animator:",
                    followed as usize,
                ),
                (
                    "contextMenuInteraction:willDisplayMenuForConfiguration:animator:",
                    comes as usize,
                ),
                (
                    "contextMenuInteraction:willEndForConfiguration:animator:",
                    goes as usize,
                ),
            ],
        );
    }
}

fn names(list: Id) -> &'static Names {
    match runtime::is_kind_of(list, runtime::class_named("UITableView")) {
        true => &TABLE,
        false => &COLLECTION,
    }
}

fn delegate(list: Id) -> Id {
    runtime::send(list, "delegate", &[])
}

extern "C" fn interaction(this: Id, _: Sel) -> Id {
    get_id(this, INTERACTION)
}

/// A list listens for long presses only when its delegate has menus.
extern "C" fn set_delegate(this: Id, selector: Sel, delegate: Id) {
    let parent: Class = runtime::class_named("UIScrollView");
    let set = runtime::lock().lookup(parent, selector);
    if let Some(imp) = set {
        let set: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(imp) };
        set(this, selector, delegate);
    }
    let names = names(this);
    let has_menus = [names.menu, names.menu_of_many]
        .into_iter()
        .any(|name| delegate != 0 && !name.is_empty() && runtime::responds(delegate, name));
    let known = get_id(this, INTERACTION);
    if has_menus && known == 0 {
        let made = runtime::send(runtime::class_named("UIContextMenuInteraction"), "alloc", &[]);
        let made = runtime::send(made, "initWithDelegate:", &[this]);
        property_set_object(this, INTERACTION, made);
        runtime::send(this, "addInteraction:", &[made]);
        counted::release(made);
    } else if !has_menus && known != 0 {
        runtime::send(this, "removeInteraction:", &[known]);
        property_set_object(this, INTERACTION, 0);
    }
}

// ----- The menu -----

extern "C" fn configuration(this: Id, _: Sel, _interaction: Id, point: Point) -> Id {
    let (names, delegate) = (names(this), delegate(this));
    let path = path_at(this, names, point);
    property_set_object(this, PATH, path);
    if !names.menu_of_many.is_empty() && runtime::responds(delegate, names.menu_of_many) {
        let paths: Vec<Id> = Some(path).into_iter().filter(|&path| path != 0).collect();
        let answer = ask(
            delegate,
            names.menu_of_many,
            this,
            collections::array_from(&paths),
            point,
        );
        if answer != 0 {
            return answer;
        }
    }
    match path {
        0 => 0,
        path => ask(delegate, names.menu, this, path, point),
    }
}

fn path_at(list: Id, names: &Names, point: Point) -> Id {
    let selector = runtime::sel(names.path_at);
    let Some(imp) = runtime::imp_for(list, selector) else {
        return 0;
    };
    let find: extern "C" fn(Id, Sel, Point) -> Id = unsafe { std::mem::transmute(imp) };
    find(list, selector, point)
}

fn ask(delegate: Id, name: &str, list: Id, what: Id, point: Point) -> Id {
    if delegate == 0 || !runtime::responds(delegate, name) {
        return 0;
    }
    let selector = runtime::sel(name);
    let Some(imp) = runtime::imp_to_tell(delegate, selector) else {
        return 0;
    };
    let ask: extern "C" fn(Id, Sel, Id, Id, Point) -> Id = unsafe { std::mem::transmute(imp) };
    ask(delegate, selector, list, what, point)
}

// ----- Previews -----

extern "C" fn preview_coming(this: Id, _: Sel, _interaction: Id, configuration: Id) -> Id {
    preview(this, configuration, 0)
}

extern "C" fn preview_going(this: Id, _: Sel, _interaction: Id, configuration: Id) -> Id {
    preview(this, configuration, 1)
}

/// The delegate's own preview, or the row's cell as it is.
fn preview(list: Id, configuration: Id, moment: usize) -> Id {
    let (names, delegate, path) = (names(list), delegate(list), get_id(list, PATH));
    let [newer, older] = names.previews[moment];
    let told = match newer {
        "" => None,
        newer => tell(delegate, newer, &[list, configuration, path]),
    };
    let told = told.or_else(|| tell(delegate, older, &[list, configuration]));
    match told {
        Some(preview) if preview != 0 => preview,
        _ => match runtime::send(list, names.cell_at, &[path]) {
            0 => 0,
            cell => {
                let made = runtime::send(runtime::class_named("UITargetedPreview"), "alloc", &[]);
                counted::autorelease(runtime::send(made, "initWithView:", &[cell]))
            }
        },
    }
}

// ----- Coming and going -----

extern "C" fn followed(this: Id, _: Sel, _interaction: Id, configuration: Id, animator: Id) {
    tell(delegate(this), names(this).follow, &[this, configuration, animator]);
}

extern "C" fn comes(this: Id, _: Sel, _interaction: Id, configuration: Id, animator: Id) {
    tell(delegate(this), names(this).comes, &[this, configuration, animator]);
}

extern "C" fn goes(this: Id, _: Sel, _interaction: Id, configuration: Id, animator: Id) {
    tell(delegate(this), names(this).goes, &[this, configuration, animator]);
}
