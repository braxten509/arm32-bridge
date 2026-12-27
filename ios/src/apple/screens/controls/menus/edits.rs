//! `UIMenuBuilder`: the object a program's `buildMenuWithBuilder:` changes a tree of menus with.
//!
//! Used by `super::builder`. Uses `core_data::collections`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making a builder, finding an element, splicing, and the builder's methods.

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ROOT: &str = "builtRoot";
const SYSTEM: &str = "builtFor";

pub(super) fn register() {
    let builder = define_class("_UIMenuBuilder", "NSObject", 8);
    methods(
        builder,
        &[
            ("system", system as usize),
            ("menuForIdentifier:", menu_for as usize),
            ("actionForIdentifier:", action_for as usize),
            ("commandForAction:propertyList:", command_for as usize),
            ("replaceMenuForIdentifier:withMenu:", replace_menu as usize),
            (
                "replaceChildrenOfMenuForIdentifier:fromChildrenBlock:",
                replace_children as usize,
            ),
            ("insertSiblingMenu:beforeMenuForIdentifier:", insert_before as usize),
            ("insertSiblingMenu:afterMenuForIdentifier:", insert_after as usize),
            ("insertChildMenu:atStartOfMenuForIdentifier:", insert_first as usize),
            ("insertChildMenu:atEndOfMenuForIdentifier:", insert_last as usize),
            ("removeMenuForIdentifier:", remove_menu as usize),
            ("replaceMenuForIdentifier:withElements:", replace_with_many as usize),
            ("insertElements:beforeMenuForIdentifier:", many_before as usize),
            ("insertElements:afterMenuForIdentifier:", many_after as usize),
            ("insertElements:atStartOfMenuForIdentifier:", many_first as usize),
            ("insertElements:atEndOfMenuForIdentifier:", many_last as usize),
            ("replaceActionForIdentifier:withElements:", replace_action as usize),
            ("insertElements:beforeActionForIdentifier:", before_action as usize),
            ("insertElements:afterActionForIdentifier:", after_action as usize),
            ("removeActionForIdentifier:", remove_action as usize),
            (
                "replaceCommandForAction:propertyList:withElements:",
                replace_command as usize,
            ),
            (
                "insertElements:beforeCommandForAction:propertyList:",
                before_command as usize,
            ),
            (
                "insertElements:afterCommandForAction:propertyList:",
                after_command as usize,
            ),
            ("removeCommandForAction:propertyList:", remove_command as usize),
        ],
    );
}

/// A builder over the tree under `menu`, for `system`; autoreleased.
pub(super) fn builder(system: Id, menu: Id) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("_UIMenuBuilder"));
    property_set_object(made, SYSTEM, system);
    property_set_object(made, ROOT, menu);
    counted::autorelease(made)
}

/// The tree as it is now.
pub(super) fn root(builder: Id) -> Id {
    property_get(builder, ROOT).unwrap_or(0) as Id
}

extern "C" fn system(this: Id, _: Sel) -> Id {
    property_get(this, SYSTEM).unwrap_or(0) as Id
}

// ----- Finding -----

#[derive(Clone, Copy)]
enum Wanted {
    Menu(Id),
    Action(Id),
    Command(usize, Id),
}

fn equal(one: Id, other: Id) -> bool {
    one == other || (one != 0 && other != 0 && runtime::send(one, "isEqual:", &[other]) & 0xFF != 0)
}

impl Wanted {
    fn is(self, element: Id) -> bool {
        let kind = |name: &str| runtime::is_kind_of(element, runtime::class_named(name));
        let identifier = || runtime::send(element, "identifier", &[]);
        match self {
            Wanted::Menu(wanted) => kind("UIMenu") && equal(identifier(), wanted),
            Wanted::Action(wanted) => kind("UIAction") && equal(identifier(), wanted),
            Wanted::Command(action, list) => {
                kind("UICommand")
                    && runtime::send(element, "action", &[]) == action
                    && equal(runtime::send(element, "propertyList", &[]), list)
            }
        }
    }
}

fn children(menu: Id) -> Vec<Id> {
    match runtime::send(menu, "children", &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

fn set_children(menu: Id, list: &[Id]) {
    runtime::send(menu, "setChildren:", &[collections::array_autoreleased(list)]);
}

/// The menu that holds the wanted element below `menu`, and at which place.
fn holder_of(menu: Id, wanted: Wanted) -> Option<(Id, usize)> {
    let list = children(menu);
    if let Some(place) = list.iter().position(|&element| wanted.is(element)) {
        return Some((menu, place));
    }
    let is_menu = runtime::class_named("UIMenu");
    list.into_iter()
        .filter(|&element| runtime::is_kind_of(element, is_menu))
        .find_map(|element| holder_of(element, wanted))
}

fn find(builder: Id, wanted: Wanted) -> Id {
    let root = root(builder);
    if root != 0 && wanted.is(root) {
        return root;
    }
    holder_of(root, wanted).map_or(0, |(menu, place)| children(menu)[place])
}

extern "C" fn menu_for(this: Id, _: Sel, identifier: Id) -> Id {
    find(this, Wanted::Menu(identifier))
}

extern "C" fn action_for(this: Id, _: Sel, identifier: Id) -> Id {
    find(this, Wanted::Action(identifier))
}

extern "C" fn command_for(this: Id, _: Sel, action: usize, list: Id) -> Id {
    find(this, Wanted::Command(action, list))
}

// ----- Splicing -----

#[derive(Clone, Copy)]
enum Place {
    Before,
    Instead,
    After,
}

/// Puts `elements` at, before or after the wanted element; nothing if there is none.
fn splice(builder: Id, wanted: Wanted, place: Place, elements: &[Id]) {
    let root_now = root(builder);
    if root_now != 0 && wanted.is(root_now) {
        if let (Place::Instead, [only]) = (place, elements) {
            property_set_object(builder, ROOT, *only);
        }
        return;
    }
    let Some((menu, at)) = holder_of(root_now, wanted) else {
        return;
    };
    let mut list = children(menu);
    let range = match place {
        Place::Before => at..at,
        Place::Instead => at..at + 1,
        Place::After => at + 1..at + 1,
    };
    list.splice(range, elements.iter().copied());
    set_children(menu, &list);
}

fn add_inside(builder: Id, identifier: Id, at_end: bool, elements: &[Id]) {
    let menu = find(builder, Wanted::Menu(identifier));
    if menu == 0 {
        return;
    }
    let mut list = children(menu);
    let at = if at_end { list.len() } else { 0 };
    list.splice(at..at, elements.iter().copied());
    set_children(menu, &list);
}

fn one(element: Id) -> Vec<Id> {
    Vec::from_iter((element != 0).then_some(element))
}

fn many(list: Id) -> Vec<Id> {
    match list {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

extern "C" fn replace_menu(this: Id, _: Sel, identifier: Id, menu: Id) {
    splice(this, Wanted::Menu(identifier), Place::Instead, &one(menu));
}

extern "C" fn replace_with_many(this: Id, _: Sel, identifier: Id, elements: Id) {
    splice(this, Wanted::Menu(identifier), Place::Instead, &many(elements));
}

extern "C" fn replace_children(this: Id, _: Sel, identifier: Id, block: usize) {
    let menu = find(this, Wanted::Menu(identifier));
    if menu == 0 || block == 0 {
        return;
    }
    // SAFETY: an `NSArray *(^)(NSArray *)`.
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let made = invoke(block, collections::array_autoreleased(&children(menu)));
    set_children(menu, &many(made));
}

extern "C" fn insert_before(this: Id, _: Sel, menu: Id, identifier: Id) {
    splice(this, Wanted::Menu(identifier), Place::Before, &one(menu));
}

extern "C" fn insert_after(this: Id, _: Sel, menu: Id, identifier: Id) {
    splice(this, Wanted::Menu(identifier), Place::After, &one(menu));
}

extern "C" fn insert_first(this: Id, _: Sel, menu: Id, identifier: Id) {
    add_inside(this, identifier, false, &one(menu));
}

extern "C" fn insert_last(this: Id, _: Sel, menu: Id, identifier: Id) {
    add_inside(this, identifier, true, &one(menu));
}

extern "C" fn remove_menu(this: Id, _: Sel, identifier: Id) {
    splice(this, Wanted::Menu(identifier), Place::Instead, &[]);
}

extern "C" fn many_before(this: Id, _: Sel, elements: Id, identifier: Id) {
    splice(this, Wanted::Menu(identifier), Place::Before, &many(elements));
}

extern "C" fn many_after(this: Id, _: Sel, elements: Id, identifier: Id) {
    splice(this, Wanted::Menu(identifier), Place::After, &many(elements));
}

extern "C" fn many_first(this: Id, _: Sel, elements: Id, identifier: Id) {
    add_inside(this, identifier, false, &many(elements));
}

extern "C" fn many_last(this: Id, _: Sel, elements: Id, identifier: Id) {
    add_inside(this, identifier, true, &many(elements));
}

extern "C" fn replace_action(this: Id, _: Sel, identifier: Id, elements: Id) {
    splice(this, Wanted::Action(identifier), Place::Instead, &many(elements));
}

extern "C" fn before_action(this: Id, _: Sel, elements: Id, identifier: Id) {
    splice(this, Wanted::Action(identifier), Place::Before, &many(elements));
}

extern "C" fn after_action(this: Id, _: Sel, elements: Id, identifier: Id) {
    splice(this, Wanted::Action(identifier), Place::After, &many(elements));
}

extern "C" fn remove_action(this: Id, _: Sel, identifier: Id) {
    splice(this, Wanted::Action(identifier), Place::Instead, &[]);
}

extern "C" fn replace_command(this: Id, _: Sel, action: usize, list: Id, elements: Id) {
    splice(this, Wanted::Command(action, list), Place::Instead, &many(elements));
}

extern "C" fn before_command(this: Id, _: Sel, elements: Id, action: usize, list: Id) {
    splice(this, Wanted::Command(action, list), Place::Before, &many(elements));
}

extern "C" fn after_command(this: Id, _: Sel, elements: Id, action: usize, list: Id) {
    splice(this, Wanted::Command(action, list), Place::After, &many(elements));
}

extern "C" fn remove_command(this: Id, _: Sel, action: usize, list: Id) {
    splice(this, Wanted::Command(action, list), Place::Instead, &[]);
}
