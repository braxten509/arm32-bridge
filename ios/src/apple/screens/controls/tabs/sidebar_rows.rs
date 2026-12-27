//! What the sidebar's panel holds: its header, a row for each tab and action, and editing.
//!
//! Used by `super::sidebar`. Uses `super::{controller, model, saved, sidebar}`, `controls::helpers`,
//! `core_data`, `graphics`, `screens::views`, `shared::{counted, properties}` and `apple_objects::runtime`.
//!
//! Groups are sections under their titles. Editing shows hidden tabs too, with a mark to hide or show
//! those that allow it and arrows to move those of a group that allows reordering.
//!
//! Main parts, in order: the panel, rows, and taps.

use super::sidebar::{item_content, item_for, keep_rows, WIDTH};
use super::{controller, model, saved, selecting};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{colored, frame_of, get_flag, get_id, new_view_named, set_frame, tell};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const TOUCH_UP_INSIDE: usize = 1 << 6;
const TOP: f64 = 44.0;
const ROW: f64 = 44.0;
const SECTION: f64 = 40.0;
const SIDE: f64 = 8.0;
const MARK: f64 = 32.0;
const CHOSEN: [f64; 4] = [0.0, 0.48, 1.0, 0.15];
/// `UITabGroupSidebarAppearanceInline`.
const INLINE_GROUP: u64 = 1;

fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    runtime::send(parent, "addSubview:", &[view]);
    counted::autorelease(view);
    view
}

fn symbol(name: &str) -> Id {
    let name = string::hand_out(name);
    runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name])
}

/// A button that sends `message` to the sidebar.
fn button(parent: Id, frame: Rect, sidebar: Id, message: &str, row: usize) -> Id {
    let view = part(parent, "UIButton", frame);
    property_set(view, "sidebarRow", row as u64);
    let action = [sidebar, runtime::sel(message), TOUCH_UP_INSIDE];
    runtime::send(view, "addTarget:action:forControlEvents:", &action);
    view
}

fn customizable(tabs: &[Id]) -> bool {
    model::every_tab(tabs).into_iter().any(|tab| {
        get_flag(tab, "allowsHiding", false) || (model::is_group(tab) && get_flag(tab, "allowsReordering", false))
    })
}

/// The height of a view the app gave, or of what a configuration makes; puts it at `top`.
fn place_app_view(parent: Id, view: Id, top: f64) -> f64 {
    if view == 0 {
        return 0.0;
    }
    let own = frame_of(view).size.height;
    let height = if own > 0.0 { own } else { ROW };
    runtime::send(parent, "addSubview:", &[view]);
    set_frame(view, Rect::new(0.0, top, WIDTH, height));
    height
}

fn configured(configuration: Id) -> Id {
    match configuration {
        0 => 0,
        settings => runtime::send(settings, "makeContentView", &[]),
    }
}

/// Draws the whole panel.
pub(super) fn draw(sidebar: Id, owner: Id, panel: Id) {
    for child in view_state(panel).subviews.clone() {
        runtime::send(child, "removeFromSuperview", &[]);
    }
    let height = frame_of(panel).size.height;
    let editing = get_flag(sidebar, "editing", false);
    let tabs = controller::tabs_of(owner);

    let hide = button(
        panel,
        Rect::new(WIDTH - 44.0, 4.0, 36.0, 36.0),
        sidebar,
        "gamebridgeHideSidebar:",
        0,
    );
    runtime::send(hide, "setImage:forState:", &[symbol("line.3.horizontal"), 0]);
    if customizable(&tabs) {
        let edit = button(
            panel,
            Rect::new(SIDE, 4.0, 64.0, 36.0),
            sidebar,
            "gamebridgeEditSidebar:",
            0,
        );
        let word = string::hand_out(if editing { "Done" } else { "Edit" });
        runtime::send(edit, "setTitle:forState:", &[word, 0]);
        let tint = runtime::send(edit, "tintColor", &[]);
        runtime::send(edit, "setTitleColor:forState:", &[tint, 0]);
    }
    let mut right = WIDTH - 48.0;
    for item in collections::array_items(get_id(sidebar, "navigationOverflowItems")) {
        right -= 40.0;
        let shown = part(panel, "UIButton", Rect::new(right, 4.0, 36.0, 36.0));
        let image = get_id(item, "image");
        if image != 0 {
            runtime::send(shown, "setImage:forState:", &[image, 0]);
        } else {
            runtime::send(shown, "setTitle:forState:", &[get_id(item, "title"), 0]);
        }
        let target = get_id(item, "target");
        let message = property_get(item, "action").unwrap_or(0) as usize;
        if message != 0 {
            let action = [target, message, TOUCH_UP_INSIDE];
            runtime::send(shown, "addTarget:action:forControlEvents:", &action);
        }
        super::super::menus::give_menu(shown, item);
    }

    let mut top = TOP;
    let header = match get_id(sidebar, "headerView") {
        0 => configured(get_id(sidebar, "headerContentConfiguration")),
        own => own,
    };
    top += place_app_view(panel, header, top);
    let mut bottom = 0.0;
    let below = get_id(sidebar, "bottomBarView");
    if below != 0 {
        let own = frame_of(below).size.height;
        bottom = if own > 0.0 { own } else { ROW };
        place_app_view(panel, below, height - bottom);
    }

    let room = Rect::new(0.0, top, WIDTH, (height - top - bottom).max(0.0));
    let scroll = part(panel, "UIScrollView", room);
    let mut list = List {
        sidebar,
        owner,
        scroll,
        editing,
        top: 0.0,
        rows: Vec::new(),
    };
    for tab in tabs {
        list.add(tab, 0);
    }
    let footer = match get_id(sidebar, "footerView") {
        0 => configured(get_id(sidebar, "footerContentConfiguration")),
        own => own,
    };
    list.top += place_app_view(scroll, footer, list.top);
    keep_rows(sidebar, &list.rows);
    let content = Size {
        width: WIDTH,
        height: list.top,
    };
    send_struct(scroll, "setContentSize:", content);
}

// ----- Rows -----

struct List {
    sidebar: Id,
    owner: Id,
    scroll: Id,
    editing: bool,
    top: f64,
    rows: Vec<Id>,
}

impl List {
    fn add(&mut self, tab: Id, depth: usize) {
        let hidden = model::hidden(tab);
        if hidden && !self.editing {
            return;
        }
        let item = item_for(self.sidebar, self.owner, "tab", tab);
        if !model::is_group(tab) {
            self.row(item, tab, depth, false);
            return;
        }
        if property_get(tab, "sidebarAppearance") != Some(INLINE_GROUP) {
            self.row(item, tab, depth, true);
        }
        for child in model::children_of(tab) {
            self.add(child, depth + 1);
        }
        for action in collections::array_items(get_id(tab, "sidebarActions")) {
            let item = item_for(self.sidebar, self.owner, "action", action);
            self.row(item, 0, depth + 1, false);
        }
    }

    fn row(&mut self, item: Id, tab: Id, depth: usize, is_header: bool) {
        let index = self.rows.len();
        self.rows.push(item);
        let tall = if is_header { SECTION } else { ROW };
        let indent = SIDE + 12.0 * depth.saturating_sub(1) as f64;
        let frame = Rect::new(indent, self.top, WIDTH - indent - SIDE, tall);
        self.top += tall;
        let row = part(self.scroll, "UIView", frame);
        let selected = tab != 0 && get_id(self.owner, "selectedTab") == tab;
        property_set(item, "selected", selected.into());
        let inside = Rect::new(0.0, 0.0, frame.size.width, tall);
        self.row_background(item, row, inside, selected);
        if is_header && get_id(item, "contentConfiguration") == 0 {
            let class = runtime::class_named("UIListContentConfiguration");
            let header = runtime::send(class, "sidebarHeaderConfiguration", &[]);
            runtime::send(header, "setText:", &[get_id(tab, "title")]);
            property_set_object(item, "contentConfiguration", header);
        }
        let marked = self.editing && tab != 0;
        let lead = if marked { MARK } else { 0.0 };
        let content = configured(item_content(item, 0 as Sel));
        if content != 0 {
            runtime::send(row, "addSubview:", &[content]);
            let place = Rect::new(lead, 0.0, frame.size.width - lead, tall);
            set_frame(content, place);
            runtime::send(content, "setUserInteractionEnabled:", &[0]);
        }
        self.badge(tab, row, frame.size.width, tall);
        button(row, inside, self.sidebar, "gamebridgeRowTapped:", index);
        if marked {
            self.edit_marks(tab, row, frame.size.width, index);
        }
        if tab != 0 && model::hidden(tab) {
            send_struct(row, "setAlpha:", 0.4f64);
        }
    }

    fn row_background(&self, item: Id, row: Id, inside: Rect, selected: bool) {
        let own = get_id(item, "backgroundConfiguration");
        if own != 0 {
            let back = super::super::configurations::background_view::made(own, inside);
            runtime::send(row, "addSubview:", &[back]);
            counted::autorelease(back);
        } else if selected {
            let back = part(row, "UIView", inside);
            runtime::send(back, "setBackgroundColor:", &[colored(CHOSEN)]);
            send_struct(runtime::send(back, "layer", &[]), "setCornerRadius:", 10.0f64);
        }
    }

    fn badge(&self, tab: Id, row: Id, width: f64, tall: f64) {
        let value = if tab == 0 { 0 } else { get_id(tab, "badgeValue") };
        if value == 0 {
            return;
        }
        let label = part(row, "UILabel", Rect::new(width - 64.0, 0.0, 52.0, tall));
        let color = runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]);
        runtime::send(label, "setTextColor:", &[color]);
        runtime::send(label, "setTextAlignment:", &[2]);
        runtime::send(label, "setText:", &[value]);
    }

    fn edit_marks(&self, tab: Id, row: Id, width: f64, index: usize) {
        if get_flag(tab, "allowsHiding", false) {
            let frame = Rect::new(0.0, 6.0, MARK, MARK);
            let mark = button(row, frame, self.sidebar, "gamebridgeToggleTab:", index);
            let name = if model::hidden(tab) { "plus" } else { "checkmark" };
            runtime::send(mark, "setImage:forState:", &[symbol(name), 0]);
        }
        let group = get_id(tab, "parent");
        if group != 0 && get_flag(group, "allowsReordering", false) {
            let up = button(
                row,
                Rect::new(width - 64.0, 6.0, 30.0, MARK),
                self.sidebar,
                "gamebridgeMoveTabUp:",
                index,
            );
            runtime::send(up, "setImage:forState:", &[symbol("chevron.up"), 0]);
            let frame = Rect::new(width - 32.0, 6.0, 30.0, MARK);
            let down = button(row, frame, self.sidebar, "gamebridgeMoveTabDown:", index);
            runtime::send(down, "setImage:forState:", &[symbol("chevron.down"), 0]);
        }
    }
}

// ----- Taps -----

fn row_item(sidebar: Id, sender: Id) -> Id {
    let index = property_get(sender, "sidebarRow").unwrap_or(0) as usize;
    let rows = collections::array_items(get_id(sidebar, "rows"));
    rows.get(index).copied().unwrap_or(0)
}

pub(super) extern "C" fn row_tapped(this: Id, _: Sel, sender: Id) {
    let item = row_item(this, sender);
    if item == 0 {
        return;
    }
    let owner = get_id(this, "owner");
    let action = get_id(item, "action");
    if action != 0 {
        if runtime::responds(action, "performWithSender:target:") {
            runtime::send(action, "performWithSender:target:", &[0, 0]);
        }
        return;
    }
    let tab = get_id(item, "tab");
    // A group's title opens it only when the group has a screen of its own.
    let has_screen =
        !model::is_group(tab) || get_id(tab, "provider") != 0 || get_id(tab, "managingNavigationController") != 0;
    if tab != 0 && has_screen {
        selecting::choose_tab(owner, tab);
    }
}

pub(super) extern "C" fn edit_tapped(this: Id, _: Sel, _sender: Id) {
    let owner = get_id(this, "owner");
    let editing = !get_flag(this, "editing", false);
    property_set(this, "editing", editing.into());
    let message = match editing {
        true => "tabBarControllerWillBeginEditing:",
        false => "tabBarControllerDidEndEditing:",
    };
    tell(get_id(owner, "delegate"), message, &[owner]);
    controller::refresh(owner);
}

pub(super) extern "C" fn toggle_tapped(this: Id, _: Sel, sender: Id) {
    let tab = get_id(row_item(this, sender), "tab");
    if tab != 0 {
        let hidden = model::hidden(tab);
        runtime::send(tab, "setHidden:", &[usize::from(!hidden)]);
        saved::save(get_id(this, "owner"));
    }
}

/// Moves a tab one place among its group's children.
fn step(this: Id, sender: Id, by: isize) {
    let tab = get_id(row_item(this, sender), "tab");
    let group = if tab == 0 { 0 } else { get_id(tab, "parent") };
    if group == 0 {
        return;
    }
    let mut list = model::children_of(group);
    let Some(index) = list.iter().position(|&one| one == tab) else {
        return;
    };
    let Some(other) = index.checked_add_signed(by).filter(|&other| other < list.len()) else {
        return;
    };
    list.swap(index, other);
    let names: Vec<Id> = list.iter().map(|&one| get_id(one, "identifier")).collect();
    let array = collections::array_autoreleased(&names);
    runtime::send(group, "setDisplayOrderIdentifiers:", &[array]);
    let owner = get_id(this, "owner");
    let arguments = [owner, group];
    tell(
        get_id(owner, "delegate"),
        "tabBarController:displayOrderDidChangeForGroup:",
        &arguments,
    );
    saved::save(owner);
}

pub(super) extern "C" fn up_tapped(this: Id, _: Sel, sender: Id) {
    step(this, sender, -1);
}

pub(super) extern "C" fn down_tapped(this: Id, _: Sel, sender: Id) {
    step(this, sender, 1);
}
