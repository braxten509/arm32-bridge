//! `UISearchBar`: the field, its buttons, the scope bar and the prompt, and what its delegate hears.
//!
//! Used by `super` and `super::controller`. Uses `super::{controller, controller_of}`, `controls::{fonts,
//! helpers, field_looks}`, `core_data`, `screens::traits`, `shared` and `apple_objects::runtime`.
//!
//! The bar is its own field's delegate, so that it can ask and tell the app's delegate in turn. A search
//! controller that owns the bar is told of the same things.
//!
//! Main parts, in order: `register`, settings, pictures and offsets, layout, and the field's messages.

use super::{controller, controller_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::field_looks::IS_SEARCH;
use crate::apple::screens::controls::fonts;
use crate::apple::screens::controls::helpers::{
    colored, frame_of, get_flag, get_id, new_view_named, pair_property, set_frame, super_init_frame, view_class,
};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const HEIGHT: f64 = 44.0;
const SCOPE_HEIGHT: f64 = 44.0;
const PROMPT_HEIGHT: f64 = 30.0;
const PADDING: f64 = 8.0;
const FONT_SIZE: f64 = 17.0;
const CANCEL_WIDTH: f64 = 64.0;
const BUTTON: f64 = 28.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const VALUE_CHANGED: usize = 1 << 12;
const EDITING_CHANGED: usize = 1 << 17;
/// `UISearchBarStyleMinimal`.
const MINIMAL: usize = 2;
/// `UISearchBarIcon` values.
const BOOKMARK_ICON: usize = 2;
const RESULTS_ICON: usize = 3;
const BACKGROUND_RGBA: Shade = ([0.93, 0.93, 0.94, 1.0], [0.11, 0.11, 0.12, 1.0]);
const CLEAR: [f64; 4] = [0.0, 0.0, 0.0, 0.0];

/// Generates the getter and setter of an object the bar holds, copied where Apple copies.
macro_rules! object {
    ($get:ident, $set:ident, $key:literal, $copies:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            get_id(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            keep(this, $key, value, $copies);
        }
    };
}

/// Generates the getter and setter of a whole number or a yes-or-no.
macro_rules! whole {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            property_get(this, $key).map_or($usual, |value| value as isize)
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            layout_bar(this);
        }
    };
}

/// Generates the getter and setter of a yes-or-no that the layout shows.
macro_rules! flag {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            get_flag(this, $key, $usual)
        }
        extern "C" fn $set(this: Id, _: Sel, value: bool) {
            property_set(this, $key, value.into());
            layout_bar(this);
        }
    };
}

fn keep(this: Id, key: &'static str, value: Id, copies: bool) {
    if copies && value != 0 {
        let own = runtime::send(value, "copy", &[]);
        property_set_object(this, key, own);
        counted::release(own);
    } else {
        property_set_object(this, key, value);
    }
    layout_bar(this);
}

object!(prompt, set_prompt, "prompt", true);
object!(tint, set_tint, "tintColor", false);
object!(bar_tint, set_bar_tint, "barTintColor", false);
object!(scope_titles, set_scope_titles, "scopeButtonTitles", true);
object!(background_image, set_background_image, "backgroundImage", false);
object!(scope_background, set_scope_background, "scopeBarBackgroundImage", false);
object!(accessory, set_accessory, "inputAccessoryView", false);
whole!(bar_style, set_bar_style, "barStyle", 0);
whole!(search_style, set_search_style, "searchBarStyle", 0);
whole!(scope_index, set_scope_index, "selectedScopeButtonIndex", 0);
flag!(translucent, set_translucent, "translucent", true);
flag!(shows_cancel, set_shows_cancel, "showsCancelButton", false);
flag!(shows_bookmark, set_shows_bookmark, "showsBookmarkButton", false);
flag!(shows_results, set_shows_results, "showsSearchResultsButton", false);
flag!(
    results_selected,
    set_results_selected,
    "searchResultsButtonSelected",
    false
);
flag!(shows_scope, set_shows_scope, "showsScopeBar", false);
flag!(enabled, set_enabled, "enabled", true);

extern "C" fn set_shows_cancel_animated(this: Id, selector: Sel, shows: bool, _animated: u8) {
    set_shows_cancel(this, selector, shows);
}

extern "C" fn set_shows_scope_animated(this: Id, selector: Sel, shows: bool, _animated: u8) {
    set_shows_scope(this, selector, shows);
}

/// Generates the getter and setter of a setting the field keeps.
macro_rules! of_field {
    ($get:ident, $set:ident, $name:literal, $setter:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> usize {
            runtime::send(field_of(this), $name, &[])
        }
        extern "C" fn $set(this: Id, _: Sel, value: usize) {
            runtime::send(field_of(this), $setter, &[value]);
        }
    };
}

of_field!(text, set_text, "text", "setText:");
of_field!(placeholder, set_placeholder, "placeholder", "setPlaceholder:");
of_field!(
    capitals,
    set_capitals,
    "autocapitalizationType",
    "setAutocapitalizationType:"
);
of_field!(
    correction,
    set_correction,
    "autocorrectionType",
    "setAutocorrectionType:"
);
of_field!(spelling, set_spelling, "spellCheckingType", "setSpellCheckingType:");
of_field!(keyboard, set_keyboard, "keyboardType", "setKeyboardType:");
of_field!(content_type, set_content_type, "textContentType", "setTextContentType:");

pair_property!(
    field_offset,
    set_field_offset,
    Point,
    x,
    y,
    "fieldOffset.x",
    "fieldOffset.y"
);
pair_property!(
    text_offset,
    set_text_offset,
    Point,
    x,
    y,
    "textOffset.x",
    "textOffset.y"
);

pub(super) fn register() {
    let bar = view_class("UISearchBar", "UIView");
    methods(
        bar,
        &[
            ("initWithFrame:", init as usize),
            ("layoutSubviews", layout as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("searchTextField", search_field as usize),
            ("text", text as usize),
            ("setText:", set_text as usize),
            ("placeholder", placeholder as usize),
            ("setPlaceholder:", set_placeholder as usize),
            ("autocapitalizationType", capitals as usize),
            ("setAutocapitalizationType:", set_capitals as usize),
            ("autocorrectionType", correction as usize),
            ("setAutocorrectionType:", set_correction as usize),
            ("spellCheckingType", spelling as usize),
            ("setSpellCheckingType:", set_spelling as usize),
            ("keyboardType", keyboard as usize),
            ("setKeyboardType:", set_keyboard as usize),
            ("textContentType", content_type as usize),
            ("setTextContentType:", set_content_type as usize),
            ("prompt", prompt as usize),
            ("setPrompt:", set_prompt as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("barTintColor", bar_tint as usize),
            ("setBarTintColor:", set_bar_tint as usize),
            ("barStyle", bar_style as usize),
            ("setBarStyle:", set_bar_style as usize),
            ("searchBarStyle", search_style as usize),
            ("setSearchBarStyle:", set_search_style as usize),
            ("isTranslucent", translucent as usize),
            ("setTranslucent:", set_translucent as usize),
            ("isEnabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("showsCancelButton", shows_cancel as usize),
            ("setShowsCancelButton:", set_shows_cancel as usize),
            ("setShowsCancelButton:animated:", set_shows_cancel_animated as usize),
            ("showsBookmarkButton", shows_bookmark as usize),
            ("setShowsBookmarkButton:", set_shows_bookmark as usize),
            ("showsSearchResultsButton", shows_results as usize),
            ("setShowsSearchResultsButton:", set_shows_results as usize),
            ("isSearchResultsButtonSelected", results_selected as usize),
            ("setSearchResultsButtonSelected:", set_results_selected as usize),
            ("showsScopeBar", shows_scope as usize),
            ("setShowsScopeBar:", set_shows_scope as usize),
            ("setShowsScopeBar:animated:", set_shows_scope_animated as usize),
            ("scopeButtonTitles", scope_titles as usize),
            ("setScopeButtonTitles:", set_scope_titles as usize),
            ("selectedScopeButtonIndex", scope_index as usize),
            ("setSelectedScopeButtonIndex:", set_scope_index as usize),
            ("inputAccessoryView", accessory as usize),
            ("setInputAccessoryView:", set_accessory as usize),
            ("backgroundImage", background_image as usize),
            ("setBackgroundImage:", set_background_image as usize),
            (
                "setBackgroundImage:forBarPosition:barMetrics:",
                set_background_at as usize,
            ),
            ("backgroundImageForBarPosition:barMetrics:", background_at as usize),
            ("scopeBarBackgroundImage", scope_background as usize),
            ("setScopeBarBackgroundImage:", set_scope_background as usize),
            ("searchFieldBackgroundPositionAdjustment", field_offset as usize),
            ("setSearchFieldBackgroundPositionAdjustment:", set_field_offset as usize),
            ("searchTextPositionAdjustment", text_offset as usize),
            ("setSearchTextPositionAdjustment:", set_text_offset as usize),
            ("setImage:forSearchBarIcon:state:", set_icon as usize),
            ("imageForSearchBarIcon:state:", icon as usize),
            ("setSearchFieldBackgroundImage:forState:", set_field_picture as usize),
            ("searchFieldBackgroundImageForState:", field_picture as usize),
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

// ----- Settings -----

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

/// The bar's field, made when first asked for.
pub(super) fn field_of(bar: Id) -> Id {
    let known = get_id(bar, "searchField");
    if known != 0 {
        return known;
    }
    let field = new_view_named("UISearchTextField", Rect::new(PADDING, 4.0, 200.0, 36.0));
    property_set(field, IS_SEARCH, 1);
    property_set_object(bar, "searchField", field);
    counted::release(field);
    runtime::send(field, "setBorderStyle:", &[3]);
    runtime::send(field, "setClearButtonMode:", &[1]);
    runtime::send(field, "setFont:", &[fonts::font(fonts::SYSTEM_FONT, FONT_SIZE)]);
    // `UIReturnKeySearch`.
    runtime::send(field, "setReturnKeyType:", &[6]);
    runtime::send(field, "setDelegate:", &[bar]);
    let action = [bar, runtime::sel("gamebridgeTextChanged:"), EDITING_CHANGED];
    runtime::send(field, "addTarget:action:forControlEvents:", &action);
    runtime::send(bar, "addSubview:", &[field]);
    field
}

extern "C" fn search_field(this: Id, _: Sel) -> Id {
    field_of(this)
}

// ----- Pictures -----

fn icon_key(icon: usize, state: usize) -> &'static str {
    match (icon, state) {
        (BOOKMARK_ICON, 0) => "bookmarkPicture",
        (RESULTS_ICON, 0) => "resultsPicture",
        (0, 0) => "searchPicture",
        (1, 0) => "clearPicture",
        _ => "otherPicture",
    }
}

extern "C" fn set_icon(this: Id, _: Sel, image: Id, icon: usize, state: usize) {
    keep(this, icon_key(icon, state), image, false);
}

extern "C" fn icon(this: Id, _: Sel, icon: usize, state: usize) -> Id {
    get_id(this, icon_key(icon, state))
}

fn field_key(state: usize) -> &'static str {
    if state == 0 {
        "fieldPicture"
    } else {
        "fieldPictureOther"
    }
}

extern "C" fn set_field_picture(this: Id, _: Sel, image: Id, state: usize) {
    keep(this, field_key(state), image, false);
    if state == 0 {
        runtime::send(field_of(this), "setBackground:", &[image]);
    }
}

extern "C" fn field_picture(this: Id, _: Sel, state: usize) -> Id {
    get_id(this, field_key(state))
}

extern "C" fn set_background_at(this: Id, _: Sel, image: Id, _position: isize, metrics: isize) {
    // Bars here are of the usual height; the prompt's pictures are kept apart.
    let key = if metrics == 0 {
        "backgroundImage"
    } else {
        "promptBackgroundImage"
    };
    keep(this, key, image, false);
}

extern "C" fn background_at(this: Id, _: Sel, _position: isize, metrics: isize) -> Id {
    let key = if metrics == 0 {
        "backgroundImage"
    } else {
        "promptBackgroundImage"
    };
    get_id(this, key)
}

// ----- Layout -----

fn has_scope(bar: Id) -> bool {
    get_flag(bar, "showsScopeBar", false) && !collections::array_items(get_id(bar, "scopeButtonTitles")).is_empty()
}

pub(super) fn height_of(bar: Id) -> f64 {
    let prompt = if get_id(bar, "prompt") == 0 { 0.0 } else { PROMPT_HEIGHT };
    let scope = if has_scope(bar) { SCOPE_HEIGHT } else { 0.0 };
    HEIGHT + prompt + scope
}

extern "C" fn init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    layout_bar(this);
    this
}

extern "C" fn layout(this: Id, _: Sel) {
    layout_bar(this);
}

extern "C" fn size_that_fits(this: Id, _: Sel, size: Size) -> Size {
    Size {
        width: size.width,
        height: height_of(this),
    }
}

extern "C" fn intrinsic(this: Id, _: Sel) -> Size {
    Size {
        width: -1.0,
        height: height_of(this),
    }
}

/// A part of the bar's own, made once and kept under `key`.
fn kept(bar: Id, key: &'static str, class: &str, message: &str, events: usize) -> Id {
    let known = get_id(bar, key);
    if known != 0 {
        return known;
    }
    let made = new_view_named(class, Rect::default());
    if !message.is_empty() {
        let action = [bar, runtime::sel(message), events];
        runtime::send(made, "addTarget:action:forControlEvents:", &action);
    }
    runtime::send(bar, "addSubview:", &[made]);
    property_set_object(bar, key, made);
    counted::release(made);
    made
}

fn hide(bar: Id, key: &'static str) {
    let part = get_id(bar, key);
    if part != 0 {
        runtime::send(part, "setHidden:", &[1]);
    }
}

fn shown(part: Id, frame: Rect) {
    runtime::send(part, "setHidden:", &[0]);
    set_frame(part, frame);
}

fn set_background(bar: Id) {
    let color = match get_id(bar, "barTintColor") {
        _ if property_get(bar, "searchBarStyle") == Some(MINIMAL as u64) => colored(CLEAR),
        0 => shade_color(BACKGROUND_RGBA),
        own => own,
    };
    property_set(bar, "background", color as u64);
    let picture = get_id(bar, "backgroundImage");
    if picture == 0 {
        hide(bar, "backgroundView");
        return;
    }
    let view = kept(bar, "backgroundView", "UIImageView", "", 0);
    let size = frame_of(bar).size;
    shown(view, Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(view, "setImage:", &[picture]);
    runtime::send(bar, "sendSubviewToBack:", &[view]);
}

fn symbol(button: Id, own: Id, name: &str) {
    let picture = match own {
        0 => {
            let name = string::hand_out(name);
            runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name])
        }
        own => own,
    };
    runtime::send(button, "setImage:forState:", &[picture, 0]);
}

fn layout_bar(bar: Id) {
    let field = field_of(bar);
    let size = frame_of(bar).size;
    set_background(bar);
    let mut top = 0.0;
    let prompt = get_id(bar, "prompt");
    if prompt != 0 {
        let label = kept(bar, "promptLabel", "UILabel", "", 0);
        shown(label, Rect::new(PADDING, 6.0, size.width - 2.0 * PADDING, 20.0));
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(label, "setText:", &[prompt]);
        top = PROMPT_HEIGHT;
    } else {
        hide(bar, "promptLabel");
    }
    let row = (size.height - top).clamp(28.0, HEIGHT);
    let tall = (row - 8.0).clamp(24.0, 36.0);
    let y = top + (row - tall) / 2.0;
    let mut right = size.width - PADDING;
    if get_flag(bar, "showsCancelButton", false) {
        let cancel = kept(
            bar,
            "cancelButton",
            "UIButton",
            "gamebridgeCancelTapped:",
            TOUCH_UP_INSIDE,
        );
        right -= CANCEL_WIDTH;
        shown(cancel, Rect::new(right, y, CANCEL_WIDTH, tall));
        runtime::send(cancel, "setTitle:forState:", &[string::hand_out("Cancel"), 0]);
        let color = match get_id(bar, "tintColor") {
            0 => runtime::send(cancel, "tintColor", &[]),
            own => own,
        };
        runtime::send(cancel, "setTitleColor:forState:", &[color, 0]);
        right -= PADDING;
    } else {
        hide(bar, "cancelButton");
    }
    let offset = (
        property_get(bar, "fieldOffset.x").map_or(0.0, f64::from_bits),
        property_get(bar, "fieldOffset.y").map_or(0.0, f64::from_bits),
    );
    for (flag, key, message, name, picture) in [
        (
            "showsSearchResultsButton",
            "resultsButton",
            "gamebridgeResultsTapped:",
            "chevron.down",
            "resultsPicture",
        ),
        (
            "showsBookmarkButton",
            "bookmarkButton",
            "gamebridgeBookmarkTapped:",
            "book",
            "bookmarkPicture",
        ),
    ] {
        if get_flag(bar, flag, false) {
            let button = kept(bar, key, "UIButton", message, TOUCH_UP_INSIDE);
            right -= BUTTON;
            shown(button, Rect::new(right, top + (row - BUTTON) / 2.0, BUTTON, BUTTON));
            symbol(button, get_id(bar, picture), name);
        } else {
            hide(bar, key);
        }
    }
    let wide = (right - PADDING).max(0.0);
    set_frame(field, Rect::new(PADDING + offset.0, y + offset.1, wide, tall));
    runtime::send(field, "setEnabled:", &[usize::from(get_flag(bar, "enabled", true))]);
    if has_scope(bar) {
        let titles = get_id(bar, "scopeButtonTitles");
        let count = collections::array_items(titles).len();
        let mut choice = get_id(bar, "scopeControl");
        if choice == 0 || property_get(bar, "scopeCount") != Some(titles as u64) {
            if choice != 0 {
                runtime::send(choice, "removeFromSuperview", &[]);
            }
            let made = runtime::send(runtime::class_named("UISegmentedControl"), "alloc", &[]);
            choice = runtime::send(made, "initWithItems:", &[titles]);
            let action = [bar, runtime::sel("gamebridgeScopeChanged:"), VALUE_CHANGED];
            runtime::send(choice, "addTarget:action:forControlEvents:", &action);
            runtime::send(bar, "addSubview:", &[choice]);
            property_set_object(bar, "scopeControl", choice);
            property_set(bar, "scopeCount", titles as u64);
            counted::release(choice);
        }
        let picked = property_get(bar, "selectedScopeButtonIndex").unwrap_or(0) as usize;
        shown(
            choice,
            Rect::new(PADDING, top + row + 6.0, size.width - 2.0 * PADDING, 32.0),
        );
        runtime::send(
            choice,
            "setSelectedSegmentIndex:",
            &[picked.min(count.saturating_sub(1))],
        );
    } else {
        hide(bar, "scopeControl");
    }
}

// ----- What the field says -----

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
