//! `UITextField` and `UITextView` properties, keyboard traits, and selection ranges.
//!
//! Used by `super::register` during UIKit control setup (`register_text_field` and
//! `register_text_view`) while live editing and first-responder behavior stay in `screens::typing`.
//!
//! Uses `super::{fonts, helpers, labels}`, `core_data::string`, `graphics::geometry`,
//! `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: font default constant, `Range` struct, `register_text_field` and
//! `register_text_view`, shared keyboard method table, and text input property handlers.

use super::auto_layout::own_size_changed;
use super::fonts::{font, SYSTEM_FONT};
use super::helpers::{get_id, super_init_frame, view_class, Insets};
use super::labels;
use crate::apple::core_data::{attributed, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{Class, Id, Sel};

const DEFAULT_TEXT_FIELD_FONT_SIZE: f64 = 12.0;
const FIELD_HORIZONTAL_PADDING: f64 = 6.0;
const CLEAR_BUTTON_SIZE: f64 = 19.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Range {
    location: usize,
    length: usize,
}

/// Registers the `UITextField` class (`UIControl` subclass) and its text input methods.
pub(super) fn register_text_field() {
    let field = view_class("UITextField", "UIControl");
    labels::install_text_common(field);
    labels::install_adjusts_font_methods(field);
    install_keyboard_text(field);
    methods(
        field,
        &[
            ("initWithFrame:", text_field_init_with_frame as usize),
            ("text", text_or_empty as usize),
            ("font", text_field_font as usize),
            ("placeholder", text_placeholder as usize),
            ("setPlaceholder:", text_set_placeholder as usize),
            ("attributedPlaceholder", text_attributed_placeholder as usize),
            ("setAttributedPlaceholder:", text_set_attributed_placeholder as usize),
            ("borderStyle", text_border as usize),
            ("setBorderStyle:", text_set_border as usize),
            ("clearButtonMode", text_clear_mode as usize),
            ("setClearButtonMode:", text_set_clear_mode as usize),
            ("clearsOnBeginEditing", text_clears_on_begin as usize),
            ("setClearsOnBeginEditing:", text_set_clears_on_begin as usize),
            ("clearsOnInsertion", text_clears_on_insertion as usize),
            ("setClearsOnInsertion:", text_set_clears_on_insertion as usize),
            ("allowsEditingTextAttributes", text_allows_attributes as usize),
            ("setAllowsEditingTextAttributes:", text_set_allows_attributes as usize),
            ("typingAttributes", text_typing_attributes as usize),
            ("setTypingAttributes:", text_set_typing_attributes as usize),
            ("isEditing", text_is_editing as usize),
            ("leftView", text_left_view as usize),
            ("setLeftView:", text_set_left_view as usize),
            ("rightView", text_right_view as usize),
            ("setRightView:", text_set_right_view as usize),
            ("leftViewMode", text_left_view_mode as usize),
            ("setLeftViewMode:", text_set_left_view_mode as usize),
            ("rightViewMode", text_right_view_mode as usize),
            ("setRightViewMode:", text_set_right_view_mode as usize),
            ("background", text_background as usize),
            ("setBackground:", text_set_background as usize),
            ("disabledBackground", text_disabled_background as usize),
            ("setDisabledBackground:", text_set_disabled_background as usize),
            ("borderRectForBounds:", rect_identity as usize),
            ("textRectForBounds:", rect_inset_for_text as usize),
            ("placeholderRectForBounds:", rect_inset_for_text as usize),
            ("editingRectForBounds:", rect_inset_for_text as usize),
            ("clearButtonRectForBounds:", rect_clear_button as usize),
            ("leftViewRectForBounds:", rect_left_view as usize),
            ("rightViewRectForBounds:", rect_right_view as usize),
            ("drawTextInRect:", ignore_rect as usize),
            ("drawPlaceholderInRect:", ignore_rect as usize),
        ],
    );
}

/// Registers the `UITextView` class (`UIScrollView` subclass) and its text input methods.
pub(super) fn register_text_view() {
    let text_view = view_class("UITextView", "UIScrollView");
    labels::install_text_common(text_view);
    install_keyboard_text(text_view);
    methods(
        text_view,
        &[
            ("initWithFrame:", text_view_init_with_frame as usize),
            ("text", text_or_empty as usize),
            ("hasText", text_has_text as usize),
            ("font", text_field_font as usize),
            ("attributedText", text_attributed_text as usize),
            ("setAttributedText:", text_set_attributed_text as usize),
            ("allowsEditingTextAttributes", text_allows_attributes as usize),
            ("setAllowsEditingTextAttributes:", text_set_allows_attributes as usize),
            ("clearsOnInsertion", text_clears_on_insertion as usize),
            ("setClearsOnInsertion:", text_set_clears_on_insertion as usize),
            ("typingAttributes", text_typing_attributes as usize),
            ("setTypingAttributes:", text_set_typing_attributes as usize),
            ("isEditable", text_editable as usize),
            ("setEditable:", text_set_editable as usize),
            ("isSelectable", text_selectable as usize),
            ("setSelectable:", text_set_selectable as usize),
            ("selectedRange", text_selected_range as usize),
            ("setSelectedRange:", text_set_selected_range as usize),
            ("scrollRangeToVisible:", text_scroll_range as usize),
            ("dataDetectorTypes", text_data_detectors as usize),
            ("setDataDetectorTypes:", text_set_data_detectors as usize),
            ("setTextContainerInset:", ignore_insets as usize),
        ],
    );
}

fn install_keyboard_text(class: Class) {
    methods(
        class,
        &[
            ("delegate", text_delegate as usize),
            ("setDelegate:", text_set_delegate as usize),
            ("keyboardType", text_keyboard_type as usize),
            ("setKeyboardType:", text_set_keyboard_type as usize),
            ("returnKeyType", text_return_key as usize),
            ("setReturnKeyType:", text_set_return_key as usize),
            ("keyboardAppearance", text_appearance as usize),
            ("setKeyboardAppearance:", text_set_appearance as usize),
            ("autocorrectionType", text_autocorrection as usize),
            ("setAutocorrectionType:", text_set_autocorrection as usize),
            ("autocapitalizationType", text_autocapitalization as usize),
            ("setAutocapitalizationType:", text_set_autocapitalization as usize),
            ("spellCheckingType", text_spell_checking as usize),
            ("setSpellCheckingType:", text_set_spell_checking as usize),
            ("isSecureTextEntry", text_secure as usize),
            ("setSecureTextEntry:", text_set_secure as usize),
            ("enablesReturnKeyAutomatically", text_auto_return as usize),
            ("setEnablesReturnKeyAutomatically:", text_set_auto_return as usize),
            ("inputAccessoryView", text_accessory as usize),
            ("setInputAccessoryView:", text_set_accessory as usize),
            ("inputView", text_input_view as usize),
            ("setInputView:", text_set_input_view as usize),
            // Editing (becomeFirstResponder and the rest) lives in screens::typing.
            ("reloadInputViews", stubs::return_nothing as usize),
            ("selectedTextRange", stubs::return_nil as usize),
            ("setSelectedTextRange:", stubs::ignore_object as usize),
            ("beginningOfDocument", stubs::return_nil as usize),
            ("endOfDocument", stubs::return_nil as usize),
            ("textRangeFromPosition:toPosition:", nil_with_two_objects as usize),
            ("positionFromPosition:offset:", stubs::return_nil as usize),
        ],
    );
}

define_property!(text_delegate, text_set_delegate, "delegate", assign, 0);
define_property!(text_placeholder, text_store_placeholder, "placeholder", id, 0);
define_property!(text_keyboard_type, text_set_keyboard_type, "keyboardType", isize, 0);
define_property!(text_return_key, text_set_return_key, "returnKeyType", isize, 0);
define_property!(text_appearance, text_set_appearance, "keyboardAppearance", isize, 0);
define_property!(
    text_autocorrection,
    text_set_autocorrection,
    "autocorrectionType",
    isize,
    0
);
define_property!(
    text_autocapitalization,
    text_set_autocapitalization,
    "autocapitalizationType",
    isize,
    0
);
define_property!(
    text_spell_checking,
    text_set_spell_checking,
    "spellCheckingType",
    isize,
    0
);
define_property!(text_secure, text_set_secure, "secureTextEntry", bool, false);
define_property!(
    text_auto_return,
    text_set_auto_return,
    "enablesReturnKeyAutomatically",
    bool,
    false
);
define_property!(text_accessory, text_set_accessory, "inputAccessoryView", id, 0);
define_property!(text_input_view, text_set_input_view, "inputView", id, 0);
define_property!(text_border, text_store_border, "borderStyle", isize, 0);
define_property!(text_clear_mode, text_set_clear_mode, "clearButtonMode", isize, 0);
define_property!(
    text_clears_on_begin,
    text_set_clears_on_begin,
    "clearsOnBeginEditing",
    bool,
    false
);
define_property!(text_editable, text_set_editable, "editable", bool, true);
define_property!(text_selectable, text_set_selectable, "selectable", bool, true);
define_property!(
    text_clears_on_insertion,
    text_set_clears_on_insertion,
    "clearsOnInsertion",
    bool,
    false
);
define_property!(
    text_allows_attributes,
    text_set_allows_attributes,
    "allowsEditingTextAttributes",
    bool,
    false
);
define_property!(
    text_typing_attributes,
    text_set_typing_attributes,
    "typingAttributes",
    copy,
    0
);
define_property!(text_left_view, text_set_left_view, "leftView", id, 0);
define_property!(text_right_view, text_set_right_view, "rightView", id, 0);
define_property!(text_left_view_mode, text_set_left_view_mode, "leftViewMode", isize, 0);
define_property!(
    text_right_view_mode,
    text_set_right_view_mode,
    "rightViewMode",
    isize,
    0
);
define_property!(text_background, text_set_background, "backgroundImage", id, 0);
define_property!(
    text_disabled_background,
    text_set_disabled_background,
    "disabledBackground",
    id,
    0
);
define_property!(
    text_data_detectors,
    text_set_data_detectors,
    "dataDetectorTypes",
    isize,
    0
);

extern "C" fn text_set_placeholder(this: Id, selector: Sel, value: Id) {
    text_store_placeholder(this, selector, value);
    own_size_changed(this);
}

extern "C" fn text_set_border(this: Id, selector: Sel, style: isize) {
    text_store_border(this, selector, style);
    own_size_changed(this);
}

extern "C" fn text_attributed_placeholder(this: Id, _: Sel) -> Id {
    get_id(this, "attributedPlaceholder")
}

extern "C" fn text_set_attributed_placeholder(this: Id, _: Sel, value: Id) {
    property_set_object(this, "attributedPlaceholder", value);
    if value != 0 {
        property_set_object(this, "placeholder", string::make(&attributed::text(value)));
    }
    own_size_changed(this);
}

extern "C" fn text_attributed_text(this: Id, _: Sel) -> Id {
    get_id(this, "attributedText")
}

extern "C" fn text_set_attributed_text(this: Id, _: Sel, value: Id) {
    property_set_object(this, "attributedText", value);
    let plain = if value == 0 {
        string::make("")
    } else {
        string::make(&attributed::text(value))
    };
    property_set_object(this, "text", plain);
    own_size_changed(this);
}

extern "C" fn text_has_text(this: Id, _: Sel) -> bool {
    !string::get(get_id(this, "text")).is_empty()
}

extern "C" fn text_is_editing(this: Id, _: Sel) -> bool {
    property_get(this, "firstResponder").unwrap_or(0) != 0
}

extern "C" fn rect_identity(_this: Id, _: Sel, bounds: Rect) -> Rect {
    bounds
}

extern "C" fn rect_inset_for_text(_this: Id, _: Sel, bounds: Rect) -> Rect {
    Rect::new(
        bounds.origin.x + FIELD_HORIZONTAL_PADDING,
        bounds.origin.y,
        (bounds.size.width - FIELD_HORIZONTAL_PADDING * 2.0).max(0.0),
        bounds.size.height,
    )
}

extern "C" fn rect_clear_button(_this: Id, _: Sel, bounds: Rect) -> Rect {
    Rect::new(
        (bounds.origin.x + bounds.size.width - CLEAR_BUTTON_SIZE - FIELD_HORIZONTAL_PADDING).max(bounds.origin.x),
        bounds.origin.y + (bounds.size.height - CLEAR_BUTTON_SIZE).max(0.0) * 0.5,
        CLEAR_BUTTON_SIZE,
        CLEAR_BUTTON_SIZE,
    )
}

extern "C" fn rect_left_view(this: Id, _: Sel, bounds: Rect) -> Rect {
    let view = get_id(this, "leftView");
    if view == 0 {
        return Rect::default();
    }
    let size = crate::apple::screens::views::view_state(view).frame.size;
    Rect::new(
        bounds.origin.x,
        bounds.origin.y + (bounds.size.height - size.height).max(0.0) * 0.5,
        size.width,
        size.height,
    )
}

extern "C" fn rect_right_view(this: Id, _: Sel, bounds: Rect) -> Rect {
    let view = get_id(this, "rightView");
    if view == 0 {
        return Rect::default();
    }
    let size = crate::apple::screens::views::view_state(view).frame.size;
    Rect::new(
        (bounds.origin.x + bounds.size.width - size.width).max(bounds.origin.x),
        bounds.origin.y + (bounds.size.height - size.height).max(0.0) * 0.5,
        size.width,
        size.height,
    )
}

extern "C" fn ignore_rect(_this: Id, _: Sel, _rect: Rect) {}

extern "C" fn text_or_empty(this: Id, _: Sel) -> Id {
    match get_id(this, "text") {
        0 => string::make(""),
        text => text,
    }
}

extern "C" fn text_field_font(this: Id, _: Sel) -> Id {
    match get_id(this, "font") {
        0 => font(SYSTEM_FONT, DEFAULT_TEXT_FIELD_FONT_SIZE),
        field_font => field_font,
    }
}

extern "C" fn text_selected_range(this: Id, _: Sel) -> Range {
    Range {
        location: property_get(this, "selectedRange").unwrap_or(0) as usize,
        length: property_get(this, "selectedRange.length").unwrap_or(0) as usize,
    }
}

extern "C" fn text_set_selected_range(this: Id, _: Sel, range: Range) {
    property_set(this, "selectedRange", range.location as u64);
    property_set(this, "selectedRange.length", range.length as u64);
}

extern "C" fn text_scroll_range(_this: Id, _: Sel, _range: Range) {}

extern "C" fn text_view_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    property_set(this, "numberOfLines", 0);
    property_set(this, "editable", 1);
    this
}

/// Initializes a `UITextField` without marking it undrawn because `typing` draws it.
extern "C" fn text_field_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    this
}

extern "C" fn nil_with_two_objects(_this: Id, _: Sel, _first: Id, _second: Id) -> Id {
    0
}

extern "C" fn ignore_insets(_this: Id, _: Sel, _insets: Insets) {}
