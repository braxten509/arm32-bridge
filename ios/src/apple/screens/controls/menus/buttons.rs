//! Menus that open from buttons, other controls and bar items: with a touch, or with a long press beside an action.
//!
//! Used by `super::register`, `controls::control` (which tells of each event) and `controls::bar_layout`. Uses
//! `super::{context, elements, showing}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, a control's interaction, `control_event`, a button's menu, and bar items.

use super::elements::{self, Entry};
use super::{context, showing};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{frame_of, get_flag, get_id};
use crate::apple::screens::touch::location_in;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

// `UIControlEvents`
const TOUCH_DOWN: usize = 1;
const TOUCH_DRAG: usize = 0b11_1100;
const TOUCH_UP: usize = 0b1100_0000;
const MENU_OPENED: usize = 1 << 14;

const INTERACTION: &str = "contextMenuInteraction";
const OPENS_AT_ONCE: &str = "showsMenuAsPrimaryAction";
const ENABLED: &str = "contextMenuInteractionEnabled";
const FOLLOWS_CHOICE: &str = "changesSelectionAsPrimaryAction";

pub(super) fn register() {
    methods(
        runtime::class_named("UIControl"),
        &[
            (INTERACTION, interaction as usize),
            ("isContextMenuInteractionEnabled", is_enabled as usize),
            ("contextMenuInteractionEnabled", is_enabled as usize),
            ("setContextMenuInteractionEnabled:", set_enabled as usize),
            (OPENS_AT_ONCE, opens_at_once as usize),
            ("setShowsMenuAsPrimaryAction:", set_opens_at_once as usize),
            (
                "contextMenuInteraction:configurationForMenuAtLocation:",
                no_configuration as usize,
            ),
            ("menuAttachmentPointForConfiguration:", attachment as usize),
            ("performPrimaryAction", perform_primary as usize),
        ],
    );
    methods(
        runtime::class_named("UIButton"),
        &[
            ("menu", menu as usize),
            ("setMenu:", set_menu as usize),
            (FOLLOWS_CHOICE, follows_choice as usize),
            ("setChangesSelectionAsPrimaryAction:", set_follows_choice as usize),
            (
                "contextMenuInteraction:configurationForMenuAtLocation:",
                menu_configuration as usize,
            ),
        ],
    );
    register_bar_items();
}

// ----- A control's interaction -----

/// A button always has one, another control only while it is enabled.
extern "C" fn interaction(this: Id, _: Sel) -> Id {
    if get_id(this, INTERACTION) == 0 && runtime::is_kind_of(this, runtime::class_named("UIButton")) {
        make_interaction(this);
    }
    get_id(this, INTERACTION)
}

fn make_interaction(this: Id) {
    let made = runtime::send(runtime::class_named("UIContextMenuInteraction"), "alloc", &[]);
    let made = runtime::send(made, "initWithDelegate:", &[this]);
    property_set_object(this, INTERACTION, made);
    counted::release(made);
}

extern "C" fn is_enabled(this: Id, _: Sel) -> bool {
    get_flag(this, ENABLED, false)
}

/// The control's own interaction asks the control for its menu.
extern "C" fn set_enabled(this: Id, selector: Sel, enabled: bool) {
    if is_enabled(this, selector) == enabled {
        return;
    }
    property_set(this, ENABLED, enabled.into());
    if enabled {
        if get_id(this, INTERACTION) == 0 {
            make_interaction(this);
        }
        runtime::send(this, "addInteraction:", &[get_id(this, INTERACTION)]);
    } else {
        runtime::send(this, "removeInteraction:", &[get_id(this, INTERACTION)]);
    }
}

extern "C" fn opens_at_once(this: Id, _: Sel) -> bool {
    get_flag(this, OPENS_AT_ONCE, false)
}

extern "C" fn set_opens_at_once(this: Id, _: Sel, value: bool) {
    property_set(this, OPENS_AT_ONCE, value.into());
}

extern "C" fn no_configuration(_: Id, _: Sel, _interaction: Id, _place: Point) -> Id {
    0
}

/// Just below the control's lower left corner.
extern "C" fn attachment(this: Id, _: Sel, _configuration: Id) -> Point {
    let size = frame_of(this).size;
    Point {
        x: 0.0,
        y: size.height + 4.0,
    }
}

/// What a tap would do: open the menu, or send the primary action.
extern "C" fn perform_primary(this: Id, selector: Sel) {
    if opens_at_once(this, selector) && is_enabled(this, selector) {
        open(this, None);
    } else {
        const PRIMARY: usize = 1 << 13;
        const TOUCH_UP_INSIDE: usize = 1 << 6;
        runtime::send(this, "sendActionsForControlEvents:", &[PRIMARY | TOUCH_UP_INSIDE]);
    }
}

fn open(control: Id, finger: Option<Point>) -> bool {
    let opened = context::open(get_id(control, INTERACTION), Point::default(), finger);
    if opened {
        runtime::send(control, "sendActionsForControlEvents:", &[MENU_OPENED]);
    }
    opened
}

/// Hears of a control's events before its targets do; true if the menu takes them.
pub(crate) fn control_event(control: Id, events: usize, event: Id) -> bool {
    if property_get(control, OPENS_AT_ONCE) != Some(1) || property_get(control, ENABLED) != Some(1) {
        return false;
    }
    let touch = match event {
        0 => 0,
        event => runtime::send(runtime::send(event, "allTouches", &[]), "anyObject", &[]),
    };
    if touch == 0 {
        return false;
    }
    let finger = location_in(touch, 0);
    if events & TOUCH_DOWN != 0 {
        return open(control, Some(finger));
    }
    if !showing::is_open_for(control) {
        return false;
    }
    if events & TOUCH_DRAG != 0 {
        showing::finger_moved(finger);
    } else if events & TOUCH_UP != 0 {
        showing::finger_lifted(finger);
    }
    true
}

// ----- A button's menu -----

extern "C" fn menu(this: Id, _: Sel) -> Id {
    get_id(this, "menu")
}

extern "C" fn set_menu(this: Id, _: Sel, menu: Id) {
    let copy = if menu == 0 { 0 } else { runtime::send(menu, "copy", &[]) };
    property_set_object(this, "menu", copy);
    counted::release(copy);
    runtime::send(this, "setContextMenuInteractionEnabled:", &[usize::from(menu != 0)]);
    show_choice(this);
}

extern "C" fn follows_choice(this: Id, _: Sel) -> bool {
    get_flag(this, FOLLOWS_CHOICE, false)
}

extern "C" fn set_follows_choice(this: Id, _: Sel, value: bool) {
    property_set(this, FOLLOWS_CHOICE, value.into());
    show_choice(this);
}

/// A button that follows its menu's choice shows the chosen element's title and picture, the first one's at the start.
fn show_choice(button: Id) {
    let menu = get_id(button, "menu");
    if menu == 0 || !get_flag(button, FOLLOWS_CHOICE, false) {
        return;
    }
    let chosen = elements::chosen_in(menu);
    if chosen != 0 {
        elements::choose_only(menu, chosen);
        let (title, image) = (runtime::send(chosen, "title", &[]), runtime::send(chosen, "image", &[]));
        runtime::send(button, "setTitle:forState:", &[title, 0]);
        runtime::send(button, "setImage:forState:", &[image, 0]);
    }
}

/// Hears which element of a button's menu was chosen, after it has run.
pub(super) fn chosen(source: Id, entry: &Entry) {
    if property_get(source, FOLLOWS_CHOICE) == Some(1) {
        elements::choose_only(get_id(source, "menu"), entry.element);
        show_choice(source);
    }
}

extern "C" fn menu_configuration(this: Id, _: Sel, _interaction: Id, _place: Point) -> Id {
    let menu = get_id(this, "menu");
    if menu == 0 {
        return 0;
    }
    let class = runtime::class_named("UIContextMenuConfiguration");
    let configuration = runtime::send(
        class,
        "configurationWithIdentifier:previewProvider:actionProvider:",
        &[0, 0, 0],
    );
    let order = runtime::send(this, "preferredMenuElementOrder", &[]);
    runtime::send(configuration, "setPreferredMenuElementOrder:", &[order]);
    property_set_object(configuration, context::READY_MENU, menu);
    configuration
}

// ----- Bar items -----

/// Each way to make an item, with the places of its title, picture, system item, target, action, primary action, menu.
fn register_bar_items() {
    let item = runtime::class_named("UIBarButtonItem");
    methods(
        item,
        &[
            ("menu", item_menu as usize),
            ("setMenu:", item_set_menu as usize),
            ("primaryAction", item_primary as usize),
            ("setPrimaryAction:", item_set_primary as usize),
            ("initWithPrimaryAction:", item_with_primary as usize),
            ("initWithPrimaryAction:menu:", item_with_primary_and_menu as usize),
            ("initWithTitle:menu:", item_with_title as usize),
            ("initWithImage:menu:", item_with_image as usize),
            ("initWithTitle:image:target:action:menu:", item_with_everything as usize),
            ("initWithBarButtonSystemItem:primaryAction:", item_with_system as usize),
            ("initWithBarButtonSystemItem:menu:", item_with_system_menu as usize),
            (
                "initWithBarButtonSystemItem:primaryAction:menu:",
                item_with_system_and_menu as usize,
            ),
        ],
    );
}

extern "C" fn item_menu(this: Id, _: Sel) -> Id {
    get_id(this, "menu")
}

extern "C" fn item_set_menu(this: Id, _: Sel, menu: Id) {
    let copy = if menu == 0 { 0 } else { runtime::send(menu, "copy", &[]) };
    property_set_object(this, "menu", copy);
    counted::release(copy);
}

extern "C" fn item_primary(this: Id, _: Sel) -> Id {
    get_id(this, "primaryAction")
}

/// The item takes over the action's title and picture; its button runs the action.
extern "C" fn item_set_primary(this: Id, _: Sel, action: Id) {
    property_set_object(this, "primaryAction", action);
    if action == 0 {
        return;
    }
    if property_get(this, "systemItem").is_none() {
        runtime::send(this, "setTitle:", &[runtime::send(action, "title", &[])]);
        runtime::send(this, "setImage:", &[runtime::send(action, "image", &[])]);
    }
}

fn made(this: Id, primary: Id, menu: Id) -> Id {
    let this = runtime::send(this, "init", &[]);
    finish(this, primary, menu)
}

fn finish(this: Id, primary: Id, menu: Id) -> Id {
    if primary != 0 {
        runtime::send(this, "setPrimaryAction:", &[primary]);
    }
    runtime::send(this, "setMenu:", &[menu]);
    this
}

extern "C" fn item_with_primary(this: Id, _: Sel, action: Id) -> Id {
    made(this, action, 0)
}

extern "C" fn item_with_primary_and_menu(this: Id, _: Sel, action: Id, menu: Id) -> Id {
    made(this, action, menu)
}

extern "C" fn item_with_title(this: Id, selector: Sel, title: Id, menu: Id) -> Id {
    item_with_everything(this, selector, title, 0, 0, 0, menu)
}

extern "C" fn item_with_image(this: Id, selector: Sel, image: Id, menu: Id) -> Id {
    item_with_everything(this, selector, 0, image, 0, 0, menu)
}

extern "C" fn item_with_everything(this: Id, _: Sel, title: Id, image: Id, target: Id, action: Sel, menu: Id) -> Id {
    let this = runtime::send(this, "initWithTitle:style:target:action:", &[title, 0, target, action]);
    if image != 0 {
        runtime::send(this, "setImage:", &[image]);
    }
    finish(this, 0, menu)
}

extern "C" fn item_with_system(this: Id, selector: Sel, system: isize, action: Id) -> Id {
    item_with_system_and_menu(this, selector, system, action, 0)
}

extern "C" fn item_with_system_menu(this: Id, selector: Sel, system: isize, menu: Id) -> Id {
    item_with_system_and_menu(this, selector, system, 0, menu)
}

extern "C" fn item_with_system_and_menu(this: Id, _: Sel, system: isize, action: Id, menu: Id) -> Id {
    let name = "initWithBarButtonSystemItem:target:action:";
    let this = runtime::send(this, name, &[system as usize, 0, 0]);
    finish(this, action, menu)
}

/// Gives a bar's button the action and menu of its item.
///
/// The menu opens at once if the item does nothing else, else with a long press.
pub(crate) fn give_menu(button: Id, item: Id) {
    const TOUCH_UP_INSIDE: usize = 1 << 6;
    let (menu, primary) = (get_id(item, "menu"), get_id(item, "primaryAction"));
    if primary != 0 {
        runtime::send(button, "addAction:forControlEvents:", &[primary, TOUCH_UP_INSIDE]);
    }
    if menu == 0 {
        return;
    }
    let has_action = primary != 0 || property_get(item, "action").unwrap_or(0) != 0;
    runtime::send(button, "setMenu:", &[menu]);
    let order = property_get(item, "preferredMenuElementOrder").unwrap_or(0) as usize;
    runtime::send(button, "setPreferredMenuElementOrder:", &[order]);
    runtime::send(button, "setShowsMenuAsPrimaryAction:", &[usize::from(!has_action)]);
}
