//! The sizes views ask for themselves (`intrinsicContentSize`), and how strongly.
//!
//! Used by `super::{gathering, places, solve, stacks, fitting}`. Uses `super::holding`,
//! `super::super::{button_layout, control, fonts, helpers}`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::views`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, asking for sizes and strengths, text with several lines, the
//! line text stands on, and the sizes of Apple's own controls.

use std::cell::RefCell;

use super::super::button_layout::{button_shown_image, title_shown, usual_font};
use super::super::control::control_state;
use super::super::fonts::{font, text_size, SYSTEM_FONT};
use super::super::helpers::{class_is, get_float, get_id, set_float, text_of, Insets};
use super::super::modern::configured_button::configured_size;
use super::super::sliders;
use super::super::spinners::side_of;
use super::super::{buttons, segmented_control};
use super::holding::{in_use, layout_changed, own_size_changed};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::views::{
    image_info, image_points, image_view_resolved_highlighted_image, image_view_resolved_image, image_view_shown,
    screen_points, view_state,
};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIViewNoIntrinsicMetric`: no size of its own in this direction.
const NO_SIZE: f64 = -1.0;
const NOTHING: Size = Size {
    width: NO_SIZE,
    height: NO_SIZE,
};
const HUGGING: f64 = 250.0;
const COMPRESSION: f64 = 750.0;
/// Controls that never stretch, and controls that only stretch in width.
const STIFF: &[&str] = &["UISwitch", "UIStepper", "UIActivityIndicatorView"];
const STIFF_DOWN: &[&str] = &["UISlider", "UIProgressView", "UISegmentedControl", "UIPageControl"];
const STRENGTHS: [[&str; 2]; 2] = [
    ["huggingPriority.h", "huggingPriority.v"],
    ["compressionPriority.h", "compressionPriority.v"],
];
/// Apple's controls that fit in the size they ask for, however much room there is.
const FITS_ITS_OWN_SIZE: [&str; 4] = ["UIButton", "UITextField", "UIProgressView", "UIActivityIndicatorView"];
const MOST_WIDTH: &str = "preferredMaxLayoutWidth";

thread_local! {
    /// The views that are being asked for their size right now.
    static ASKED: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
}

const PROGRESS_HEIGHT: f64 = 4.0;
const PROGRESS_BAR_HEIGHT: f64 = 5.0 / 3.0;
const BAR_HEIGHT: f64 = 44.0;
const TAB_BAR_HEIGHT: f64 = 49.0;
/// With the looks of iOS 26, for the tab bar and the navigation bar.
const NEWER_TAB_BAR_HEIGHT: f64 = 83.0;
const NEWER_NAVIGATION_HEIGHT: f64 = 54.0;
/// What a button without anything in it asks for, and the room above and below a title.
const EMPTY_BUTTON: Size = Size {
    width: 30.0,
    height: 34.0,
};
const EMPTY_SYSTEM_BUTTON: Size = Size {
    width: 30.0,
    height: 30.0,
};
const SYSTEM_BUTTON_TYPE: u64 = 1;
const CLOSE_BUTTON_TYPE: u64 = 7;
const TITLE_ROOM: f64 = 12.0;
const BUTTON_TEXT_SIZE: f64 = 17.0;
/// `UITextBorderStyle` values and their horizontal/minimum-height padding.
const LINE_BORDER: u64 = 1;
const BEZEL_BORDER: u64 = 2;
const ROUNDED_BORDER: u64 = 3;
const TEXT_BOX_ROOM: f64 = 5.0;
const LINE_BOX_ROOM: f64 = 8.0;
const FRAMED_BOX_ROOM: f64 = 28.0;
const PLAIN_FIELD_HEIGHT: f64 = 22.0;
const LINE_FIELD_HEIGHT: f64 = 30.0;
const BEZEL_FIELD_HEIGHT: f64 = 32.0;
const ROUNDED_HEIGHT: f64 = 34.0;

/// Which way a view resists: growing past its own size, or shrinking below it.
#[derive(Clone, Copy)]
pub(super) enum Strength {
    Hugging,
    Compression,
}

/// Gives views and Apple's own controls their sizes and strengths.
pub(super) fn register() {
    methods(
        runtime::class_named("UIView"),
        &[
            ("intrinsicContentSize", no_own_size as usize),
            ("invalidateIntrinsicContentSize", invalidate as usize),
            ("contentHuggingPriorityForAxis:", hugging as usize),
            ("setContentHuggingPriority:forAxis:", set_hugging as usize),
            ("contentCompressionResistancePriorityForAxis:", compression as usize),
            (
                "setContentCompressionResistancePriority:forAxis:",
                set_compression as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("UITabBar"),
        &[("sizeThatFits:", tab_bar_that_fits as usize)],
    );
    let sizes: [(&str, extern "C" fn(Id, Sel) -> Size); 9] = [
        ("UILabel", label_size),
        ("UIButton", button_size),
        ("UIImageView", picture_size),
        ("UITextField", text_box_size),
        ("UIProgressView", progress_size),
        ("UIActivityIndicatorView", spinner_size),
        ("UINavigationBar", bar_size),
        ("UIToolbar", bar_size),
        ("UITabBar", tab_bar_size),
    ];
    for (class, size) in sizes {
        methods(runtime::class_named(class), &[("intrinsicContentSize", size as usize)]);
    }
    for class in FITS_ITS_OWN_SIZE {
        methods(
            runtime::class_named(class),
            &[("sizeThatFits:", own_size_that_fits as usize)],
        );
    }
    methods(
        runtime::class_named("UIImageView"),
        &[("sizeThatFits:", picture_size_that_fits as usize)],
    );
    methods(
        runtime::class_named("UILabel"),
        &[
            (MOST_WIDTH, most_width as usize),
            ("setPreferredMaxLayoutWidth:", set_most_width as usize),
        ],
    );
}

// ----- Asking -----

/// `view` is listed in `ASKED` until this goes.
struct Asked;

impl Drop for Asked {
    fn drop(&mut self) {
        ASKED.with_borrow_mut(|asked| asked.pop());
    }
}

/// The size `view` asks for; less than zero where it does not care.
///
/// To answer, a view may have its fitting size worked out, which leads here again: then its answer
/// is left out.
pub(super) fn own_size(view: Id) -> Size {
    if ASKED.with_borrow(|asked| asked.contains(&view)) {
        return NOTHING;
    }
    ASKED.with_borrow_mut(|asked| asked.push(view));
    let _asked = Asked;
    let selector = runtime::sel("intrinsicContentSize");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
            function(view, selector)
        }
        None => NOTHING,
    }
}

/// The size `view` asks for under Auto Layout constraints.
pub(super) fn layout_own_size(view: Id) -> Size {
    if class_is(view, "UISlider") {
        if let Some(size) = sliders::layout_size(view) {
            return size;
        }
    }
    own_size(view)
}

/// How strongly `view` holds on to its own size, across (0) or down (1).
pub(super) fn strength(view: Id, which: Strength, axis: usize) -> f64 {
    let is_one_of = |classes: &[&str]| classes.iter().any(|class| class_is(view, class));
    let first = || match which {
        Strength::Compression => COMPRESSION,
        // Just as strong as against shrinking: they keep their size.
        Strength::Hugging if is_one_of(STIFF) || (axis == 1 && is_one_of(STIFF_DOWN)) => COMPRESSION,
        Strength::Hugging => HUGGING,
    };
    property_get(view, STRENGTHS[which as usize][axis.min(1)]).map_or_else(first, f64::from_bits)
}

/// The size `view` takes when it is offered `room`.
pub(super) fn size_that_fits(view: Id, room: Size) -> Size {
    let selector = runtime::sel("sizeThatFits:");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(implementation) };
            function(view, selector, room)
        }
        None => Size::default(),
    }
}

// ----- Text -----

/// Whether the text of `view` takes more lines when it gets less width.
pub(super) fn wraps(view: Id) -> bool {
    let several = property_get(view, "numberOfLines").is_some_and(|lines| lines != 1);
    let still = || class_is(view, "UITextView") && property_get(view, "scrollEnabled") == Some(0);
    several && (class_is(view, "UILabel") || still())
}

pub(super) fn wrapped_height(label: Id, width: f64) -> f64 {
    size_that_fits(label, Size { width, height: 0.0 }).height
}

/// Returns `alignmentRectInsets` for a `UIView`, or zero insets for layout guides and nil.
pub(super) fn alignment_insets_of(item: Id) -> Insets {
    if item == 0 || class_is(item, "UILayoutGuide") {
        return Insets::default();
    }
    ask(item, "alignmentRectInsets")
}

/// Where the text (or baseline-bearing picture) of `item` stands: a share of its alignment height, and points more.
///
/// Anything without text or an image baseline stands on its edge: the top for its first line, the bottom for its last.
pub(super) fn baseline(item: Id, last: bool) -> (f64, f64) {
    if class_is(item, "UIImageView") {
        let shown = image_view_shown(item);
        if let Some(info) = image_info(shown) {
            if let Some(offset) = info.baseline {
                return (1.0, info.aligned[2] - offset);
            }
        }
        return (f64::from(last), 0.0);
    }
    if class_is(item, "UISegmentedControl") {
        let font = segmented_control::line_font(item, last);
        let line = one_line("Ag", font).height;
        return (0.5, super::super::fonts::font_ascender(font, 0) - line / 2.0);
    }
    let font = if class_is(item, "UIButton") {
        title_font(item)
    } else if class_is(item, "UILabel") || class_is(item, "UITextField") {
        runtime::send(item, "font", &[])
    } else {
        return (f64::from(last), 0.0);
    };
    let line = one_line("Ag", font).height;
    let above = super::super::fonts::font_ascender(font, 0);
    match (wraps(item), last) {
        // One line stands in the middle of its box; several fill theirs.
        (false, _) => (0.5, above - line / 2.0),
        (true, false) => (0.0, above),
        (true, true) => (1.0, above - line),
    }
}

/// The view inside `item` whose line of text counts as its own, or 0 when `item` answers for itself.
///
/// Buttons and segmented controls are only asked when an app gave them another answer: theirs would make the label.
pub(super) fn line_view(item: Id, last: bool) -> Id {
    if item == 0 || class_is(item, "UILayoutGuide") {
        return 0;
    }
    let name = if last {
        "viewForLastBaselineLayout"
    } else {
        "viewForFirstBaselineLayout"
    };
    let Some(method) = runtime::imp_for(item, runtime::sel(name)) else {
        return 0;
    };
    if buttons::is_own_line_view(method) || segmented_control::is_own_line_view(method) {
        return 0;
    }
    let shown = runtime::send(item, name, &[]);
    let mut around = shown;
    while around != 0 && around != item {
        around = view_state(around).superview;
    }
    if around == 0 || shown == item {
        0
    } else {
        shown
    }
}

/// The font of a button's title. Asking the button for its label would make one and lay it out.
fn title_font(button: Id) -> Id {
    match get_id(button, "titleLabel") {
        0 => usual_font(button),
        label => runtime::send(label, "font", &[]),
    }
}

/// `own`, or the system font in `size` points where there is none.
fn font_or(own: Id, size: f64) -> Id {
    match own {
        0 => font(SYSTEM_FONT, size),
        own => own,
    }
}

fn one_line(text: &str, font: Id) -> Size {
    text_size(text, font_or(font, BUTTON_TEXT_SIZE), f64::INFINITY, 1)
}

// ----- Methods -----

extern "C" fn no_own_size(_this: Id, _: Sel) -> Size {
    NOTHING
}

extern "C" fn invalidate(this: Id, _: Sel) {
    own_size_changed(this);
    crate::apple::screens::tables::note_invalidation(this, false);
}

fn set_strength(view: Id, which: Strength, axis: isize, value: f32) {
    set_float(
        view,
        STRENGTHS[which as usize][usize::from(axis != 0)],
        f64::from(value),
    );
    if in_use() {
        layout_changed(view);
    }
}

/// Sets both strengths of a kind as a screen file gives them, across and down.
pub(in crate::apple::screens) fn set_strengths(view: Id, hugging: bool, values: [f64; 2]) {
    let which = if hugging {
        Strength::Hugging
    } else {
        Strength::Compression
    };
    for (axis, value) in values.into_iter().enumerate() {
        set_strength(view, which, axis as isize, value as f32);
    }
}

extern "C" fn hugging(this: Id, _: Sel, axis: isize) -> f32 {
    strength(this, Strength::Hugging, usize::from(axis != 0)) as f32
}

extern "C" fn set_hugging(this: Id, _: Sel, value: f32, axis: isize) {
    set_strength(this, Strength::Hugging, axis, value);
}

extern "C" fn compression(this: Id, _: Sel, axis: isize) -> f32 {
    strength(this, Strength::Compression, usize::from(axis != 0)) as f32
}

extern "C" fn set_compression(this: Id, _: Sel, value: f32, axis: isize) {
    set_strength(this, Strength::Compression, axis, value);
}

extern "C" fn most_width(this: Id, _: Sel) -> f64 {
    get_float(this, MOST_WIDTH, 0.0)
}

extern "C" fn set_most_width(this: Id, _: Sel, width: f64) {
    property_set(this, MOST_WIDTH, width.to_bits());
    own_size_changed(this);
}

// ----- Apple's own controls -----

extern "C" fn label_size(this: Id, _: Sel) -> Size {
    if text_of(get_id(this, "text")).is_empty() && get_id(this, "attributedText") == 0 {
        return Size::default();
    }
    let width = if wraps(this) { most_width(this, 0) } else { 0.0 };
    size_that_fits(this, Size { width, height: 0.0 })
}

extern "C" fn button_size(this: Id, _: Sel) -> Size {
    if let Some(size) = configured_size(this) {
        return size;
    }
    let state = control_state(this);
    let (title, _) = title_shown(this, state);
    let picture_id = button_shown_image(this, state);
    let text = match title.is_empty() {
        true => Size::default(),
        false => one_line(&title, title_font(this)),
    };
    let picture = if picture_id == 0 {
        Size::default()
    } else {
        image_points(picture_id)
    };
    if title.is_empty() && property_get(this, "buttonType") == Some(CLOSE_BUTTON_TYPE) {
        return EMPTY_SYSTEM_BUTTON;
    }
    if title.is_empty() && picture.width == 0.0 {
        return if property_get(this, "buttonType") == Some(SYSTEM_BUTTON_TYPE) {
            EMPTY_SYSTEM_BUTTON
        } else {
            EMPTY_BUTTON
        };
    }
    let room = property_get(this, "contentEdgeInsets")
        .map_or(Insets::default(), |pointer| unsafe { *(pointer as *const Insets) });
    let title_only = picture.width == 0.0;
    let above = match room == Insets::default() && title_only {
        true => TITLE_ROOM,
        false => room.top + room.bottom,
    };
    let mut width = picture.width + text.width + room.left + room.right;
    if title_only && get_id(this, "buttonType") != 0 {
        width = width.max(EMPTY_BUTTON.width);
    }
    let mut height = picture.height.max(text.height + above);
    // Beside a picture, even one without a title, stands the height of a line of text.
    if !title_only {
        let min_line = one_line("Ag", title_font(this)).height.ceil();
        height = height.max(min_line + room.top + room.bottom);
    }
    Size { width, height }
}

/// The whole size of the picture an image view shows, with what sticks out of its alignment box.
pub(in crate::apple::screens::controls) fn picture_frame_size(this: Id) -> Option<Size> {
    let primary = image_view_resolved_image(this);
    let image = if primary != 0 {
        primary
    } else {
        image_view_resolved_highlighted_image(this)
    };
    (image != 0).then(|| image_points(image))
}

extern "C" fn picture_size(this: Id, _: Sel) -> Size {
    let Some(size) = picture_frame_size(this) else {
        return NOTHING;
    };
    let insets = alignment_insets_of(this);
    Size {
        width: (size.width - insets.left - insets.right).max(0.0),
        height: (size.height - insets.top - insets.bottom).max(0.0),
    }
}

extern "C" fn picture_size_that_fits(this: Id, _: Sel, _room: Size) -> Size {
    picture_frame_size(this).unwrap_or_default()
}

extern "C" fn text_box_size(this: Id, _: Sel) -> Size {
    let own = text_of(get_id(this, "text"));
    let shown = if own.is_empty() {
        text_of(get_id(this, "placeholder"))
    } else {
        own
    };
    let field_font = runtime::send(this, "font", &[]);
    let text = one_line(&shown, field_font);
    let line = one_line("Ag", field_font).height;
    let (extra_width, minimum_height) = match property_get(this, "borderStyle").unwrap_or(0) {
        LINE_BORDER => (LINE_BOX_ROOM, LINE_FIELD_HEIGHT),
        BEZEL_BORDER => (FRAMED_BOX_ROOM, BEZEL_FIELD_HEIGHT),
        ROUNDED_BORDER => (FRAMED_BOX_ROOM, ROUNDED_HEIGHT),
        _ => (0.0, PLAIN_FIELD_HEIGHT),
    };
    Size {
        width: (text.width.max(TEXT_BOX_ROOM) + extra_width).ceil(),
        height: line.ceil().max(minimum_height),
    }
}

/// The control's own size; where it has none, a bar takes the room it is offered.
extern "C" fn own_size_that_fits(this: Id, _: Sel, room: Size) -> Size {
    let own = own_size(this);
    if own == NOTHING {
        return Size::default();
    }
    Size {
        width: if own.width < 0.0 { room.width } else { own.width },
        height: if own.height < 0.0 { room.height } else { own.height },
    }
}

/// A control as wide as it is told, with a height of its own.
fn only_high(height: f64) -> Size {
    Size { width: NO_SIZE, height }
}

extern "C" fn progress_size(this: Id, _: Sel) -> Size {
    let height = if property_get(this, "progressViewStyle") == Some(1) {
        PROGRESS_BAR_HEIGHT
    } else {
        PROGRESS_HEIGHT
    };
    only_high(height)
}

extern "C" fn bar_size(this: Id, _: Sel) -> Size {
    let toolbar = runtime::is_kind_of(this, runtime::class_named("UIToolbar"));
    if newer_looks() && !toolbar {
        return only_high(NEWER_NAVIGATION_HEIGHT);
    }
    only_high(BAR_HEIGHT)
}

fn tab_bar_height() -> f64 {
    if newer_looks() {
        NEWER_TAB_BAR_HEIGHT
    } else {
        TAB_BAR_HEIGHT
    }
}

/// A tab bar is always as wide as the view around it, or as the screen.
extern "C" fn tab_bar_that_fits(this: Id, _: Sel, _room: Size) -> Size {
    let width = match view_state(this).superview {
        0 => screen_points().0,
        parent => view_state(parent).frame.size.width,
    };
    Size {
        width,
        height: tab_bar_height(),
    }
}

extern "C" fn tab_bar_size(_this: Id, _: Sel) -> Size {
    only_high(tab_bar_height())
}

extern "C" fn spinner_size(this: Id, _: Sel) -> Size {
    let style = runtime::send(this, "activityIndicatorViewStyle", &[]) as isize;
    let side = side_of(style);
    Size {
        width: side,
        height: side,
    }
}
