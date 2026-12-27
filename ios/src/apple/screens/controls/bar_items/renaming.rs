//! Renaming from a navigation bar's title, with `UINavigationItemRenameDelegate`.
//!
//! Used by `super::{commands, title}`. Uses `super::title`, `controls::helpers`, `core_data::string`,
//! `shared::{object, properties}` and `apple_objects::runtime`.
//!
//! The title turns into a text field with the name selected; the return key ends it, and the delegate is asked
//! before the new name is kept.
//!
//! Main parts, in order: `register`, starting, the field, and ending.

use crate::apple::core_data::string;
use crate::apple::screens::controls::helpers::{get_id, new_object, tell, text_of};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_UITitleRenamer";
const INSTANCE_SIZE: usize = 8;
/// The item under renaming keeps the renamer, and with it whether a field shows.
pub(super) const RENAMER: &str = "renamer";
const DELEGATE: &str = "renameDelegate";

pub(super) fn register() {
    let renamer = define_class(CLASS, "NSObject", INSTANCE_SIZE);
    methods(
        renamer,
        &[
            ("textFieldShouldReturn:", should_return as usize),
            ("textFieldDidEndEditing:", did_end as usize),
        ],
    );
    let item = runtime::class_named("UINavigationItem");
    methods(
        item,
        &[
            (DELEGATE, delegate as usize),
            ("setRenameDelegate:", set_delegate as usize),
        ],
    );
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, DELEGATE)
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, DELEGATE, delegate as u64);
    super::changed();
}

/// Whether the item's title can be renamed now.
pub(super) fn can_rename(item: Id) -> bool {
    let delegate = get_id(item, DELEGATE);
    delegate != 0
        && tell(delegate, "navigationItemShouldBeginRenaming:", &[item]).is_none_or(|answer| answer & 0xFF != 0)
}

/// Puts a field where the title is.
pub(super) fn begin(item: Id) {
    if !can_rename(item) {
        return;
    }
    let renamer = new_object(CLASS);
    property_set(renamer, "item", item as u64);
    property_set_object(item, RENAMER, renamer);
    counted::release(renamer);
    super::changed();
}

/// The field a bar shows for an item being renamed, put into `place` of the bar by the title.
pub(super) fn field_for(item: Id) -> Id {
    let renamer = get_id(item, RENAMER);
    if renamer == 0 {
        return 0;
    }
    let known = get_id(renamer, "field");
    if known != 0 {
        return known;
    }
    let field = new_object("UITextField");
    let mut suggested = get_id(item, "title");
    let delegate = get_id(item, DELEGATE);
    let asks = "navigationItem:willBeginRenamingWithSuggestedTitle:selectedRange:";
    if delegate != 0 && runtime::responds(delegate, asks) {
        let mut range = [0usize, text_of(suggested).encode_utf16().count()];
        let answer = runtime::send(delegate, asks, &[item, suggested, range.as_mut_ptr() as usize]);
        if answer != 0 {
            suggested = answer;
        }
    }
    runtime::send(field, "setText:", &[suggested]);
    runtime::send(field, "setTextAlignment:", &[1]);
    runtime::send(field, "setBorderStyle:", &[3]);
    runtime::send(field, "setDelegate:", &[renamer]);
    property_set_object(renamer, "field", field);
    counted::release(field);
    crate::apple::screens::controls::later(move || {
        runtime::send(field, "becomeFirstResponder", &[]);
        runtime::send(field, "selectAll:", &[0]);
    });
    field
}

extern "C" fn should_return(_: Id, _: Sel, field: Id) -> bool {
    runtime::send(field, "resignFirstResponder", &[]);
    true
}

extern "C" fn did_end(this: Id, _: Sel, field: Id) {
    let item = property_get(this, "item").unwrap_or(0) as Id;
    if item == 0 || get_id(item, RENAMER) != this {
        return;
    }
    let text = runtime::send(field, "text", &[]);
    let name = string::hand_out(&text_of(text));
    let delegate = get_id(item, DELEGATE);
    let kept = tell(delegate, "navigationItem:shouldEndRenamingWithTitle:", &[item, name])
        .is_none_or(|answer| answer & 0xFF != 0);
    if kept && !text_of(name).is_empty() {
        runtime::send(item, "setTitle:", &[name]);
        tell(delegate, "navigationItem:didEndRenamingWithTitle:", &[item, name]);
    }
    runtime::send(field, "removeFromSuperview", &[]);
    counted::keep(this);
    counted::autorelease(this);
    property_set_object(item, RENAMER, 0);
    super::changed();
}
