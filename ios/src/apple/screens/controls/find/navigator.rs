//! The find bar over the keyboard: a search field, the count, arrows, options, and a second row to replace.
//!
//! Used by `super::interaction`. Uses `super::super::{helpers, fonts}`, `core_data::{collections, foundation,
//! string}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, building and laying out, what it shows, searching, and its buttons and keys.

use super::super::fonts::{font, SYSTEM_FONT};
use super::super::helpers::{get_id, new_view_named, set_frame, view_class};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_UIFindNavigator";
const ROW: f64 = 44.0;
const BUTTON: f64 = 36.0;
const DONE: f64 = 52.0;
const REPLACE_BUTTON: f64 = 76.0;
const EDGE: f64 = 8.0;
const COUNT: f64 = 64.0;
const FIELD_HEIGHT: f64 = 32.0;
const SMALL_FONT: f64 = 13.0;
/// `UIControlEventEditingChanged` and `UIControlEventTouchUpInside`
const EDITING_CHANGED: usize = 1 << 17;
const TOUCHED: usize = 1 << 6;
/// `UITextBorderStyleRoundedRect`
const ROUNDED: usize = 3;
/// `UIButtonTypeSystem`
const SYSTEM_BUTTON: usize = 1;
/// `NSCaseInsensitiveSearch`
const ANY_CASE: usize = 1;
/// `UITextSearchMatchMethodFullWord`
const FULL_WORD: usize = 2;

const INTERACTION: &str = "findInteractionShown";
const SEARCH: &str = "searchFieldView";
const REPLACE: &str = "replaceFieldView";
const LABEL: &str = "countLabel";
const PARTS: [&str; 6] = [
    "previousButton",
    "nextButton",
    "optionsButton",
    "doneButton",
    "oneButton",
    "allButton",
];
const WITH_REPLACE: &str = "showsReplace";
const MATCH_CASE: &str = "matchesCase";
const WHOLE_WORDS: &str = "wholeWords";

pub(super) fn register() {
    let class = view_class(CLASS, "UIView");
    methods(
        class,
        &[
            ("_searchTyped:", search_typed as usize),
            ("_replacementTyped:", replacement_typed as usize),
            ("_previousTapped:", previous as usize),
            ("_nextTapped:", next as usize),
            ("_doneTapped:", done as usize),
            ("_replaceTapped:", replace_one as usize),
            ("_replaceAllTapped:", replace_all as usize),
            ("_toggleCase:", toggle_case as usize),
            ("_toggleWords:", toggle_words as usize),
            ("findNext:", next as usize),
            ("findPrevious:", previous as usize),
            ("textFieldShouldReturn:", returned as usize),
            ("keyCommands", key_commands as usize),
            ("_keyboardMoved:", keyboard_moved as usize),
            ("_textChanged:", text_changed as usize),
        ],
    );
}

fn interaction(bar: Id) -> Id {
    property_get(bar, INTERACTION).unwrap_or(0) as Id
}

fn session(bar: Id) -> Id {
    runtime::send(interaction(bar), "activeFindSession", &[])
}

// ----- Building -----

fn add(bar: Id, key: &'static str, view: Id) -> Id {
    runtime::send(bar, "addSubview:", &[view]);
    property_set(bar, key, view as u64);
    view
}

fn field(bar: Id, key: &'static str, placeholder: &str, typed: &str) -> Id {
    let made = new_view_named("UITextField", Rect::default());
    runtime::send(made, "setBorderStyle:", &[ROUNDED]);
    runtime::send(made, "setPlaceholder:", &[string::hand_out(placeholder)]);
    runtime::send(made, "setAutocorrectionType:", &[1]);
    runtime::send(made, "setAutocapitalizationType:", &[0]);
    runtime::send(made, "setDelegate:", &[bar]);
    let target = [bar, runtime::sel(typed), EDITING_CHANGED];
    runtime::send(made, "addTarget:action:forControlEvents:", &target);
    add(bar, key, made);
    counted::release(made);
    made
}

/// A button with a system picture, or with words where `picture` is empty.
fn button(bar: Id, key: &'static str, picture: &str, words: &str, action: &str) -> Id {
    let made = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[SYSTEM_BUTTON]);
    if picture.is_empty() {
        runtime::send(made, "setTitle:forState:", &[string::hand_out(words), 0]);
    } else {
        let image = runtime::class_named("UIImage");
        let image = runtime::send(image, "systemImageNamed:", &[string::hand_out(picture)]);
        runtime::send(made, "setImage:forState:", &[image, 0]);
    }
    let target = [bar, runtime::sel(action), TOUCHED];
    runtime::send(made, "addTarget:action:forControlEvents:", &target);
    add(bar, key, made)
}

fn notices(bar: Id, add: bool) {
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    if !add {
        runtime::send(center, "removeObserver:", &[bar]);
        return;
    }
    let observed = [
        ("_keyboardMoved:", "UIKeyboardWillChangeFrameNotification"),
        ("_textChanged:", "UITextViewTextDidChangeNotification"),
    ];
    for (action, name) in observed {
        let told = [bar, runtime::sel(action), string::hand_out(name), 0];
        runtime::send(center, "addObserver:selector:name:object:", &told);
    }
}

/// Puts a find bar into the window of `view`; the caller owns it.
pub(super) fn open(interaction: Id, view: Id, with_replace: bool) -> Id {
    let bar = new_view_named(CLASS, Rect::default());
    property_set(bar, INTERACTION, interaction as u64);
    property_set(bar, WITH_REPLACE, u64::from(with_replace));
    let ground = runtime::send(runtime::class_named("UIColor"), "secondarySystemBackgroundColor", &[]);
    runtime::send(bar, "setBackgroundColor:", &[ground]);
    let search = field(bar, SEARCH, "Search", "_searchTyped:");
    field(bar, REPLACE, "Replace", "_replacementTyped:");
    let label = new_view_named("UILabel", Rect::default());
    runtime::send(label, "setFont:", &[font(SYSTEM_FONT, SMALL_FONT)]);
    let grey = runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]);
    runtime::send(label, "setTextColor:", &[grey]);
    add(bar, LABEL, label);
    counted::release(label);
    button(bar, PARTS[0], "chevron.up", "", "_previousTapped:");
    button(bar, PARTS[1], "chevron.down", "", "_nextTapped:");
    let options = button(bar, PARTS[2], "ellipsis.circle", "", "_searchTyped:");
    runtime::send(options, "setShowsMenuAsPrimaryAction:", &[1]);
    button(bar, PARTS[3], "", "Done", "_doneTapped:");
    button(bar, PARTS[4], "", "Replace", "_replaceTapped:");
    button(bar, PARTS[5], "", "All", "_replaceAllTapped:");
    make_menu(bar);
    let window = runtime::send(view, "window", &[]);
    runtime::send(window, "addSubview:", &[bar]);
    notices(bar, true);
    lay_out(bar, typing::keyboard_height());
    runtime::send(search, "becomeFirstResponder", &[]);
    lay_out(bar, typing::keyboard_height());
    bar
}

pub(super) fn close(bar: Id) {
    notices(bar, false);
    for key in [SEARCH, REPLACE] {
        let field = get_id(bar, key);
        if runtime::send(field, "isFirstResponder", &[]) & 0xFF != 0 {
            runtime::send(field, "resignFirstResponder", &[]);
        }
    }
    runtime::send(bar, "removeFromSuperview", &[]);
}

/// Lays the bar along the window's bottom, over a keyboard this high.
fn lay_out(bar: Id, keyboard: f64) {
    let window = runtime::send(bar, "window", &[]);
    if window == 0 {
        return;
    }
    let room: Rect = ask(window, "bounds");
    let replaces = property_get(bar, WITH_REPLACE) == Some(1);
    let height = if replaces { 2.0 * ROW } else { ROW };
    let width = room.size.width;
    set_frame(bar, Rect::new(0.0, room.size.height - keyboard - height, width, height));
    let top = (ROW - FIELD_HEIGHT) / 2.0;
    let buttons = 3.0 * BUTTON + DONE;
    let field_width = (width - 2.0 * EDGE - COUNT - buttons).max(BUTTON);
    let place = |key: &'static str, left: f64, down: f64, wide: f64| {
        set_frame(get_id(bar, key), Rect::new(left, down + top, wide, FIELD_HEIGHT));
    };
    place(SEARCH, EDGE, 0.0, field_width);
    let mut left = EDGE + field_width + EDGE / 2.0;
    place(LABEL, left, 0.0, COUNT - EDGE / 2.0);
    left = EDGE + field_width + COUNT;
    for (part, wide) in PARTS[..4].iter().zip([BUTTON, BUTTON, BUTTON, DONE]) {
        place(part, left, 0.0, wide);
        left += wide;
    }
    place(REPLACE, EDGE, ROW, field_width);
    place(PARTS[4], EDGE + field_width + EDGE, ROW, REPLACE_BUTTON);
    place(PARTS[5], EDGE + field_width + EDGE + REPLACE_BUTTON, ROW, BUTTON);
    for key in [REPLACE, PARTS[4], PARTS[5]] {
        runtime::send(get_id(bar, key), "setHidden:", &[usize::from(!replaces)]);
    }
}

extern "C" fn keyboard_moved(this: Id, _: Sel, _notice: Id) {
    lay_out(this, typing::keyboard_height());
}

// ----- What it shows -----

pub(super) fn show_replace(bar: Id, with_replace: bool) {
    property_set(bar, WITH_REPLACE, u64::from(with_replace));
    lay_out(bar, typing::keyboard_height());
    runtime::send(get_id(bar, SEARCH), "becomeFirstResponder", &[]);
}

/// Writes the interaction's texts into the fields.
pub(super) fn show_texts(bar: Id) {
    for (key, name) in [(SEARCH, "searchText"), (REPLACE, "replacementText")] {
        let text = runtime::send(interaction(bar), name, &[]);
        let field = get_id(bar, key);
        if string::get(text) != string::get(runtime::send(field, "text", &[])) {
            runtime::send(field, "setText:", &[text]);
        }
    }
}

/// "3 of 12", the count alone, or nothing, as the session asks.
pub(super) fn show_count(bar: Id) {
    /// `UIFindSessionSearchResultDisplayStyle`: total only, and nothing.
    const TOTAL: usize = 1;
    const NONE: usize = 2;
    let session = session(bar);
    let mut text = String::new();
    if session != 0 {
        let count = runtime::send(session, "resultCount", &[]);
        let at = runtime::send(session, "highlightedResultIndex", &[]);
        let searched = !string::get(runtime::send(get_id(bar, SEARCH), "text", &[])).is_empty();
        text = match runtime::send(session, "searchResultDisplayStyle", &[]) {
            NONE => String::new(),
            _ if !searched => String::new(),
            _ if count == 0 => "No results".into(),
            TOTAL => count.to_string(),
            _ if at < count => format!("{} of {count}", at + 1),
            _ => count.to_string(),
        };
    }
    runtime::send(get_id(bar, LABEL), "setText:", &[string::hand_out(&text)]);
    let replaces = session != 0 && runtime::send(session, "supportsReplacement", &[]) & 0xFF != 0;
    for key in [PARTS[4], PARTS[5]] {
        runtime::send(get_id(bar, key), "setEnabled:", &[usize::from(replaces)]);
    }
}

// ----- Searching -----

fn command(title: &str, action: &str, on: bool) -> Id {
    let made = runtime::send(
        runtime::class_named("UICommand"),
        "commandWithTitle:image:action:propertyList:",
        &[string::hand_out(title), 0, runtime::sel(action), 0],
    );
    runtime::send(made, "setState:", &[usize::from(on)]);
    made
}

/// The menu of the options button: ours, or what the program makes of it.
fn make_menu(bar: Id) {
    let on = |key: &'static str| property_get(bar, key) == Some(1);
    let suggested = [
        command("Match Case", "_toggleCase:", on(MATCH_CASE)),
        command("Whole Words", "_toggleWords:", on(WHOLE_WORDS)),
    ];
    let list = collections::array_autoreleased(&suggested);
    let provider = runtime::send(interaction(bar), "optionsMenuProvider", &[]);
    let menu = if provider == 0 {
        let parts = [string::hand_out(""), list];
        runtime::send(runtime::class_named("UIMenu"), "menuWithTitle:children:", &parts)
    } else {
        // SAFETY: a `UIMenu *(^)(NSArray *)`.
        let invoke: extern "C" fn(usize, Id) -> Id =
            unsafe { std::mem::transmute((*(provider as *const crate::apple_system::mach::BlockHeader)).invoke) };
        invoke(provider, list)
    };
    let button = get_id(bar, PARTS[2]);
    runtime::send(button, "setMenu:", &[menu]);
    runtime::send(button, "setHidden:", &[usize::from(menu == 0)]);
}

/// Searches again for what the search field says.
pub(super) fn search(bar: Id) {
    let session = session(bar);
    if session == 0 {
        return;
    }
    let text = runtime::send(get_id(bar, SEARCH), "text", &[]);
    let options = runtime::send(runtime::class_named("UITextSearchOptions"), "alloc", &[]);
    let options = counted::autorelease(runtime::send(options, "init", &[]));
    if property_get(bar, MATCH_CASE) != Some(1) {
        runtime::send(options, "setStringCompareOptions:", &[ANY_CASE]);
    }
    if property_get(bar, WHOLE_WORDS) == Some(1) {
        runtime::send(options, "setWordMatchMethod:", &[FULL_WORD]);
    }
    property_set_object(bar, "searchOptionsUsed", options);
    runtime::send(session, "performSearchWithQuery:options:", &[text, options]);
    show_count(bar);
}

fn keep_typed(bar: Id, key: &'static str, name: &str) {
    let text = runtime::send(get_id(bar, key), "text", &[]);
    let interaction = interaction(bar);
    let copy = runtime::send(text, "copy", &[]);
    let name = if name == "searchText" {
        "searchText"
    } else {
        "replacementText"
    };
    property_set_object(interaction, name, copy);
    counted::release(copy);
}

extern "C" fn search_typed(this: Id, _: Sel, _sender: Id) {
    keep_typed(this, SEARCH, "searchText");
    search(this);
}

extern "C" fn replacement_typed(this: Id, _: Sel, _sender: Id) {
    keep_typed(this, REPLACE, "replacementText");
}

extern "C" fn text_changed(this: Id, _: Sel, notice: Id) {
    let changed = runtime::send(notice, "object", &[]);
    let session = session(this);
    if session != 0
        && runtime::responds(session, "searchableObject")
        && runtime::send(session, "searchableObject", &[]) == changed
    {
        runtime::send(session, "invalidateFoundResults", &[]);
    }
}

// ----- Buttons and keys -----

extern "C" fn previous(this: Id, _: Sel, _sender: Id) {
    runtime::send(interaction(this), "findPrevious", &[]);
}

extern "C" fn next(this: Id, _: Sel, _sender: Id) {
    runtime::send(interaction(this), "findNext", &[]);
}

extern "C" fn done(this: Id, _: Sel, _sender: Id) {
    runtime::send(interaction(this), "dismissFindNavigator", &[]);
}

fn replacing(bar: Id, name: &str) {
    let session = session(bar);
    if session == 0 {
        return;
    }
    let query = runtime::send(get_id(bar, SEARCH), "text", &[]);
    let replacement = runtime::send(get_id(bar, REPLACE), "text", &[]);
    let options = get_id(bar, "searchOptionsUsed");
    runtime::send(session, name, &[query, replacement, options]);
    show_count(bar);
}

extern "C" fn replace_one(this: Id, _: Sel, _sender: Id) {
    replacing(
        this,
        "performSingleReplacementWithSearchQuery:replacementString:options:",
    );
}

extern "C" fn replace_all(this: Id, _: Sel, _sender: Id) {
    replacing(this, "replaceAllInstancesWithSearchQuery:replacementString:options:");
}

fn toggle(bar: Id, key: &'static str) {
    property_set(bar, key, u64::from(property_get(bar, key) != Some(1)));
    make_menu(bar);
    search(bar);
}

extern "C" fn toggle_case(this: Id, _: Sel, _sender: Id) {
    toggle(this, MATCH_CASE);
}

extern "C" fn toggle_words(this: Id, _: Sel, _sender: Id) {
    toggle(this, WHOLE_WORDS);
}

/// Return goes to the next result and keeps the keyboard.
extern "C" fn returned(this: Id, selector: Sel, _field: Id) -> bool {
    next(this, selector, 0);
    false
}

extern "C" fn key_commands(_: Id, _: Sel) -> Id {
    let escape = runtime::send(
        runtime::class_named("UIKeyCommand"),
        "keyCommandWithInput:modifierFlags:action:",
        &[string::hand_out("UIKeyInputEscape"), 0, runtime::sel("_doneTapped:")],
    );
    collections::array_autoreleased(&[escape])
}
