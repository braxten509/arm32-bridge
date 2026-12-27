//! `UISearchTextField` and `UISearchToken`: a search field whose first words can be tokens.
//!
//! Used by `super` and `super::bar`. Uses `super::suggestions`, `controls::{fonts, helpers}`,
//! `core_data`, `graphics::geometry`, `shared` and `apple_objects::runtime`.
//!
//! Tokens stand before the text as capsules in the field's left view; deleting back into them takes the last
//! one away. Positions of tokens are our own, since they are no letters of the text.
//!
//! Main parts, in order: `register`, the token class, the tokens of a field, and their drawing.

use super::suggestions;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::fonts::{font, text_size, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{get_flag, get_id, new_view_named, set_frame, view_class};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TOKEN_SIZE: f64 = 15.0;
const TOKEN_HEIGHT: f64 = 24.0;
const GAP: f64 = 4.0;
const WIDEST: f64 = 240.0;
/// `UITextFieldViewModeAlways`.
const ALWAYS: usize = 3;

pub(super) fn register() {
    let token = define_class("UISearchToken", "NSObject", 8);
    class_methods(token, &[("tokenWithIcon:text:", make_token as usize)]);
    methods(
        token,
        &[
            ("representedObject", represented as usize),
            ("setRepresentedObject:", set_represented as usize),
        ],
    );
    let field = view_class("UISearchTextField", "UITextField");
    methods(
        field,
        &[
            ("tokens", tokens as usize),
            ("setTokens:", set_tokens as usize),
            ("insertToken:atIndex:", insert as usize),
            ("removeTokenAtIndex:", remove as usize),
            ("positionOfTokenAtIndex:", position_of as usize),
            ("tokensInRange:", tokens_in as usize),
            ("textualRange", textual_range as usize),
            ("replaceTextualPortionOfRange:withToken:atIndex:", replace as usize),
            ("tokenBackgroundColor", background as usize),
            ("setTokenBackgroundColor:", set_background as usize),
            ("allowsDeletingTokens", allows_deleting as usize),
            ("setAllowsDeletingTokens:", set_allows_deleting as usize),
            ("allowsCopyingTokens", allows_copying as usize),
            ("setAllowsCopyingTokens:", set_allows_copying as usize),
            ("searchSuggestions", search_suggestions as usize),
            ("setSearchSuggestions:", set_search_suggestions as usize),
            ("deleteBackward", delete_backward as usize),
            ("gamebridgeSuggestionPicked:", picked as usize),
        ],
    );
}

// ----- Tokens -----

extern "C" fn make_token(class: Class, _: Sel, icon: Id, text: Id) -> Id {
    let token = runtime::alloc_instance(class);
    property_set_object(token, "icon", icon);
    let own = if text == 0 { 0 } else { runtime::send(text, "copy", &[]) };
    property_set_object(token, "text", own);
    counted::release(own);
    counted::autorelease(token)
}

extern "C" fn represented(this: Id, _: Sel) -> Id {
    get_id(this, "representedObject")
}

extern "C" fn set_represented(this: Id, _: Sel, value: Id) {
    property_set_object(this, "representedObject", value);
}

// ----- The field -----

fn list(field: Id) -> Vec<Id> {
    collections::array_items(get_id(field, "tokens"))
}

fn keep_list(field: Id, tokens: &[Id]) {
    let array = collections::array_from(tokens);
    property_set_object(field, "tokens", array);
    counted::release(array);
    draw(field);
}

extern "C" fn tokens(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&list(this))
}

extern "C" fn set_tokens(this: Id, _: Sel, value: Id) {
    keep_list(this, &collections::array_items(value));
}

extern "C" fn insert(this: Id, _: Sel, token: Id, index: usize) {
    let mut tokens = list(this);
    if token != 0 {
        tokens.insert(index.min(tokens.len()), token);
        keep_list(this, &tokens);
    }
}

extern "C" fn remove(this: Id, _: Sel, index: usize) {
    let mut tokens = list(this);
    if index < tokens.len() {
        tokens.remove(index);
        keep_list(this, &tokens);
    }
}

extern "C" fn position_of(_this: Id, _: Sel, index: usize) -> Id {
    let position = runtime::alloc_instance(runtime::class_named("UITextPosition"));
    property_set(position, "offset", 0);
    property_set(position, "tokenIndex", index as u64);
    counted::autorelease(position)
}

/// The tokens a range reaches over: one made from a token's own position.
extern "C" fn tokens_in(this: Id, _: Sel, range: Id) -> Id {
    let index_of = |name: &str| {
        let position = if range == 0 { 0 } else { runtime::send(range, name, &[]) };
        property_get(position, "tokenIndex").map(|index| index as usize)
    };
    let tokens = list(this);
    let found: Vec<Id> = match index_of("start") {
        Some(start) => {
            let end = index_of("end").unwrap_or(tokens.len()).max(start + 1);
            tokens.into_iter().skip(start).take(end - start).collect()
        }
        None => Vec::new(),
    };
    collections::array_autoreleased(&found)
}

/// The text without the tokens: all of the field's letters.
extern "C" fn textual_range(this: Id, _: Sel) -> Id {
    let start = runtime::send(this, "beginningOfDocument", &[]);
    let end = runtime::send(this, "endOfDocument", &[]);
    runtime::send(this, "textRangeFromPosition:toPosition:", &[start, end])
}

extern "C" fn replace(this: Id, selector: Sel, range: Id, token: Id, index: usize) {
    if range != 0 {
        let nothing = string::hand_out("");
        runtime::send(this, "replaceRange:withText:", &[range, nothing]);
    }
    insert(this, selector, token, index);
}

extern "C" fn background(this: Id, _: Sel) -> Id {
    get_id(this, "tokenBackgroundColor")
}

extern "C" fn set_background(this: Id, _: Sel, color: Id) {
    property_set_object(this, "tokenBackgroundColor", color);
    draw(this);
}

extern "C" fn allows_deleting(this: Id, _: Sel) -> bool {
    get_flag(this, "allowsDeletingTokens", true)
}

extern "C" fn set_allows_deleting(this: Id, _: Sel, value: bool) {
    property_set(this, "allowsDeletingTokens", value.into());
}

extern "C" fn allows_copying(this: Id, _: Sel) -> bool {
    get_flag(this, "allowsCopyingTokens", true)
}

extern "C" fn set_allows_copying(this: Id, _: Sel, value: bool) {
    property_set(this, "allowsCopyingTokens", value.into());
}

/// Deleting with nothing left to delete takes away the last token.
extern "C" fn delete_backward(this: Id, selector: Sel) {
    let text = runtime::send(this, "text", &[]);
    let is_empty = text == 0 || string::get(text).is_empty();
    let mut tokens = list(this);
    if is_empty && !tokens.is_empty() && allows_deleting(this, selector) {
        tokens.pop();
        keep_list(this, &tokens);
        super::bar::report(runtime::send(this, "superview", &[]));
        return;
    }
    let parent = runtime::class_named("UITextField");
    let above = runtime::lock().lookup(parent, selector);
    if let Some(above) = above {
        // SAFETY: `-deleteBackward` takes and answers nothing.
        let above: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(above) };
        above(this, selector);
    }
}

// ----- Suggestions -----

extern "C" fn search_suggestions(this: Id, _: Sel) -> Id {
    get_id(this, "searchSuggestions")
}

/// A field on its own lists its suggestions under itself.
extern "C" fn set_search_suggestions(this: Id, _: Sel, value: Id) {
    property_set_object(this, "searchSuggestions", value);
    suggestions::drop_down(this, &collections::array_items(value));
}

extern "C" fn picked(this: Id, _: Sel, suggestion: Id) {
    suggestions::drop_down(this, &[]);
    let listener = get_id(this, "delegate");
    let message = "searchTextField:didSelectSuggestion:";
    if listener != 0 && runtime::responds(listener, message) {
        runtime::send(listener, message, &[this, suggestion]);
    }
}

// ----- Drawing -----

/// Draws the tokens into the field's left view.
fn draw(field: Id) {
    let tokens = list(field);
    if tokens.is_empty() {
        runtime::send(field, "setLeftView:", &[0]);
        return;
    }
    let holder = new_view_named("UIView", Rect::default());
    let letters = font(SYSTEM_FONT, TOKEN_SIZE);
    let fill = match get_id(field, "tokenBackgroundColor") {
        0 => runtime::send(runtime::class_named("UIColor"), "tertiarySystemFillColor", &[]),
        own => own,
    };
    let mut left = 0.0;
    for token in tokens {
        let text = get_id(token, "text");
        let words = if text == 0 { String::new() } else { string::get(text) };
        let icon = get_id(token, "icon");
        let mark = if icon == 0 { 0.0 } else { 18.0 };
        let wide = (text_size(&words, letters, WIDEST, 1).width.ceil() + mark + 12.0).min(WIDEST);
        let capsule = new_view_named("UIView", Rect::new(left, 0.0, wide, TOKEN_HEIGHT));
        runtime::send(capsule, "setBackgroundColor:", &[fill]);
        send_struct(runtime::send(capsule, "layer", &[]), "setCornerRadius:", 6.0f64);
        if icon != 0 {
            let picture = new_view_named("UIImageView", Rect::new(6.0, 5.0, 14.0, 14.0));
            runtime::send(picture, "setContentMode:", &[1]);
            runtime::send(picture, "setImage:", &[icon]);
            runtime::send(capsule, "addSubview:", &[picture]);
            counted::release(picture);
        }
        let label = new_view_named("UILabel", Rect::new(6.0 + mark, 0.0, wide - mark - 12.0, TOKEN_HEIGHT));
        runtime::send(label, "setFont:", &[letters]);
        runtime::send(label, "setText:", &[text]);
        runtime::send(capsule, "addSubview:", &[label]);
        counted::release(label);
        runtime::send(holder, "addSubview:", &[capsule]);
        counted::release(capsule);
        left += wide + GAP;
    }
    set_frame(holder, Rect::new(0.0, 0.0, left, TOKEN_HEIGHT));
    runtime::send(field, "setLeftViewMode:", &[ALWAYS]);
    runtime::send(field, "setLeftView:", &[holder]);
    counted::release(holder);
}
