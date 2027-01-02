//! `UIAlertView` and `UIActionSheet` button model, variadic initializers, presentation, and actions.
//!
//! Used by `super::register`, sibling `alert_drawing` (`with_buttons`,
//! `alert_update_first_other`), and alert unit tests (`Buttons`, `alert_presented`,
//! `alert_dismissed`).
//!
//! Uses `super::{alert_drawing, helpers}`, `core_data::{collections, run_loop, string}`,
//! `graphics::geometry`, `shared::{object, properties}`, `apple_objects::runtime`, and
//! `apple_system::libc::variadic`.
//!
//! Main parts, in order: animation constants and button table, `Buttons` model, variadic
//! initializers, `register`, sibling helpers, and show/dismiss/action Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::alert_drawing::{self, alert_draw};
use super::helpers::{
    call_rect, class_is, copied, get_flag, get_id, new_view_named, super_init_frame, tell, text_of, view_class,
};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::{allows_cross_shape, view_state};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Duration in seconds of alert presentation and dismissal transitions.
const ALERT_ANIMATION: f64 = 0.3;
const STYLE_SECURE_INPUT: isize = 1;
const STYLE_PLAIN_INPUT: isize = 2;
const STYLE_LOGIN_AND_PASSWORD: isize = 3;

static BUTTONS: Mutex<Option<HashMap<Id, Buttons>>> = Mutex::new(None);

/// Buttons of a `UIAlertView` or `UIActionSheet`, tracking UIKit's special indices (`-1` if absent).
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Buttons {
    pub titles: Vec<String>,
    pub cancel: isize,
    pub destructive: isize,
    pub first_other: isize,
}

impl Buttons {
    fn empty() -> Buttons {
        Buttons {
            titles: Vec::new(),
            cancel: -1,
            destructive: -1,
            first_other: -1,
        }
    }

    /// Builds `UIAlertView` buttons: cancel first, followed by other buttons.
    pub fn alert(cancel: Option<String>, others: Vec<String>) -> Buttons {
        let mut buttons = Buttons::empty();
        if let Some(cancel) = cancel {
            buttons.cancel = 0;
            buttons.titles.push(cancel);
        }
        buttons.add_first(others);
        buttons
    }

    /// Builds `UIActionSheet` buttons: destructive first, then others, then cancel last.
    pub fn sheet(destructive: Option<String>, cancel: Option<String>, others: Vec<String>) -> Buttons {
        let mut buttons = Buttons::empty();
        if let Some(destructive) = destructive {
            buttons.destructive = 0;
            buttons.titles.push(destructive);
        }
        buttons.add_first(others);
        if let Some(cancel) = cancel {
            buttons.cancel = buttons.titles.len() as isize;
            buttons.titles.push(cancel);
        }
        buttons
    }

    /// Adds the "other" buttons an alert is made with. As on Apple, only these have a first one.
    fn add_first(&mut self, others: Vec<String>) {
        if !others.is_empty() {
            self.first_other = self.titles.len() as isize;
        }
        self.titles.extend(others);
    }

    /// Appends `title` and returns its button index.
    pub fn add(&mut self, title: String) -> isize {
        let index = self.titles.len() as isize;
        self.titles.push(title);
        index
    }

    /// The button Return presses, as on Apple: the only one besides cancel, or none if there are more.
    /// The cancel button is pressed when no other can be.
    pub(super) fn pressed_by_return(&self, enabled: impl Fn(usize) -> bool) -> Option<usize> {
        let cancel = usize::try_from(self.cancel).ok();
        let mut others = (0..self.titles.len()).filter(|&index| Some(index) != cancel && enabled(index));
        match (others.next(), others.next()) {
            (None, _) => cancel,
            (only, None) => only,
            _ => None,
        }
    }
}

crate::apple_system::libc::variadic!(ios_alert_init_with_buttons, 7, ios_alert_init_with_buttons_impl);
crate::apple_system::libc::variadic!(ios_sheet_init_with_buttons, 7, ios_sheet_init_with_buttons_impl);

/// Registers `UIAlertView` and `UIActionSheet` classes and all their Objective-C methods.
pub(super) fn register() {
    let alert = view_class("UIAlertView", "UIView");
    let alert_common: &[(&str, usize)] = &[
        ("initWithFrame:", alert_init_with_frame as usize),
        ("title", alert_title as usize),
        ("setTitle:", alert_set_title as usize),
        ("delegate", alert_delegate as usize),
        ("setDelegate:", alert_set_delegate as usize),
        ("isVisible", alert_visible as usize),
        ("addButtonWithTitle:", alert_add_button as usize),
        ("numberOfButtons", alert_number_of_buttons as usize),
        ("buttonTitleAtIndex:", alert_button_title as usize),
        ("cancelButtonIndex", alert_cancel_index as usize),
        ("setCancelButtonIndex:", alert_set_cancel_index as usize),
        ("firstOtherButtonIndex", alert_first_other_index as usize),
        ("dismissWithClickedButtonIndex:animated:", alert_dismiss as usize),
        ("gamebridgeAlertButton:", alert_button_tapped as usize),
        ("gamebridgeAlertTextChanged:", alert_text_changed as usize),
        ("gamebridgeAlertReturn:", alert_return as usize),
        ("layoutSubviews", alert_layout_subviews as usize),
    ];
    methods(alert, alert_common);
    methods(
        alert,
        &[
            (
                "initWithTitle:message:delegate:cancelButtonTitle:otherButtonTitles:",
                ios_alert_init_with_buttons as usize,
            ),
            ("message", alert_message as usize),
            ("setMessage:", alert_set_message as usize),
            ("alertViewStyle", alert_style as usize),
            ("setAlertViewStyle:", alert_set_style as usize),
            ("textFieldAtIndex:", alert_text_field as usize),
            ("show", alert_show as usize),
        ],
    );
    let _ = alert_set_visible_unused;

    let sheet = view_class("UIActionSheet", "UIView");
    methods(sheet, alert_common);
    methods(
        sheet,
        &[
            (
                "initWithTitle:delegate:cancelButtonTitle:destructiveButtonTitle:otherButtonTitles:",
                ios_sheet_init_with_buttons as usize,
            ),
            ("destructiveButtonIndex", sheet_destructive_index as usize),
            ("setDestructiveButtonIndex:", sheet_set_destructive_index as usize),
            ("actionSheetStyle", sheet_style as usize),
            ("setActionSheetStyle:", sheet_set_style as usize),
            ("showInView:", sheet_show_in as usize),
            ("showFromToolbar:", sheet_show_in as usize),
            ("showFromTabBar:", sheet_show_in as usize),
            ("showFromRect:inView:animated:", sheet_show_from_rect as usize),
            ("showFromBarButtonItem:animated:", sheet_show_from_item as usize),
        ],
    );
}

/// Runs `function` against the `Buttons` record stored for `this`.
pub(super) fn with_buttons<Result>(this: Id, function: impl FnOnce(&mut Buttons) -> Result) -> Result {
    let mut all = BUTTONS.lock().unwrap();
    function(
        all.get_or_insert_with(HashMap::new)
            .entry(this)
            .or_insert_with(Buttons::empty),
    )
}

/// Queries `alertViewShouldEnableFirstOtherButton:` and updates the shown button's enabled state.
pub(super) fn alert_update_first_other(this: Id) {
    let first = with_buttons(this, |buttons| buttons.first_other);
    let Some(&button) = collections::array_items(get_id(this, "shownButtons"))
        .get(first.max(0) as usize)
        .filter(|_| first >= 0)
    else {
        return;
    };
    let enable = tell(
        get_id(this, "delegate"),
        "alertViewShouldEnableFirstOtherButton:",
        &[this],
    )
    .is_none_or(|answer| answer & 0xFF != 0);
    runtime::send(button, "setEnabled:", &[enable as usize]);
}

/// Fires `didPresentAlertView:` or `didPresentActionSheet:` if `presentation` is still current.
pub(super) fn alert_presented(this: Id, presentation: u64) {
    if property_get(this, "presentations") != Some(presentation) {
        return;
    }
    let did = if class_is(this, "UIActionSheet") {
        "didPresentActionSheet:"
    } else {
        "didPresentAlertView:"
    };
    tell(get_id(this, "delegate"), did, &[this]);
}

/// Fires `didDismissWithButtonIndex:` on the alert or action sheet delegate.
pub(super) fn alert_dismissed(this: Id, index: isize) {
    let did = if class_is(this, "UIActionSheet") {
        "actionSheet:didDismissWithButtonIndex:"
    } else {
        "alertView:didDismissWithButtonIndex:"
    };
    tell(get_id(this, "delegate"), did, &[this, index as usize]);
}

define_property!(alert_title, alert_set_title, "title", id, 0);
define_property!(alert_message, alert_set_message, "message", id, 0);
define_property!(alert_delegate, alert_set_delegate, "delegate", assign, 0);
define_property!(alert_visible, alert_set_visible_unused, "visible", bool, false);
define_property!(alert_style, alert_set_style_raw, "alertViewStyle", isize, 0);
define_property!(sheet_style, sheet_set_style, "actionSheetStyle", isize, -1);

fn nil_terminated(first: Id, varargs: *const u64) -> Vec<String> {
    let mut list = Vec::new();
    if first == 0 {
        return list;
    }
    list.push(text_of(first));
    let mut index = 0;
    loop {
        let item = unsafe { *varargs.add(index) } as Id;
        if item == 0 {
            break;
        }
        list.push(text_of(item));
        index += 1;
    }
    list
}

fn optional_text(object: Id) -> Option<String> {
    if object == 0 {
        None
    } else {
        Some(text_of(object))
    }
}

extern "C" fn alert_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    with_buttons(this, |_| ());
    this
}

#[no_mangle]
extern "C" fn ios_alert_init_with_buttons_impl(
    this: Id,
    _: Sel,
    title: Id,
    message: Id,
    delegate: Id,
    cancel: Id,
    first: Id,
    varargs: *const u64,
) -> Id {
    let this = call_rect(this, "initWithFrame:", Rect::default());
    property_set(this, "title", copied(title) as u64);
    property_set(this, "message", copied(message) as u64);
    property_set(this, "delegate", delegate as u64);
    let buttons = Buttons::alert(optional_text(cancel), nil_terminated(first, varargs));
    BUTTONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(this, buttons);
    this
}

#[no_mangle]
extern "C" fn ios_sheet_init_with_buttons_impl(
    this: Id,
    _: Sel,
    title: Id,
    delegate: Id,
    cancel: Id,
    destructive: Id,
    first: Id,
    varargs: *const u64,
) -> Id {
    let this = call_rect(this, "initWithFrame:", Rect::default());
    property_set(this, "title", copied(title) as u64);
    property_set(this, "delegate", delegate as u64);
    let buttons = Buttons::sheet(
        optional_text(destructive),
        optional_text(cancel),
        nil_terminated(first, varargs),
    );
    BUTTONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(this, buttons);
    this
}

extern "C" fn alert_add_button(this: Id, _: Sel, title: Id) -> isize {
    with_buttons(this, |buttons| buttons.add(text_of(title)))
}

extern "C" fn alert_number_of_buttons(this: Id, _: Sel) -> isize {
    with_buttons(this, |buttons| buttons.titles.len() as isize)
}

extern "C" fn alert_button_title(this: Id, _: Sel, index: isize) -> Id {
    match with_buttons(this, |buttons| {
        buttons
            .titles
            .get(index.max(0) as usize)
            .cloned()
            .filter(|_| index >= 0)
    }) {
        Some(title) => string::make(&title),
        None => 0,
    }
}

extern "C" fn alert_cancel_index(this: Id, _: Sel) -> isize {
    with_buttons(this, |buttons| buttons.cancel)
}

extern "C" fn alert_set_cancel_index(this: Id, _: Sel, index: isize) {
    with_buttons(this, |buttons| buttons.cancel = index);
}

extern "C" fn alert_first_other_index(this: Id, _: Sel) -> isize {
    with_buttons(this, |buttons| buttons.first_other)
}

extern "C" fn sheet_destructive_index(this: Id, _: Sel) -> isize {
    with_buttons(this, |buttons| buttons.destructive)
}

extern "C" fn sheet_set_destructive_index(this: Id, _: Sel, index: isize) {
    with_buttons(this, |buttons| buttons.destructive = index);
}

/// Configures `UIAlertView` input text fields for secure (1), plain (2), or login/password (3) style.
extern "C" fn alert_set_style(this: Id, selector: Sel, style: isize) {
    alert_set_style_raw(this, selector, style);
    let count = match style {
        STYLE_SECURE_INPUT | STYLE_PLAIN_INPUT => 1,
        STYLE_LOGIN_AND_PASSWORD => 2,
        _ => 0,
    };
    let fields: Vec<Id> = (0..count)
        .map(|_| new_view_named("UITextField", Rect::default()))
        .collect();
    if style == STYLE_SECURE_INPUT || style == STYLE_LOGIN_AND_PASSWORD {
        property_set(*fields.last().unwrap(), "secureTextEntry", 1);
    }
    property_set(this, "textFields", collections::array_from(&fields) as u64);
}

extern "C" fn alert_text_field(this: Id, _: Sel, index: isize) -> Id {
    let fields = collections::array_items(get_id(this, "textFields"));
    if index < 0 {
        0
    } else {
        fields.get(index as usize).copied().unwrap_or(0)
    }
}

/// Shows an alert or action sheet over the key window and schedules delegate presentation callbacks.
fn show(this: Id, kind: &str, present_will: &'static str) {
    let buttons = with_buttons(this, |buttons| buttons.clone());
    crate::log!(
        "{kind} shown: title \"{}\", message \"{}\", buttons {:?} (cancel {})",
        text_of(get_id(this, "title")),
        text_of(get_id(this, "message")),
        buttons.titles,
        buttons.cancel
    );
    property_set(this, "visible", 1);
    if !alert_draw(this, kind != "alert") {
        crate::log!("{kind}: no window to show it in, so it is not drawn");
    }
    let presentation = next_presentation(this);
    tell(get_id(this, "delegate"), present_will, &[this]);
    run_loop::post_after(ALERT_ANIMATION, Box::new(move || alert_presented(this, presentation)));
}

fn next_presentation(this: Id) -> u64 {
    let next = property_get(this, "presentations").unwrap_or(0) + 1;
    property_set(this, "presentations", next);
    next
}

extern "C" fn alert_show(this: Id, _: Sel) {
    show(this, "alert", "willPresentAlertView:");
}

extern "C" fn alert_layout_subviews(this: Id, _: Sel) {
    super::refresh(this);
    super::place_children(this);
    if allows_cross_shape()
        && alert_visible(this, 0)
        && view_state(this).superview != 0
        && alert_drawing::needs_relayout(this)
    {
        alert_drawing::alert_redraw(this, class_is(this, "UIActionSheet"));
    }
}

extern "C" fn alert_dismiss(this: Id, _: Sel, index: isize, _animated: u8) {
    if !get_flag(this, "visible", false) {
        return;
    }
    property_set(this, "visible", 0);
    next_presentation(this);
    for field in collections::array_items(get_id(this, "textFields")) {
        runtime::send(field, "resignFirstResponder", &[]);
    }
    let delegate = get_id(this, "delegate");
    let will = if class_is(this, "UIActionSheet") {
        "actionSheet:willDismissWithButtonIndex:"
    } else {
        "alertView:willDismissWithButtonIndex:"
    };
    tell(delegate, will, &[this, index as usize]);
    runtime::send(this, "removeFromSuperview", &[]);
    run_loop::post_after(ALERT_ANIMATION, Box::new(move || alert_dismissed(this, index)));
}

fn sheet_show(this: Id) {
    show(this, "action sheet", "willPresentActionSheet:");
}

extern "C" fn alert_button_tapped(this: Id, _: Sel, button: Id) {
    let index = runtime::send(button, "tag", &[]) as isize;
    let clicked = if class_is(this, "UIActionSheet") {
        "actionSheet:clickedButtonAtIndex:"
    } else {
        "alertView:clickedButtonAtIndex:"
    };
    tell(get_id(this, "delegate"), clicked, &[this, index as usize]);
    alert_dismiss(this, 0, index, 1);
}

extern "C" fn alert_text_changed(this: Id, _: Sel, _field: Id) {
    alert_update_first_other(this);
}

/// Return in an alert's text field presses the button `Buttons::pressed_by_return` names.
extern "C" fn alert_return(this: Id, selector: Sel, _field: Id) {
    let shown = collections::array_items(get_id(this, "shownButtons"));
    let enabled = |index: usize| {
        shown
            .get(index)
            .is_some_and(|&button| runtime::send(button, "isEnabled", &[]) & 0xFF != 0)
    };
    let buttons = with_buttons(this, |buttons| buttons.clone());
    let pressed = buttons.pressed_by_return(enabled);
    if let Some(&button) = pressed.and_then(|index| shown.get(index)) {
        alert_button_tapped(this, selector, button);
    }
}

extern "C" fn sheet_show_in(this: Id, _: Sel, _view: Id) {
    sheet_show(this);
}

extern "C" fn sheet_show_from_rect(this: Id, _: Sel, _rect: Rect, _view: Id, _animated: u8) {
    sheet_show(this);
}

extern "C" fn sheet_show_from_item(this: Id, _: Sel, _item: Id, _animated: u8) {
    sheet_show(this);
}
