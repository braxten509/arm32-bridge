//! `UIDocumentBrowserViewController`: the grid of the app's documents, with its actions and transition.
//!
//! Used by `super`. Uses `super::{actions, block_for, files, grid,
//! owner_of, url_of}`, `controls::helpers`, `core_data`, `graphics`, `screens::views`, `shared` and
//! `apple_objects::runtime`.
//!
//! The app's documents are shown in `grid` under a navigation bar with the app's own items and a button that asks the
//! delegate for a new document. Holding a document offers renaming, deleting and the app's actions.
//!
//! Main parts, in order: `register`, settings, the screen, choosing, and creating.

use super::{actions, block_for, files, grid, owner_of, url_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_id, new_view_named, set_frame, tell, Insets, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::views::load_default_view;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const BROWSER: &str = "UIDocumentBrowserViewController";
const BAR_HEIGHT: f64 = 44.0;
/// How wide a page is for its height, until the program says.
const PAGE_SHAPE: f64 = 2.0 / 3.0;
/// `UIBarButtonSystemItemDone`, `Edit` and `Add`.
const DONE: usize = 0;
const EDIT: usize = 2;
const ADD: usize = 4;

pub(super) fn register() {
    let browser = define_class(BROWSER, "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        browser,
        &[
            ("init", init as usize),
            ("initForOpeningContentTypes:", init_types as usize),
            ("initForOpeningFilesWithContentTypes:", init_types as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("allowedContentTypes", content_types as usize),
            ("recentDocumentsContentTypes", content_types as usize),
            ("contentTypesForRecentlyModified", content_types as usize),
            ("allowsDocumentCreation", allows_creation as usize),
            ("setAllowsDocumentCreation:", set_allows_creation as usize),
            ("allowsPickingMultipleItems", allows_multiple as usize),
            ("setAllowsPickingMultipleItems:", set_allows_multiple as usize),
            ("shouldShowFileExtensions", shows_extensions as usize),
            ("defaultDocumentAspectRatio", aspect as usize),
            ("setDefaultDocumentAspectRatio:", set_aspect as usize),
            ("setShouldShowFileExtensions:", set_shows_extensions as usize),
            ("browserUserInterfaceStyle", style as usize),
            ("setBrowserUserInterfaceStyle:", set_style as usize),
            ("additionalLeadingNavigationBarButtonItems", leading as usize),
            ("setAdditionalLeadingNavigationBarButtonItems:", set_leading as usize),
            ("additionalTrailingNavigationBarButtonItems", trailing as usize),
            ("setAdditionalTrailingNavigationBarButtonItems:", set_trailing as usize),
            ("customActions", custom_actions as usize),
            ("setCustomActions:", set_custom_actions as usize),
            ("localizedCreateDocumentActionTitle", create_title as usize),
            ("setLocalizedCreateDocumentActionTitle:", set_create_title as usize),
            ("activeDocumentCreationIntent", intent as usize),
            ("setActiveDocumentCreationIntent:", set_intent as usize),
            ("loadView", load as usize),
            ("viewWillAppear:", will_appear as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("gamebridgeBrowserCreate:", create as usize),
            ("gamebridgeBrowserSelect:", select as usize),
            ("gamebridgeBrowserDone:", done as usize),
        ],
    );
    grid::register(browser);
    actions::register();
}

// ----- Settings -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set(this, "allowsDocumentCreation", 1);
    this
}

extern "C" fn init_types(this: Id, selector: Sel, types: Id) -> Id {
    let kept = if types == 0 {
        0
    } else {
        runtime::send(types, "copy", &[])
    };
    property_set_object(this, "contentTypes", kept);
    counted::release(kept);
    init(this, selector)
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn content_types(this: Id, _: Sel) -> Id {
    get_id(this, "contentTypes")
}

extern "C" fn allows_creation(this: Id, _: Sel) -> bool {
    get_flag(this, "allowsDocumentCreation", true)
}

extern "C" fn set_allows_creation(this: Id, _: Sel, value: bool) {
    property_set(this, "allowsDocumentCreation", value.into());
    refresh_bar(this);
}

extern "C" fn allows_multiple(this: Id, _: Sel) -> bool {
    get_flag(this, "allowsPickingMultipleItems", false)
}

extern "C" fn set_allows_multiple(this: Id, _: Sel, value: bool) {
    property_set(this, "allowsPickingMultipleItems", value.into());
    refresh_bar(this);
}

extern "C" fn shows_extensions(this: Id, _: Sel) -> bool {
    get_flag(this, "shouldShowFileExtensions", false)
}

extern "C" fn set_shows_extensions(this: Id, _: Sel, value: bool) {
    property_set(this, "shouldShowFileExtensions", value.into());
    reload(this);
}

extern "C" fn style(this: Id, _: Sel) -> usize {
    property_get(this, "browserUserInterfaceStyle").unwrap_or(0) as usize
}

extern "C" fn set_style(this: Id, _: Sel, value: usize) {
    property_set(this, "browserUserInterfaceStyle", value as u64);
    apply_style(this);
}

/// A dark browser is dark whatever the system's look; the others follow it.
fn apply_style(browser: Id) {
    let view = get_id(browser, "ownView");
    if view != 0 {
        // `UIUserInterfaceStyleDark` or unspecified.
        let look = if property_get(browser, "browserUserInterfaceStyle") == Some(2) {
            2
        } else {
            0
        };
        runtime::send(view, "setOverrideUserInterfaceStyle:", &[look]);
    }
}

/// The width of a document's picture for each point of its height.
pub(super) extern "C" fn aspect(this: Id, _: Sel) -> f64 {
    property_get(this, "aspectRatio").map_or(PAGE_SHAPE, f64::from_bits)
}

extern "C" fn set_aspect(this: Id, _: Sel, value: f64) {
    property_set(this, "aspectRatio", value.to_bits());
    reload(this);
}

fn keep_copy(this: Id, key: &'static str, value: Id) {
    let kept = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, key, kept);
    counted::release(kept);
}

extern "C" fn leading(this: Id, _: Sel) -> Id {
    get_id(this, "leadingItems")
}

extern "C" fn set_leading(this: Id, _: Sel, value: Id) {
    keep_copy(this, "leadingItems", value);
    refresh_bar(this);
}

extern "C" fn trailing(this: Id, _: Sel) -> Id {
    get_id(this, "trailingItems")
}

extern "C" fn set_trailing(this: Id, _: Sel, value: Id) {
    keep_copy(this, "trailingItems", value);
    refresh_bar(this);
}

extern "C" fn custom_actions(this: Id, _: Sel) -> Id {
    get_id(this, "customActions")
}

extern "C" fn set_custom_actions(this: Id, _: Sel, value: Id) {
    keep_copy(this, "customActions", value);
}

extern "C" fn create_title(this: Id, _: Sel) -> Id {
    match get_id(this, "createTitle") {
        0 => string::hand_out("Create Document"),
        title => title,
    }
}

extern "C" fn set_create_title(this: Id, _: Sel, value: Id) {
    keep_copy(this, "createTitle", value);
    refresh_bar(this);
}

extern "C" fn intent(this: Id, _: Sel) -> Id {
    get_id(this, "activeIntent")
}

extern "C" fn set_intent(this: Id, _: Sel, value: Id) {
    property_set_object(this, "activeIntent", value);
}

// ----- The screen -----

extern "C" fn load(this: Id, _: Sel) {
    load_default_view(this);
    let view = runtime::send(this, "view", &[]);
    property_set(this, "ownView", view as u64);
    let back = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(view, "setBackgroundColor:", &[back]);
    let size = frame_of(view).size;
    let bar = added(view, "UINavigationBar", Rect::new(0.0, 0.0, size.width, BAR_HEIGHT));
    let item = made("UINavigationItem", "initWithTitle:", &[string::hand_out("Documents")]);
    runtime::send(bar, "pushNavigationItem:animated:", &[item, 0]);
    property_set_object(this, "barItem", item);
    counted::release(item);
    let below = (size.height - BAR_HEIGHT).max(0.0);
    let shown = grid::make(this, view, Rect::new(0.0, BAR_HEIGHT, size.width, below));
    property_set(this, "bar", bar as u64);
    property_set(this, "grid", shown as u64);
    apply_style(this);
    refresh_bar(this);
    reload(this);
}

fn made(class: &str, initializer: &str, arguments: &[usize]) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(object, initializer, arguments)
}

/// Adds a new view to `parent`, which keeps it.
fn added(parent: Id, class: &str, frame: Rect) -> Id {
    let child = new_view_named(class, frame);
    runtime::send(parent, "addSubview:", &[child]);
    counted::release(child);
    child
}

extern "C" fn will_appear(this: Id, _: Sel, _animated: bool) {
    reload(this);
}

extern "C" fn will_layout(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let size = frame_of(view).size;
    // The bar sits under the status bar when the browser fills the screen.
    let top = ask::<Insets>(view, "safeAreaInsets").top;
    let bar = get_id(this, "bar");
    let shown = get_id(this, "grid");
    if bar != 0 && shown != 0 {
        set_frame(bar, Rect::new(0.0, top, size.width, BAR_HEIGHT));
        let below = (size.height - top - BAR_HEIGHT).max(0.0);
        set_frame(shown, Rect::new(0.0, top + BAR_HEIGHT, size.width, below));
    }
}

fn system_button(browser: Id, kind: usize, action: &str) -> Id {
    let initializer = "initWithBarButtonSystemItem:target:action:";
    let arguments = [kind, browser, runtime::sel(action) as usize];
    counted::autorelease(made("UIBarButtonItem", initializer, &arguments))
}

/// Puts the app's items and ours on the bar.
fn refresh_bar(browser: Id) {
    let item = get_id(browser, "barItem");
    if item == 0 {
        return;
    }
    let mut left = collections::array_items(get_id(browser, "leadingItems"));
    let mut right = Vec::new();
    let selecting = get_flag(browser, "selecting", false);
    if selecting {
        right.push(system_button(browser, DONE, "gamebridgeBrowserDone:"));
        // The app's actions that live on the bar work on whatever rows get chosen.
        for action in actions::custom(browser, &[], actions::IN_BAR) {
            right.push(actions::bar_button(browser, action));
        }
    } else {
        if allows_creation(browser, 0) {
            let add = system_button(browser, ADD, "gamebridgeBrowserCreate:");
            let title = runtime::send(browser, "localizedCreateDocumentActionTitle", &[]);
            runtime::send(add, "setAccessibilityLabel:", &[title]);
            right.push(add);
        }
        if allows_multiple(browser, 0) {
            left.insert(0, system_button(browser, EDIT, "gamebridgeBrowserSelect:"));
        }
    }
    right.extend(collections::array_items(get_id(browser, "trailingItems")));
    let left = collections::array_autoreleased(&left);
    let right = collections::array_autoreleased(&right);
    runtime::send(item, "setLeftBarButtonItems:", &[left]);
    runtime::send(item, "setRightBarButtonItems:", &[right]);
}

/// Lists the documents again and keeps the list for the grid.
pub(super) fn reload(browser: Id) {
    let shown = get_id(browser, "grid");
    if shown == 0 {
        return;
    }
    let paths: Vec<Id> = files::listed(browser)
        .iter()
        .map(|path| string::hand_out(path))
        .collect();
    let list = collections::array_from(&paths);
    property_set_object(browser, "paths", list);
    counted::release(list);
    runtime::send(shown, "reloadData", &[]);
}

// ----- Choosing -----

/// Tells the delegate the documents at `paths` were picked.
pub(super) fn pick(browser: Id, paths: &[String]) {
    let urls: Vec<Id> = paths.iter().map(|path| url_of(path)).collect();
    if urls.is_empty() {
        return;
    }
    let urls = collections::array_autoreleased(&urls);
    let delegate = get_id(browser, "delegate");
    let arguments = [browser, urls];
    if tell(delegate, "documentBrowser:didPickDocumentsAtURLs:", &arguments).is_none() {
        tell(delegate, "documentBrowser:didPickDocumentURLs:", &arguments);
    }
}

fn chosen_items(browser: Id) -> Vec<Id> {
    let shown = get_id(browser, "grid");
    collections::array_items(runtime::send(shown, "indexPathsForSelectedItems", &[]))
}

/// The paths of the documents chosen while selecting.
pub(super) fn selected(browser: Id) -> Vec<String> {
    chosen_items(browser)
        .into_iter()
        .filter_map(|path| grid::path_at(browser, path))
        .collect()
}

fn set_selecting(browser: Id, selecting: bool) {
    property_set(browser, "selecting", selecting.into());
    let shown = get_id(browser, "grid");
    for path in chosen_items(browser) {
        runtime::send(shown, "deselectItemAtIndexPath:animated:", &[path, 0]);
    }
    runtime::send(shown, "setAllowsMultipleSelection:", &[selecting.into()]);
    refresh_bar(browser);
}

extern "C" fn select(this: Id, _: Sel, _sender: Id) {
    set_selecting(this, true);
}

extern "C" fn done(this: Id, _: Sel, _sender: Id) {
    let paths = selected(this);
    set_selecting(this, false);
    pick(this, &paths);
}

pub(super) fn stop_selecting(browser: Id) {
    set_selecting(browser, false);
}

// ----- Creating -----

extern "C" fn create(this: Id, _: Sel, _sender: Id) {
    let block = block_for(this, "creationBlock", created as usize);
    let delegate = get_id(this, "delegate");
    tell(
        delegate,
        "documentBrowser:didRequestDocumentCreationWithHandler:",
        &[this, block],
    );
}

/// The handler the delegate answers with the file to take in, and whether to copy or move it.
extern "C" fn created(block: usize, url: Id, mode: usize) {
    // SAFETY: only blocks of `create` reach here.
    let browser = unsafe { owner_of(block) };
    // `UIDocumentBrowserImportModeNone`: the user gave up.
    if url == 0 || mode == 0 {
        return;
    }
    let source = super::path_of(url);
    let delegate = get_id(browser, "delegate");
    match files::bring(&source, &files::documents_folder(), mode) {
        Ok(place) => {
            let place = url_of(&place.to_string_lossy());
            reload(browser);
            let message = "documentBrowser:didImportDocumentAtURL:toDestinationURL:";
            tell(delegate, message, &[browser, url, place]);
        }
        Err(text) => {
            let error = crate::apple::services::extras::error("NSCocoaErrorDomain", 512, &text);
            let message = "documentBrowser:failedToImportDocumentAtURL:error:";
            tell(delegate, message, &[browser, url, error]);
            counted::release(error);
        }
    }
}
