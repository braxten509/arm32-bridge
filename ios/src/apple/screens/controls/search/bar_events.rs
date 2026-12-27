//! Responder forwarding, text-field delegate callbacks, and button actions for `UISearchBar`.
//!
//! Used by `super::bar` to register `UISearchBar`'s responder and delegate methods and to report
//! text changes to both the bar's delegate and any owning `UISearchController`. Uses
//! `super::{bar, controller, controller_of}`, `core_data::string`, `controls::helpers`, `shared`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register_events`, delegate forwarding helpers, responder methods,
//! text-field delegate callbacks, and bar button/scope action handlers.

use super::bar::field_of;
use super::{controller, controller_of};
use crate::apple::core_data::string;
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers `UISearchBar`'s responder, text-field delegate, and internal button action methods.
pub(super) fn register_events(bar: Class) {
    methods(
        bar,
        &[
            ("canBecomeFirstResponder", can_become_first as usize),
            ("becomeFirstResponder", become_first as usize),
            ("resignFirstResponder", resign_first as usize),
            ("isFirstResponder", is_first as usize),
            ("textFieldShouldBeginEditing:", should_begin as usize),
            ("textFieldDidBeginEditing:", did_begin as usize),
            ("textFieldShouldEndEditing:", should_end as usize),
            ("textFieldDidEndEditing:", did_end as usize),
            (
                "textField:shouldChangeCharactersInRange:replacementString:",
                should_change as usize,
            ),
            ("textFieldShouldReturn:", should_return as usize),
            ("textFieldShouldClear:", should_clear as usize),
            ("gamebridgeTextChanged:", text_changed as usize),
            ("gamebridgeCancelTapped:", cancel_tapped as usize),
            ("gamebridgeBookmarkTapped:", bookmark_tapped as usize),
            ("gamebridgeResultsTapped:", results_tapped as usize),
            ("gamebridgeScopeChanged:", scope_changed as usize),
        ],
    );
}

fn ask(bar: Id, name: &str, arguments: &[usize]) -> bool {
    let listener = get_id(bar, "delegate");
    listener == 0 || !runtime::responds(listener, name) || runtime::send(listener, name, arguments) & 0xFF != 0
}

fn tell(bar: Id, name: &str, arguments: &[usize]) {
    let listener = get_id(bar, "delegate");
    if listener != 0 && runtime::responds(listener, name) {
        runtime::send(listener, name, arguments);
    }
}

extern "C" fn can_become_first(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn become_first(this: Id, _: Sel) -> bool {
    runtime::send(field_of(this), "becomeFirstResponder", &[]) & 0xFF != 0
}

extern "C" fn resign_first(this: Id, _: Sel) -> bool {
    runtime::send(field_of(this), "resignFirstResponder", &[]) & 0xFF != 0
}

extern "C" fn is_first(this: Id, _: Sel) -> bool {
    runtime::send(field_of(this), "isFirstResponder", &[]) & 0xFF != 0
}

extern "C" fn should_begin(this: Id, _: Sel, _field: Id) -> bool {
    ask(this, "searchBarShouldBeginEditing:", &[this])
}

extern "C" fn did_begin(this: Id, _: Sel, _field: Id) {
    let owner = controller_of(this);
    if owner != 0 {
        controller::began(owner);
    }
    tell(this, "searchBarTextDidBeginEditing:", &[this]);
}

extern "C" fn should_end(this: Id, _: Sel, _field: Id) -> bool {
    ask(this, "searchBarShouldEndEditing:", &[this])
}

extern "C" fn did_end(this: Id, _: Sel, _field: Id) {
    tell(this, "searchBarTextDidEndEditing:", &[this]);
}

extern "C" fn should_change(this: Id, _: Sel, _field: Id, location: usize, length: usize, text: Id) -> bool {
    let name = "searchBar:shouldChangeTextInRange:replacementText:";
    let listener = get_id(this, "delegate");
    if listener == 0 || !runtime::responds(listener, name) {
        return true;
    }
    runtime::send(listener, name, &[this, location, length, text]) & 0xFF != 0
}

extern "C" fn should_return(this: Id, _: Sel, _field: Id) -> bool {
    tell(this, "searchBarSearchButtonClicked:", &[this]);
    true
}

/// Emptying the field with its button changes the text like any typing.
extern "C" fn should_clear(this: Id, _: Sel, field: Id) -> bool {
    runtime::send(field, "setText:", &[string::hand_out("")]);
    report(this);
    false
}

/// Tells the delegate and the search controller that the text is another.
pub(super) fn report(bar: Id) {
    tell(
        bar,
        "searchBar:textDidChange:",
        &[bar, runtime::send(field_of(bar), "text", &[])],
    );
    let owner = controller_of(bar);
    if owner != 0 {
        controller::changed(owner);
    }
}

extern "C" fn text_changed(this: Id, _: Sel, _field: Id) {
    report(this);
}

extern "C" fn cancel_tapped(this: Id, _: Sel, _sender: Id) {
    let field = field_of(this);
    runtime::send(field, "setText:", &[string::hand_out("")]);
    runtime::send(field, "resignFirstResponder", &[]);
    report(this);
    tell(this, "searchBarCancelButtonClicked:", &[this]);
    let owner = controller_of(this);
    if owner != 0 {
        controller::cancelled(owner);
    }
}

extern "C" fn bookmark_tapped(this: Id, _: Sel, _sender: Id) {
    tell(this, "searchBarBookmarkButtonClicked:", &[this]);
}

extern "C" fn results_tapped(this: Id, _: Sel, _sender: Id) {
    tell(this, "searchBarResultsListButtonClicked:", &[this]);
}

extern "C" fn scope_changed(this: Id, _: Sel, choice: Id) {
    let picked = runtime::send(choice, "selectedSegmentIndex", &[]);
    property_set(this, "selectedScopeButtonIndex", picked as u64);
    tell(this, "searchBar:selectedScopeButtonIndexDidChange:", &[this, picked]);
    let owner = controller_of(this);
    if owner != 0 {
        controller::changed(owner);
    }
}
