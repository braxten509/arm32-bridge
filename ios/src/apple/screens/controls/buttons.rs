//! `UIButton`, `UIRoundedRectButton`, and `UIButtonLabel` state, content, glow, and lifecycle.
//!
//! Used by `super::register`, `screens::storyboard` (`button_take_content`), sibling
//! `button_layout` (`GLOW_TAG`, `center_glow`), and button tests.
//!
//! Uses `super::{button_layout, control, helpers}`, `graphics::{drawing, geometry, layers}`,
//! `screens::views`, `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: glow constants, `per_state!` macro, crate-internal storyboard content
//! helper, `register`, button state/glow/insets/dealloc handlers, and `UIButtonLabel` setters.

use super::auto_layout::own_size_changed;
use super::button_layout;
use super::control::{
    self, control_set_enabled, control_state, set_horizontal_alignment, set_vertical_alignment, state_get, state_set,
    state_set_copied, state_set_kept,
};
use super::helpers::{
    class_is, copied, frame_of, get_flag, get_id, insets_property, new_view, send_point, set_frame, view_class,
};
use super::modern::button_looks::button_state_changed;
use crate::apple::graphics::drawing::{glow_image, symbol_picture_sized};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Tag of a button's pressed glow view (`'prsd'`, matching UIKit).
pub(super) const GLOW_TAG: usize = 0x7072_7364;
const GLOW_FADE_SECONDS: f64 = 0.25;

// `UIButtonType`: the round buttons that come with a picture.
const MORE_ABOUT: isize = 2;
const ABOUT_LIGHT: isize = 3;
const ABOUT_DARK: isize = 4;
const ADD_ONE: isize = 5;
const CLOSE: isize = 7;
/// How large their pictures are, and their lines beside those of other drawings.
const LEGACY_READY_MADE_SIDE: f64 = 22.0;
const READY_MADE_SIDE: f64 = 77.0 / 3.0;
const CLOSE_WIDTH: f64 = 16.0;
const CLOSE_HEIGHT: f64 = 15.0;
const READY_MADE_LINES: f64 = 0.7;

/// Generates Objective-C getter, setter, and current-state accessors for per-state button content.
macro_rules! per_state {
    ($get:ident, $set:ident, $current:ident, $key:literal) => {
        per_state!($get, $set, $current, $key, state_set);
    };
    ($get:ident, $set:ident, $current:ident, $key:literal, $store:ident) => {
        per_state!($get, $set, $current, $key, $store, |_, _| 0);
    };
    ($get:ident, $set:ident, $current:ident, $key:literal, $store:ident, $usual:expr) => {
        extern "C" fn $set(this: Id, _: Sel, value: Id, state: usize) {
            $store(this, $key, state, value);
            content_changed(this, state);
        }
        extern "C" fn $get(this: Id, _: Sel, state: usize) -> Id {
            let usual: fn(Id, usize) -> Id = $usual;
            match state_get(this, $key, state) {
                0 => usual(this, state),
                own => own,
            }
        }
        extern "C" fn $current(this: Id, _: Sel) -> Id {
            $get(this, 0, control_state(this))
        }
    };
}

/// Applies decoded `UIButtonContent` directly for a state during `-initWithCoder:`.
///
/// Stores the value without invoking setters or triggering layout; the decoder marks the button
/// once all archive entries have been loaded.
pub(crate) fn button_take_content(this: Id, key: &str, state: usize, value: Id) {
    match key {
        "title" => state_set(this, "title", state, copied(value)),
        "attributedTitle" => state_set_copied(this, "attributedTitle", state, value),
        "titleColor" => state_set_kept(this, "titleColor", state, value),
        "shadowColor" => state_set(this, "titleShadowColor", state, value),
        "image" => state_set_kept(this, "image", state, value),
        "backgroundImage" => state_set_kept(this, "backgroundImage", state, value),
        _ => {}
    }
    own_size_changed(this);
}

/// Registers `UIButton`, `UIRoundedRectButton`, and `UIButtonLabel` classes and methods.
pub(super) fn register() {
    let button = view_class("UIButton", "UIControl");
    // A nib's "Rounded Rect" button is of UIKit's own subclass.
    view_class("UIRoundedRectButton", "UIButton");
    // A button's title view (-_setupTitleView makes one).
    let button_label = view_class("UIButtonLabel", "UILabel");
    methods(
        button_label,
        &[
            ("setFont:", button_label_set_font as usize),
            ("setLineBreakMode:", button_label_set_int as usize),
            ("setTextAlignment:", button_label_set_int as usize),
            ("setAdjustsFontSizeToFitWidth:", button_label_set_bool as usize),
            ("setMinimumFontSize:", button_label_set_f64 as usize),
            ("setMinimumScaleFactor:", button_label_set_f64 as usize),
            ("setShadowOffset:", button_label_set_size as usize),
        ],
    );
    class_methods(button, &[("buttonWithType:", button_with_type as usize)]);
    methods(
        button,
        &[
            ("buttonType", button_type as usize),
            ("titleLabel", button_layout::button_title_label as usize),
            ("imageView", button_layout::button_image_view as usize),
            ("viewForFirstBaselineLayout", button_baseline_view as usize),
            ("viewForLastBaselineLayout", button_baseline_view as usize),
            ("setTitle:forState:", button_set_title as usize),
            ("titleForState:", button_title_for_state as usize),
            ("currentTitle", button_current_title as usize),
            ("setTitleColor:forState:", button_set_title_color as usize),
            ("titleColorForState:", button_title_color as usize),
            ("currentTitleColor", button_current_title_color as usize),
            ("setTitleShadowColor:forState:", button_set_title_shadow as usize),
            ("titleShadowColorForState:", button_title_shadow as usize),
            ("currentTitleShadowColor", button_current_title_shadow as usize),
            ("setImage:forState:", button_set_image as usize),
            ("imageForState:", button_image as usize),
            ("currentImage", button_current_image as usize),
            (
                "setPreferredSymbolConfiguration:forImageInState:",
                button_set_preferred_symbol as usize,
            ),
            (
                "preferredSymbolConfigurationForImageInState:",
                button_preferred_symbol as usize,
            ),
            (
                "currentPreferredSymbolConfiguration",
                button_current_preferred_symbol as usize,
            ),
            ("setBackgroundImage:forState:", button_set_background_image as usize),
            ("backgroundImageForState:", button_background_image as usize),
            ("currentBackgroundImage", button_current_background_image as usize),
            ("setAttributedTitle:forState:", button_set_attributed_title as usize),
            ("attributedTitleForState:", button_attributed_title as usize),
            ("currentAttributedTitle", button_current_attributed_title as usize),
            ("contentEdgeInsets", button_content_insets as usize),
            ("setContentEdgeInsets:", button_set_content_insets as usize),
            ("titleEdgeInsets", button_title_insets as usize),
            ("setTitleEdgeInsets:", button_set_title_insets as usize),
            ("imageEdgeInsets", button_image_insets as usize),
            ("setImageEdgeInsets:", button_set_image_insets as usize),
            ("adjustsImageWhenHighlighted", button_adjusts_highlighted as usize),
            (
                "setAdjustsImageWhenHighlighted:",
                button_set_adjusts_highlighted_and_lay_out as usize,
            ),
            ("showsTouchWhenHighlighted", button_shows_touch as usize),
            ("setShowsTouchWhenHighlighted:", button_set_shows_touch as usize),
            ("adjustsImageWhenDisabled", button_adjusts_disabled as usize),
            (
                "setAdjustsImageWhenDisabled:",
                button_set_adjusts_disabled_and_lay_out as usize,
            ),
            ("setContentHorizontalAlignment:", button_set_horizontal as usize),
            ("setContentVerticalAlignment:", button_set_vertical as usize),
            ("layoutSubviews", button_layout::button_layout_subviews as usize),
            ("contentRectForBounds:", button_layout::button_content_rect as usize),
            (
                "backgroundRectForBounds:",
                button_layout::button_background_rect as usize,
            ),
            ("imageRectForContentRect:", button_layout::button_image_rect as usize),
            ("titleRectForContentRect:", button_layout::button_title_rect as usize),
            ("reversesTitleShadowWhenHighlighted", button_reverses_shadow as usize),
            (
                "setReversesTitleShadowWhenHighlighted:",
                button_set_reverses_shadow as usize,
            ),
            ("setHighlighted:", button_set_highlighted as usize),
            ("setSelected:", button_set_selected as usize),
            ("setEnabled:", button_set_enabled as usize),
            ("setFrame:", button_layout::button_set_frame as usize),
            ("setBounds:", button_layout::button_set_bounds as usize),
            ("dealloc", button_dealloc as usize),
        ],
    );
    let _ = button_set_type_unused;
}

/// Centers the pressed glow image view inside `button`'s bounds.
pub(super) fn center_glow(button: Id, glow: Id) {
    let size = view_state(button).frame.size;
    send_point(
        glow,
        "setCenter:",
        Point {
            x: size.width / 2.0,
            y: size.height / 2.0,
        },
    );
}

define_property!(button_type, button_set_type_unused, "buttonType", isize, 0);
define_property!(
    button_adjusts_highlighted,
    button_set_adjusts_highlighted,
    "adjustsImageWhenHighlighted",
    bool,
    true
);
define_property!(
    button_adjusts_disabled,
    button_set_adjusts_disabled,
    "adjustsImageWhenDisabled",
    bool,
    true
);
// Kept for the game to read back; the shadow isn't swapped when highlighted.
define_property!(
    button_reverses_shadow,
    button_set_reverses_shadow,
    "reversesTitleShadowWhenHighlighted",
    bool,
    false
);

per_state!(
    button_title_color,
    button_set_title_color,
    button_current_title_color,
    "titleColor",
    state_set_kept,
    button_layout::plain_title_color
);
per_state!(
    button_image,
    button_set_image,
    button_current_image,
    "image",
    state_set_kept
);
per_state!(
    button_preferred_symbol,
    button_set_preferred_symbol,
    button_current_preferred_symbol,
    "preferredSymbolConfiguration",
    state_set_kept,
    button_layout::configured_symbol_configuration
);
per_state!(
    button_background_image,
    button_set_background_image,
    button_current_background_image,
    "backgroundImage",
    state_set_kept
);
per_state!(
    button_title_shadow,
    button_set_title_shadow,
    button_current_title_shadow,
    "titleShadowColor"
);
per_state!(
    button_attributed_title,
    button_set_attributed_title,
    button_current_attributed_title,
    "attributedTitle",
    state_set_copied
);

insets_property!(
    button_content_insets,
    button_set_content_insets,
    "contentEdgeInsets",
    lay_out_again
);
insets_property!(
    button_title_insets,
    button_set_title_insets,
    "titleEdgeInsets",
    lay_out_again
);
insets_property!(
    button_image_insets,
    button_set_image_insets,
    "imageEdgeInsets",
    lay_out_again
);

fn lay_out_again(this: Id) {
    button_state_changed(this);
    own_size_changed(this);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Marks the button for layout after a content change, laying out immediately if visible.
fn content_changed(this: Id, state: usize) {
    own_size_changed(this);
    runtime::send(this, "setNeedsLayout", &[]);
    if state != 0 && state == control_state(this) {
        runtime::send(this, "layoutIfNeeded", &[]);
    }
}

extern "C" fn button_set_title(this: Id, _: Sel, title: Id, state: usize) {
    state_set(this, "title", state, copied(title));
    content_changed(this, state);
}

extern "C" fn button_title_for_state(this: Id, _: Sel, state: usize) -> Id {
    state_get(this, "title", state)
}

extern "C" fn button_current_title(this: Id, _: Sel) -> Id {
    state_get(this, "title", control_state(this))
}

/// Whether `method` is this file's own answer to which view a line of text stands in.
pub(super) fn is_own_line_view(method: usize) -> bool {
    method == button_baseline_view as usize
}

extern "C" fn button_baseline_view(this: Id, _: Sel) -> Id {
    button_layout::button_title_view(this)
}

extern "C" fn button_with_type(class: Class, _: Sel, kind: isize) -> Id {
    let button = new_view(class, Rect::default());
    property_set(button, "buttonType", kind as u64);
    show_ready_made(button, kind);
    button
}

/// Gives the round "i", "+" and "x" buttons their picture, colors and size, unless they show something already.
pub(crate) fn show_ready_made(button: Id, kind: isize) {
    let drawing = match kind {
        MORE_ABOUT..=ABOUT_DARK => "info.circle",
        ADD_ONE => "plus.circle",
        CLOSE => "xmark.circle.fill",
        _ => return,
    };
    if state_get(button, "image", 0) != 0 {
        return;
    }
    let size = match kind {
        CLOSE => Size {
            width: CLOSE_WIDTH,
            height: CLOSE_HEIGHT,
        },
        _ if built_for_ios6() => Size {
            width: LEGACY_READY_MADE_SIDE,
            height: LEGACY_READY_MADE_SIDE,
        },
        _ => Size {
            width: READY_MADE_SIDE,
            height: READY_MADE_SIDE,
        },
    };
    let picture = symbol_picture_sized(drawing, size, READY_MADE_LINES);
    state_set_kept(button, "image", 0, picture);
    // Before iOS 7 the letter had one of two colors of its own.
    let color = match kind {
        ABOUT_LIGHT if built_for_ios6() => "whiteColor",
        ABOUT_DARK if built_for_ios6() => "darkGrayColor",
        CLOSE => "grayColor",
        _ => "",
    };
    if !color.is_empty() {
        let color = runtime::send(runtime::class_named("UIColor"), color, &[]);
        runtime::send(button, "setTintColor:", &[color]);
    }
    let frame = frame_of(button);
    if frame.size.width == 0.0 && frame.size.height == 0.0 {
        set_frame(
            button,
            Rect::new(frame.origin.x, frame.origin.y, size.width, size.height),
        );
    }
    content_changed(button, 0);
}

extern "C" fn button_shows_touch(this: Id, _: Sel) -> bool {
    get_flag(this, "showsTouchWhenHighlighted", false)
}

/// Updates highlight state, animates the touch glow if enabled, and requests button layout.
extern "C" fn button_set_highlighted(this: Id, _: Sel, value: u8) {
    property_set(this, "highlighted", (value != 0) as u64);
    if get_flag(this, "showsTouchWhenHighlighted", false) {
        let glow = runtime::send(this, "viewWithTag:", &[GLOW_TAG]);
        if glow != 0 {
            center_glow(this, glow);
            if value != 0 {
                send_struct(glow, "setAlpha:", 1.0f64);
            } else {
                let uiview = runtime::class_named("UIView");
                runtime::send(uiview, "beginAnimations:context:", &[0, 0]);
                send_struct(uiview, "setAnimationDuration:", GLOW_FADE_SECONDS);
                send_struct(glow, "setAlpha:", 0.0f64);
                runtime::send(uiview, "commitAnimations", &[]);
            }
        }
    }
    lay_out_again(this);
}

/// Adds or removes the centered pressed glow image view (`GLOW_TAG`).
extern "C" fn button_set_shows_touch(this: Id, _: Sel, value: u8) {
    if get_flag(this, "showsTouchWhenHighlighted", false) == (value != 0) {
        return;
    }
    property_set(this, "showsTouchWhenHighlighted", (value != 0) as u64);
    let glow = runtime::send(this, "viewWithTag:", &[GLOW_TAG]);
    if value == 0 {
        if glow != 0 {
            runtime::send(glow, "removeFromSuperview", &[]);
        }
        return;
    }
    if glow != 0 {
        return;
    }
    let image_view = runtime::send(
        runtime::alloc_instance(runtime::class_named("UIImageView")),
        "initWithImage:",
        &[glow_image()],
    );
    runtime::send(image_view, "setUserInteractionEnabled:", &[0]);
    runtime::send(image_view, "setOpaque:", &[0]);
    runtime::send(image_view, "setTag:", &[GLOW_TAG]);
    let pressed = get_flag(this, "highlighted", false);
    send_struct(image_view, "setAlpha:", if pressed { 1.0f64 } else { 0.0 });
    center_glow(this, image_view);
    // Below the button's picture view, if it has one (the title stays on top).
    match get_id(this, "imageView") {
        0 => runtime::send(this, "addSubview:", &[image_view]),
        picture => runtime::send(this, "insertSubview:belowSubview:", &[image_view, picture]),
    };
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn button_set_selected(this: Id, _: Sel, value: u8) {
    property_set(this, "selected", (value != 0) as u64);
    lay_out_again(this);
}

extern "C" fn button_set_enabled(this: Id, selector: Sel, value: u8) {
    control_set_enabled(this, selector, value);
    lay_out_again(this);
}

/// Updates horizontal alignment, syncs the title label's alignment, and requests layout.
extern "C" fn button_set_horizontal(this: Id, selector: Sel, value: isize) {
    set_horizontal_alignment(this, selector, value);
    let label = get_id(this, "titleLabel");
    if label != 0 {
        property_set(label, "textAlignment", button_layout::title_alignment(value));
    }
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn button_set_vertical(this: Id, selector: Sel, value: isize) {
    set_vertical_alignment(this, selector, value);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Updates highlight darkening and triggers layout so part draw modes refresh.
extern "C" fn button_set_adjusts_highlighted_and_lay_out(this: Id, selector: Sel, value: u8) {
    button_set_adjusts_highlighted(this, selector, value);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn button_set_adjusts_disabled_and_lay_out(this: Id, selector: Sel, value: u8) {
    button_set_adjusts_disabled(this, selector, value);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Releases button subview references and retained per-state images before `UIControl` dealloc.
extern "C" fn button_dealloc(this: Id, selector: Sel) {
    for key in ["backgroundView", "imageView"] {
        let view = get_id(this, key);
        if view != 0 {
            runtime::send(view, "setImage:", &[0]);
        }
    }
    let kept = control::take_kept_state_values(this);
    // Outside the lock: letting go may clean a picture up.
    for picture in kept {
        counted::release(picture);
    }
    for key in ["backgroundView", "imageView", "titleLabel"] {
        let view = get_id(this, key);
        if view != 0 {
            property_set(this, key, 0);
            counted::release(view);
        }
    }
    let class = runtime::class_named("UIControl");
    let imp = lock().lookup(class, selector);
    if let Some(imp) = imp {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel)>(imp)(this, selector) }
    }
}

/// Invokes `UILabel`'s own setter implementation as `[super set...:]` from `UIButtonLabel`.
fn label_super<Value>(this: Id, selector: Sel, value: Value) {
    let class = runtime::class_named("UILabel");
    let imp = lock().lookup(class, selector);
    if let Some(imp) = imp {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Value)>(imp)(this, selector, value) }
    }
}

/// Notifies an enclosing `UIButton` that its title label's sizing attributes changed.
fn title_attributes_changed(label: Id) {
    let button = view_state(label).superview;
    if class_is(button, "UIButton") {
        lay_out_again(button);
    }
}

extern "C" fn button_label_set_font(this: Id, selector: Sel, label_font: Id) {
    let changed = get_id(this, "font") != label_font;
    label_super(this, selector, label_font);
    if changed {
        title_attributes_changed(this);
    }
}

extern "C" fn button_label_set_int(this: Id, selector: Sel, value: isize) {
    label_super(this, selector, value);
    title_attributes_changed(this);
}

extern "C" fn button_label_set_bool(this: Id, selector: Sel, value: u8) {
    label_super(this, selector, value);
    title_attributes_changed(this);
}

extern "C" fn button_label_set_f64(this: Id, selector: Sel, value: f64) {
    label_super(this, selector, value);
    title_attributes_changed(this);
}

extern "C" fn button_label_set_size(this: Id, selector: Sel, value: Size) {
    label_super(this, selector, value);
    title_attributes_changed(this);
}
