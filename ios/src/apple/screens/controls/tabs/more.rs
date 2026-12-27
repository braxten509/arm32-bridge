//! The "More" screen of a phone's tab bar: a list of the screens without a place in the bar.
//!
//! Used by `super::controller`. Uses `super::{controller, model}`, `controls::helpers`,
//! `core_data::{collections, string}`, `shared::{counted, object, properties}` and `apple_objects::runtime`.
//!
//! A chosen screen is pushed onto the "More" navigation controller; one that is a navigation controller
//! itself takes the tab bar controller's screen instead. "Edit" rearranges the bar.
//!
//! Main parts, in order: `register`, showing the list, its rows, and editing.

use super::{controller, selecting};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_id, new_object};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const LIST: &str = "_UIMoreListController";
/// `UITableViewCellAccessoryDisclosureIndicator`.
const DISCLOSURE: usize = 1;
/// `UIBarButtonSystemItemEdit`.
const EDIT: usize = 2;

pub(super) fn register() {
    let list = define_class(LIST, "UITableViewController", 8);
    methods(
        list,
        &[
            ("tableView:numberOfRowsInSection:", count as usize),
            ("tableView:cellForRowAtIndexPath:", cell as usize),
            ("tableView:didSelectRowAtIndexPath:", chosen as usize),
            ("gamebridgeEditTabs:", edit as usize),
        ],
    );
}

/// Shows the list of everything from place `places` on.
pub(super) fn show(owner: Id, places: usize) {
    let navigation = controller::more_of(owner);
    let mut list = get_id(navigation, "moreList");
    if list == 0 {
        list = new_object(LIST);
        property_set_object(navigation, "moreList", list);
        counted::release(list);
        runtime::send(list, "setTitle:", &[string::hand_out("More")]);
    }
    property_set(list, "owner", owner as u64);
    property_set(list, "places", places as u64);
    let item = runtime::send(list, "navigationItem", &[]);
    // Only screens of the older kind can be moved into the bar.
    let button = match controller::tabs_of(owner).is_empty() {
        true => {
            let made = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
            let edit = runtime::sel("gamebridgeEditTabs:");
            let made = runtime::send(made, "initWithBarButtonSystemItem:target:action:", &[EDIT, list, edit]);
            counted::autorelease(made)
        }
        false => 0,
    };
    runtime::send(item, "setRightBarButtonItem:", &[button]);
    let stack = collections::array_autoreleased(&[list]);
    runtime::send(navigation, "setViewControllers:", &[stack]);
    if get_id(navigation, "parentController") != owner {
        property_set(navigation, "tabBarController", owner as u64);
        runtime::send(owner, "addChildViewController:", &[navigation]);
        runtime::send(navigation, "didMoveToParentViewController:", &[owner]);
    }
    let table = runtime::send(list, "tableView", &[]);
    runtime::send(table, "reloadData", &[]);
}

/// The tabs or controllers the list offers.
fn rest(list: Id) -> Vec<Id> {
    let owner = get_id(list, "owner");
    let places = property_get(list, "places").unwrap_or(0) as usize;
    let all = match controller::tabs_of(owner) {
        tabs if tabs.is_empty() => controller::list_of(owner),
        _ => controller::bar_tabs(owner),
    };
    all.into_iter().skip(places).collect()
}

extern "C" fn count(this: Id, _: Sel, _table: Id, _section: isize) -> isize {
    rest(this).len() as isize
}

extern "C" fn cell(this: Id, _: Sel, _table: Id, path: Id) -> Id {
    let row = runtime::send(path, "row", &[]);
    let made = runtime::send(runtime::class_named("UITableViewCell"), "alloc", &[]);
    let made = runtime::send(made, "initWithStyle:reuseIdentifier:", &[0, 0]);
    let Some(&shown) = rest(this).get(row) else {
        return counted::autorelease(made);
    };
    // A tab has its own title and picture, a controller its bar item's.
    let source = match runtime::responds(shown, "tabBarItem") {
        true => runtime::send(shown, "tabBarItem", &[]),
        false => shown,
    };
    let label = runtime::send(made, "textLabel", &[]);
    runtime::send(label, "setText:", &[runtime::send(source, "title", &[])]);
    let picture = runtime::send(made, "imageView", &[]);
    runtime::send(picture, "setImage:", &[runtime::send(source, "image", &[])]);
    runtime::send(made, "setAccessoryType:", &[DISCLOSURE]);
    counted::autorelease(made)
}

extern "C" fn chosen(this: Id, _: Sel, table: Id, path: Id) {
    runtime::send(table, "deselectRowAtIndexPath:animated:", &[path, 1]);
    let row = runtime::send(path, "row", &[]);
    let Some(&picked) = rest(this).get(row) else {
        return;
    };
    let owner = get_id(this, "owner");
    let is_tab = !controller::tabs_of(owner).is_empty();
    let shown = match is_tab {
        true => super::model::controller_of(picked),
        false => picked,
    };
    if shown == 0 {
        return;
    }
    let class = runtime::class_named("UINavigationController");
    let navigates = runtime::send(shown, "isKindOfClass:", &[class]) & 0xFF != 0;
    if navigates {
        // A navigation controller cannot be pushed: it takes the screen.
        if is_tab {
            selecting::choose_tab(owner, picked);
        } else {
            runtime::send(owner, "setSelectedViewController:", &[shown]);
        }
        return;
    }
    if is_tab {
        property_set_object(owner, "selectedTab", picked);
    }
    let navigation = controller::more_of(owner);
    runtime::send(navigation, "pushViewController:animated:", &[shown, 1]);
}

extern "C" fn edit(this: Id, _: Sel, _sender: Id) {
    let owner = get_id(this, "owner");
    let bar = controller::tab_bar_of(owner);
    let items: Vec<Id> = controller::list_of(owner)
        .iter()
        .map(|&shown| runtime::send(shown, "tabBarItem", &[]))
        .collect();
    let array = collections::array_autoreleased(&items);
    runtime::send(bar, "beginCustomizingItems:", &[array]);
}
