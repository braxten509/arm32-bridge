//! Choosing items of a collection view: by a tap, with the delegate asked and told, or by the program.
//!
//! Used by `super::{register, showing}`. Uses `super::{calls, showing, state, view}`, `screens::touch`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the program's own choices, a finger, and editing.

use super::calls::{allows, path_id, path_of, paths_id};
use super::state::{view_for, with};
use super::view::{delegate_of, scroll_to, tell_delegate};
use super::{showing, Category, Element};
use crate::apple::screens::controls::helpers::{get_flag, get_id};
use crate::apple::screens::controls::swipe_actions;
use crate::apple::screens::touch;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const MULTIPLE: &str = "allowsMultipleSelection";
/// The touch that pressed an item.
const FINGER: &str = "pressingTouch";

pub(super) fn register() {
    methods(
        runtime::class_named("UICollectionView"),
        &[
            ("indexPathsForSelectedItems", chosen as usize),
            ("selectItemAtIndexPath:animated:scrollPosition:", choose as usize),
            ("deselectItemAtIndexPath:animated:", leave as usize),
            ("setAllowsSelection:", set_allows as usize),
            ("setAllowsMultipleSelection:", set_allows_multiple as usize),
            ("touchesBegan:withEvent:", began as usize),
            ("touchesMoved:withEvent:", moved as usize),
            ("touchesEnded:withEvent:", ended as usize),
            ("touchesCancelled:withEvent:", cancelled as usize),
            ("isEditing", is_editing as usize),
            ("setEditing:", set_editing as usize),
            ("_chooseFocused:", choose_focused as usize),
        ],
    );
}

fn cell_of(this: Id, path: &[usize]) -> Id {
    view_for(this, &Element::beside(Category::Cell, "", path.to_vec()))
}

fn is_chosen(this: Id, path: &[usize]) -> bool {
    with(this, |state| state.chosen.iter().any(|chosen| chosen == path))
}

/// Shows on a cell that comes on screen whether it is chosen or pressed.
pub(super) fn mark(this: Id, path: &[usize], cell: Id) {
    let (chosen, pressed) = with(this, |state| {
        let chosen = state.chosen.iter().any(|chosen| chosen == path);
        (chosen, state.highlighted.as_deref() == Some(path))
    });
    for (getter, setter, value) in [
        ("isSelected", "setSelected:", chosen),
        ("isHighlighted", "setHighlighted:", pressed),
    ] {
        if runtime::responds(cell, setter) && (runtime::send(cell, getter, &[]) & 0xFF != 0) != value {
            runtime::send(cell, setter, &[usize::from(value)]);
        }
    }
}

// ----- The program's own choices -----

extern "C" fn chosen(this: Id, _: Sel) -> Id {
    paths_id(&with(this, |state| state.chosen.clone()))
}

fn put_chosen(this: Id, path: &[usize], value: bool) {
    with(this, |state| {
        state.chosen.retain(|chosen| chosen != path);
        if value {
            state.chosen.push(path.to_vec());
        }
    });
    let cell = cell_of(this, path);
    if cell != 0 {
        runtime::send(cell, "setSelected:", &[usize::from(value)]);
    }
}

fn leave_all(this: Id, but: Option<&[usize]>) -> Vec<Vec<usize>> {
    let old = with(this, |state| state.chosen.clone());
    let old: Vec<Vec<usize>> = old.into_iter().filter(|old| Some(old.as_slice()) != but).collect();
    for path in &old {
        put_chosen(this, path, false);
    }
    old
}

extern "C" fn choose(this: Id, _: Sel, path: Id, animated: bool, position: usize) {
    if path == 0 {
        leave_all(this, None);
        return;
    }
    let path = path_of(path);
    let (may, many) = ways(this);
    if !may && !many {
        return;
    }
    if !many {
        leave_all(this, Some(&path));
    }
    if !is_chosen(this, &path) {
        put_chosen(this, &path, true);
    }
    if position != 0 {
        scroll_to(this, &path, position, animated);
    }
}

extern "C" fn leave(this: Id, _: Sel, path: Id, _animated: bool) {
    let path = path_of(path);
    if is_chosen(this, &path) {
        put_chosen(this, &path, false);
    }
}

extern "C" fn set_allows(this: Id, _: Sel, value: bool) {
    property_set(this, "allowsSelection", value.into());
    if !value {
        leave_all(this, None);
    }
}

/// With one choice only the last of several stays.
extern "C" fn set_allows_multiple(this: Id, _: Sel, value: bool) {
    property_set(this, MULTIPLE, value.into());
    let last = with(this, |state| state.chosen.last().cloned());
    if !value {
        leave_all(this, last.as_deref());
    }
}

// ----- A finger -----

/// Whether an item may be chosen now, and whether several may.
fn ways(this: Id) -> (bool, bool) {
    match is_editing(this, 0) {
        true => (
            get_flag(this, "allowsSelectionDuringEditing", false),
            get_flag(this, "allowsMultipleSelectionDuringEditing", false),
        ),
        false => (get_flag(this, "allowsSelection", true), get_flag(this, MULTIPLE, false)),
    }
}

fn item_under(this: Id, touch: Id) -> Option<Vec<usize>> {
    showing::item_at(this, touch::location_in(touch, this)).filter(|path| cell_of(this, path) != 0)
}

fn pass_on(this: Id, message: &str, touches: Id, event: Id) {
    let next = runtime::send(this, "nextResponder", &[]);
    if next != 0 {
        runtime::send(next, message, &[touches, event]);
    }
}

/// Shows an item as pressed or no longer pressed, and tells the delegate.
fn press(this: Id, path: Option<Vec<usize>>) {
    let old = with(this, |state| std::mem::replace(&mut state.highlighted, path.clone()));
    if old == path {
        return;
    }
    for (path, value, message) in [
        (old, 0, "collectionView:didUnhighlightItemAtIndexPath:"),
        (path, 1, "collectionView:didHighlightItemAtIndexPath:"),
    ] {
        let Some(path) = path else {
            continue;
        };
        let cell = cell_of(this, &path);
        if cell != 0 {
            runtime::send(cell, "setHighlighted:", &[value]);
        }
        tell_delegate(this, message, &[path_id(&path)]);
    }
}

fn asks(this: Id, message: &str, path: &[usize]) -> bool {
    allows(delegate_of(this), message, &[this, path_id(path)], true)
}

extern "C" fn began(this: Id, _: Sel, touches: Id, event: Id) {
    // A touch beside open actions only closes them.
    if swipe_actions::close_open(this) {
        return;
    }
    let touch = runtime::send(touches, "anyObject", &[]);
    let (may, many) = ways(this);
    let path = match (touch, may || many) {
        (0, _) | (_, false) => None,
        _ => item_under(this, touch),
    };
    match path {
        Some(path) if get_id(this, FINGER) == 0 => {
            if asks(this, "collectionView:shouldHighlightItemAtIndexPath:", &path) {
                property_set_object(this, FINGER, touch);
                press(this, Some(path));
            }
        }
        _ => pass_on(this, "touchesBegan:withEvent:", touches, event),
    }
}

fn is_pressing(this: Id, touches: Id) -> bool {
    let touch = property_get(this, FINGER).unwrap_or(0) as Id;
    touch != 0 && runtime::send(touches, "containsObject:", &[touch]) & 0xFF != 0
}

extern "C" fn moved(this: Id, _: Sel, touches: Id, event: Id) {
    if !is_pressing(this, touches) {
        pass_on(this, "touchesMoved:withEvent:", touches, event);
    }
}

extern "C" fn cancelled(this: Id, _: Sel, touches: Id, event: Id) {
    if !is_pressing(this, touches) {
        pass_on(this, "touchesCancelled:withEvent:", touches, event);
        return;
    }
    property_set_object(this, FINGER, 0);
    press(this, None);
}

extern "C" fn ended(this: Id, _: Sel, touches: Id, event: Id) {
    if !is_pressing(this, touches) {
        pass_on(this, "touchesEnded:withEvent:", touches, event);
        return;
    }
    let touch = get_id(this, FINGER);
    let pressed = with(this, |state| state.highlighted.clone());
    let path = pressed.filter(|path| item_under(this, touch).as_ref() == Some(path));
    property_set_object(this, FINGER, 0);
    match path {
        Some(path) => tap(this, &path),
        None => press(this, None),
    }
}

/// A tap on an item: it is chosen, or left if several may be chosen and it is one of them.
fn tap(this: Id, path: &[usize]) {
    let (_, many) = ways(this);
    if many && is_chosen(this, path) {
        let agreed = asks(this, "collectionView:shouldDeselectItemAtIndexPath:", path);
        press(this, None);
        if agreed {
            put_chosen(this, path, false);
            tell_delegate(this, "collectionView:didDeselectItemAtIndexPath:", &[path_id(path)]);
        }
        return;
    }
    let agreed = asks(this, "collectionView:shouldSelectItemAtIndexPath:", path);
    press(this, None);
    if agreed {
        let left = match many {
            true => Vec::new(),
            false => leave_all(this, Some(path)),
        };
        put_chosen(this, path, true);
        for old in left {
            tell_delegate(this, "collectionView:didDeselectItemAtIndexPath:", &[path_id(&old)]);
        }
        tell_delegate(this, "collectionView:didSelectItemAtIndexPath:", &[path_id(path)]);
    }
    if asks_primary(this, path) {
        let message = "collectionView:performPrimaryActionForItemAtIndexPath:";
        tell_delegate(this, message, &[path_id(path)]);
    }
}

/// Return or a controller's A button on the focused item does what a tap would.
extern "C" fn choose_focused(this: Id, _: Sel, path: Id) {
    tap(this, &path_of(path));
}

/// Outside of editing a tap also does what the item is for, if the delegate has something.
fn asks_primary(this: Id, path: &[usize]) -> bool {
    let usual = !is_editing(this, 0);
    let message = "collectionView:canPerformPrimaryActionForItemAtIndexPath:";
    allows(delegate_of(this), message, &[this, path_id(path)], usual)
}

// ----- Editing -----

extern "C" fn is_editing(this: Id, _: Sel) -> bool {
    get_flag(this, "editing", false)
}

/// Cells look different while items are edited; what was chosen before is left.
extern "C" fn set_editing(this: Id, _: Sel, value: bool) {
    if is_editing(this, 0) == value {
        return;
    }
    swipe_actions::close_open(this);
    leave_all(this, None);
    property_set(this, "editing", value.into());
    let cells = with(this, |state| {
        let shown = state
            .shown
            .iter()
            .filter(|shown| shown.element.category == Category::Cell);
        shown.map(|shown| shown.view).collect::<Vec<Id>>()
    });
    for cell in cells {
        if runtime::responds(cell, "setNeedsUpdateConfiguration") {
            runtime::send(cell, "setNeedsUpdateConfiguration", &[]);
        }
    }
}
