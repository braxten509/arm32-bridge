//! Copying, cutting, pasting and selecting in text fields and text views, and the bar that offers it.
//!
//! Used by `super::{register, edit_menu}`, `controls::text_kit` and `screens::typing`. Uses `super::edit_bar`,
//! `screens::typing` for selections, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, commands, what can be done now, `suggested`, and `offer`.

use std::ops::Range;

use super::edit_bar;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{frame_of, get_flag};
use crate::apple::screens::controls::text_kit::word_around;
use crate::apple::screens::controls::{find, formatting, text_drag};
use crate::apple::screens::touch::view_to_window;
use crate::apple::screens::typing;
use crate::apple::screens::views::{convert_rect, window_of};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// A command's title and the message it sends.
pub(super) type Command = (String, Sel);

/// What the system itself offers, in its order.
const OWN: [(&str, &str); 7] = [
    ("cut:", "Cut"),
    ("copy:", "Copy"),
    ("paste:", "Paste"),
    ("delete:", "Delete"),
    ("select:", "Select"),
    ("selectAll:", "Select All"),
    ("_showTextFormatting:", "Format"),
];

pub(super) fn register() {
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("copy:", copy as usize),
                ("cut:", cut as usize),
                ("paste:", paste as usize),
                ("delete:", delete as usize),
                ("select:", select as usize),
                ("canPerformAction:withSender:", can_perform as usize),
            ],
        );
    }
}

fn units_of(text: Id) -> Vec<u16> {
    string::units(runtime::send(text, "text", &[])).to_vec()
}

fn is_field(text: Id) -> bool {
    runtime::is_kind_of(text, runtime::class_named("UITextField"))
}

fn is_editable(text: Id) -> bool {
    get_flag(text, "editable", true)
}

fn is_secret(text: Id) -> bool {
    get_flag(text, "secureTextEntry", false)
}

fn board() -> Id {
    runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[])
}

// ----- Commands -----

extern "C" fn copy(this: Id, _: Sel, _sender: Id) {
    let units = units_of(this);
    let chosen = typing::selection(this, &units);
    if !chosen.is_empty() && !is_secret(this) {
        let text = string::hand_out(&String::from_utf16_lossy(&units[chosen]));
        runtime::send(board(), "setString:", &[text]);
    }
}

extern "C" fn cut(this: Id, selector: Sel, sender: Id) {
    if is_editable(this) && !is_secret(this) {
        copy(this, selector, sender);
        if is_smart(this) {
            take_space_too(this);
        }
        delete(this, selector, sender);
    }
}

/// With a whole word one of the spaces beside it goes too, so that no two are left.
fn take_space_too(text: Id) {
    const SPACE: u16 = 0x20;
    let units = units_of(text);
    let chosen = typing::selection(text, &units);
    let is_space = |at: Option<usize>| at.is_none_or(|at| units.get(at).is_none_or(|&unit| unit == SPACE));
    let (before, after) = (chosen.start.checked_sub(1), chosen.end);
    let begins_word = units.get(chosen.start).is_some_and(|&unit| unit != SPACE);
    if !chosen.is_empty() && begins_word && is_space(before) && after < units.len() && is_space(Some(after)) {
        typing::store_selection(text, chosen.start..after + 1);
    }
}

extern "C" fn paste(this: Id, _: Sel, _sender: Id) {
    // A paste delegate shapes what arrives, so it takes the clipboard's items itself.
    if text_drag::paste_through_delegate(this) {
        return;
    }
    let text = runtime::send(board(), "string", &[]);
    if text != 0 && is_editable(this) {
        let text = with_spaces(this, &string::get(text));
        runtime::send(this, "insertText:", &[string::hand_out(&text)]);
    }
}

fn is_smart(text: Id) -> bool {
    const NEVER: usize = 1;
    !runtime::responds(text, "smartInsertDeleteType") || runtime::send(text, "smartInsertDeleteType", &[]) != NEVER
}

/// What comes between two words gets a space on each side where it would touch one.
fn with_spaces(text: Id, pasted: &str) -> String {
    let units = units_of(text);
    let chosen = typing::selection(text, &units);
    let is_word = |unit: Option<&u16>| {
        let letter = unit.and_then(|&unit| char::from_u32(unit.into()));
        letter.is_some_and(char::is_alphanumeric)
    };
    let starts = pasted.chars().next().is_some_and(char::is_alphanumeric);
    let ends = pasted.chars().next_back().is_some_and(char::is_alphanumeric);
    let before = chosen.start.checked_sub(1).and_then(|at| units.get(at));
    let smart = is_smart(text) && chosen.is_empty();
    let first = if smart && starts && is_word(before) { " " } else { "" };
    let last = if smart && ends && is_word(units.get(chosen.end)) {
        " "
    } else {
        ""
    };
    format!("{first}{pasted}{last}")
}

extern "C" fn delete(this: Id, _: Sel, _sender: Id) {
    if is_editable(this) && !typing::selection(this, &units_of(this)).is_empty() {
        runtime::send(this, "deleteBackward", &[]);
    }
}

/// Takes the word at the caret, and offers what can be done with it.
extern "C" fn select(this: Id, _: Sel, _sender: Id) {
    let units = units_of(this);
    let caret = typing::selection(this, &units).start;
    typing::store_selection(this, word_around(&units, caret));
    offer(this);
}

// ----- What can be done now -----

extern "C" fn can_perform(this: Id, _: Sel, action: Sel, _sender: Id) -> bool {
    let units = units_of(this);
    let chosen = typing::selection(this, &units);
    let (editable, secret) = (is_editable(this), is_secret(this));
    let name = runtime::lock().sel_name(action);
    match name.as_str() {
        "copy:" => !chosen.is_empty() && !secret,
        "cut:" => !chosen.is_empty() && !secret && editable,
        "delete:" => false,
        "paste:" => editable && runtime::send(board(), "hasStrings", &[]) & 0xFF != 0,
        "select:" => chosen.is_empty() && !units.is_empty(),
        "selectAll:" if is_field(this) => !units.is_empty() && chosen.is_empty(),
        "selectAll:" => !units.is_empty() && chosen != (0..units.len()),
        "find:" | "findNext:" | "findPrevious:" => find::is_enabled(this),
        "findAndReplace:" => find::is_enabled(this) && editable,
        "_showTextFormatting:" => formatting::may_format(this) && !chosen.is_empty(),
        "toggleBoldface:" | "toggleItalics:" | "toggleUnderline:" | "increaseSize:" | "decreaseSize:" => {
            formatting::may_format(this)
        }
        "alignLeft:" | "alignCenter:" | "alignRight:" | "alignJustified:" => formatting::may_format(this),
        "useSelectionForFind:" => find::is_enabled(this) && !chosen.is_empty(),
        _ => runtime::imp_for(this, action).is_some(),
    }
}

/// The system's commands that something in the responder's chain can do now, and the program's own.
pub(super) fn suggested(responder: Id, own: &[Command]) -> Vec<Id> {
    let can = |action: Sel| {
        runtime::responds(responder, "targetForAction:withSender:")
            && runtime::send(responder, "targetForAction:withSender:", &[action, 0]) != 0
    };
    let system = OWN.iter().map(|(name, title)| (title.to_string(), runtime::sel(name)));
    system
        .chain(own.iter().cloned())
        .filter(|(_, action)| *action != 0 && can(*action))
        .map(|(title, action)| {
            runtime::send(
                runtime::class_named("UICommand"),
                "commandWithTitle:image:action:propertyList:",
                &[string::hand_out(&title), 0, action, 0],
            )
        })
        .collect()
}

pub(super) fn menu_with(elements: &[Id]) -> Id {
    runtime::send(
        runtime::class_named("UIMenu"),
        "menuWithTitle:children:",
        &[string::hand_out(""), collections::array_from(elements)],
    )
}

// ----- The bar -----

/// Shows the bar above what is selected in a text, or above the caret.
pub(crate) fn offer(text: Id) {
    let units = units_of(text);
    let chosen = typing::selection(text, &units);
    let place = convert_rect(view_to_window(text), place_of(text, &chosen));
    let mut commands = suggested(text, &[]);
    let delegate = runtime::send(text, "delegate", &[]);
    let names = [
        "textView:editMenuForTextInRange:suggestedActions:",
        "textField:editMenuForCharactersInRange:suggestedActions:",
    ];
    for name in names {
        if delegate != 0 && runtime::responds(delegate, name) {
            let list = collections::array_from(&commands);
            let menu = runtime::send(delegate, name, &[text, chosen.start, chosen.len(), list]);
            if menu != 0 {
                commands = collections::array_items(runtime::send(menu, "children", &[]));
            }
        }
    }
    let menu = super::builder::context_menu(menu_with(&commands), text);
    edit_bar::show(menu, text, window_of(text), place, Box::new(|| {}));
}

pub(crate) fn is_offered() -> bool {
    edit_bar::is_open()
}

/// Where the selection is in the text's own view; a field shows its text in one line.
fn place_of(text: Id, chosen: &Range<usize>) -> Rect {
    let name = "firstRectForRange:";
    let selector = runtime::sel(name);
    let range = runtime::send(text, "selectedTextRange", &[]);
    let whole = {
        let size = frame_of(text).size;
        Rect::new(0.0, 0.0, size.width, size.height)
    };
    let is_view = runtime::is_kind_of(text, runtime::class_named("UITextView"));
    let Some(imp) = runtime::imp_for(text, selector).filter(|_| is_view && range != 0) else {
        return whole;
    };
    if chosen.is_empty() {
        let selector = runtime::sel("caretRectForPosition:");
        let position = runtime::send(range, "start", &[]);
        if let Some(imp) = runtime::imp_for(text, selector) {
            let ask: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(imp) };
            return ask(text, selector, position);
        }
    }
    let ask: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(imp) };
    ask(text, selector, range)
}
