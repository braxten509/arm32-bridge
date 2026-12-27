//! Rearranging a tab bar: the screen over it that offers the items, and the places that take them.
//!
//! Used by `super::bar`. Uses `super::{bar, bar_drawing, controller}`, `controls::helpers`,
//! `core_data`, `screens::views`, `shared::{counted, object, properties}` and `apple_objects::runtime`.
//!
//! The user taps an item and then the place in the bar it should take. A controller's screens are put in the
//! bar's order when the editing ends.
//!
//! Main parts, in order: `register`, beginning and ending, the screen, and taps.

use super::{bar, bar_drawing, controller};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{colored, frame_of, get_id, new_view_named, tell};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const TOUCH_UP_INSIDE: usize = 1 << 6;
const COLUMNS: usize = 4;
const CELL: f64 = 72.0;
const HEADER: f64 = 56.0;
const PICKED: [f64; 4] = [0.0, 0.48, 1.0, 0.18];

pub(super) fn register() {
    methods(
        runtime::class_named("UITabBar"),
        &[
            ("gamebridgeCandidateTapped:", candidate_tapped as usize),
            ("gamebridgeCustomizingDone:", done_tapped as usize),
        ],
    );
}

pub(super) extern "C" fn is_customizing(this: Id, _: Sel) -> bool {
    get_id(this, "customizingScreen") != 0
}

/// Tells the delegates of the bar and of its controller.
fn tell_both(tabs: Id, of_bar: &str, of_controller: &str, items: Id, changed: Option<bool>) {
    let mut arguments = vec![tabs, items];
    arguments.extend(changed.map(usize::from));
    tell(get_id(tabs, "delegate"), of_bar, &arguments);
    let owner = get_id(tabs, "owningTabBarController");
    if owner != 0 {
        arguments[0] = owner;
        arguments[1] = collections::array_autoreleased(&controller::list_of(owner));
        tell(get_id(owner, "delegate"), of_controller, &arguments);
    }
}

pub(super) extern "C" fn begin(this: Id, _: Sel, items: Id) {
    let container = view_state(this).superview;
    if get_id(this, "customizingScreen") != 0 || container == 0 {
        return;
    }
    tell_both(
        this,
        "tabBar:willBeginCustomizingItems:",
        "tabBarController:willBeginCustomizingViewControllers:",
        items,
        None,
    );
    property_set_object(this, "candidates", items);
    property_set_object(this, "itemsBefore", get_id(this, "items"));
    property_set(this, "picked", u64::MAX);
    let place = Rect::new(0.0, 0.0, frame_of(container).size.width, frame_of(this).origin.y);
    let screen = new_view_named("UIView", place);
    let white = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(screen, "setBackgroundColor:", &[white]);
    runtime::send(container, "addSubview:", &[screen]);
    property_set_object(this, "customizingScreen", screen);
    counted::release(screen);
    draw_screen(this);
    let delegate = get_id(this, "delegate");
    tell(delegate, "tabBar:didBeginCustomizingItems:", &[this, items]);
}

pub(super) extern "C" fn end(this: Id, _: Sel, _animated: u8) -> bool {
    let screen = get_id(this, "customizingScreen");
    if screen == 0 {
        return false;
    }
    let items = bar::items_of(this);
    let changed = items != collections::array_items(get_id(this, "itemsBefore"));
    let array = get_id(this, "items");
    tell_both(
        this,
        "tabBar:willEndCustomizingItems:changed:",
        "tabBarController:willEndCustomizingViewControllers:changed:",
        array,
        Some(changed),
    );
    runtime::send(screen, "removeFromSuperview", &[]);
    property_set_object(this, "customizingScreen", 0);
    let owner = get_id(this, "owningTabBarController");
    if owner != 0 && changed {
        // The screens follow their items; those without one keep their order after them.
        let mut list = controller::list_of(owner);
        list.sort_by_key(|&shown| {
            let item = runtime::send(shown, "tabBarItem", &[]);
            items.iter().position(|&one| one == item).unwrap_or(items.len())
        });
        let ordered = collections::array_autoreleased(&list);
        runtime::send(owner, "setViewControllers:", &[ordered]);
    }
    tell_both(
        this,
        "tabBar:didEndCustomizingItems:changed:",
        "tabBarController:didEndCustomizingViewControllers:changed:",
        get_id(this, "items"),
        Some(changed),
    );
    changed
}

// ----- The screen -----

fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    runtime::send(parent, "addSubview:", &[view]);
    counted::autorelease(view);
    view
}

fn words(parent: Id, frame: Rect, text: Id) {
    let label = part(parent, "UILabel", frame);
    runtime::send(label, "setText:", &[text]);
    runtime::send(label, "setTextAlignment:", &[1]);
}

fn draw_screen(tabs: Id) {
    let screen = get_id(tabs, "customizingScreen");
    for child in view_state(screen).subviews.clone() {
        runtime::send(child, "removeFromSuperview", &[]);
    }
    let width = frame_of(screen).size.width;
    words(screen, Rect::new(0.0, 12.0, width, 32.0), string::hand_out("Tabs"));
    let done = part(screen, "UIButton", Rect::new(width - 72.0, 12.0, 64.0, 32.0));
    runtime::send(done, "setTitle:forState:", &[string::hand_out("Done"), 0]);
    let tint = runtime::send(done, "tintColor", &[]);
    runtime::send(done, "setTitleColor:forState:", &[tint, 0]);
    let action = [tabs, runtime::sel("gamebridgeCustomizingDone:"), TOUCH_UP_INSIDE];
    runtime::send(done, "addTarget:action:forControlEvents:", &action);

    let picked = property_get(tabs, "picked").unwrap_or(u64::MAX);
    let wide = width / COLUMNS as f64;
    let candidates = collections::array_items(get_id(tabs, "candidates"));
    for (index, item) in candidates.into_iter().enumerate() {
        let x = (index % COLUMNS) as f64 * wide;
        let y = HEADER + (index / COLUMNS) as f64 * CELL;
        let cell = part(screen, "UIView", Rect::new(x, y, wide, CELL));
        if index as u64 == picked {
            runtime::send(cell, "setBackgroundColor:", &[colored(PICKED)]);
        }
        let picture = part(cell, "UIImageView", Rect::new((wide - 28.0) / 2.0, 10.0, 28.0, 28.0));
        runtime::send(picture, "setContentMode:", &[1]);
        runtime::send(picture, "setImage:", &[get_id(item, "image")]);
        words(cell, Rect::new(0.0, 42.0, wide, 20.0), get_id(item, "title"));
        let tap = part(cell, "UIButton", Rect::new(0.0, 0.0, wide, CELL));
        property_set(tap, "candidateIndex", index as u64);
        let action = [tabs, runtime::sel("gamebridgeCandidateTapped:"), TOUCH_UP_INSIDE];
        runtime::send(tap, "addTarget:action:forControlEvents:", &action);
    }
}

// ----- Taps -----

extern "C" fn candidate_tapped(this: Id, _: Sel, sender: Id) {
    property_set(
        this,
        "picked",
        property_get(sender, "candidateIndex").unwrap_or(u64::MAX),
    );
    draw_screen(this);
}

extern "C" fn done_tapped(this: Id, selector: Sel, _sender: Id) {
    end(this, selector, 1);
}

/// Gives the bar's place `slot` to the picked item.
pub(super) fn slot_tapped(tabs: Id, slot: usize) {
    let picked = property_get(tabs, "picked").unwrap_or(u64::MAX);
    let candidates = collections::array_items(get_id(tabs, "candidates"));
    let Some(&item) = usize::try_from(picked).ok().and_then(|index| candidates.get(index)) else {
        return;
    };
    let shown = bar_drawing::shown_items(tabs);
    let mut list = bar::items_of(tabs);
    let is_more = shown.get(slot).is_some_and(|&one| one == get_id(tabs, "moreItem"));
    if slot >= list.len() || is_more {
        return;
    }
    match list.iter().position(|&one| one == item) {
        Some(from) => list.swap(from, slot),
        None => list[slot] = item,
    }
    bar::keep_items(tabs, &list);
    property_set(tabs, "picked", u64::MAX);
    bar_drawing::draw(tabs);
    draw_screen(tabs);
}
