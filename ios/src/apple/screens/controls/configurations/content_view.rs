//! `UIListContentView`: draws a list content configuration with a picture and two labels.
//!
//! Used by `super::{register, content, hosting}`. Uses `super::content`, `controls::helpers`, `graphics`, `shared`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making, giving the parts their looks, `arrange`, sizes, laying out, and the
//! guides of the parts.

use super::content::{self, is_row_content, margins, STANDARD_DIMENSION};
use super::hosting::is_in_sidebar;
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::auto_layout::{has_usual_margins, picture_frame_size};
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_float, get_id, new_view_named, reads_leftwards, set_frame, super_init_frame, view_class,
    Insets,
};
use crate::apple::screens::controls::list_cells;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UIListContentView";
const SETTINGS: &str = "configuration";
const PICTURE: &str = "imageView";
const PICTURE_CLASS: &str = "_UIListContentImageView";
const TEXT: &str = "firstLabel";
const SECOND: &str = "secondLabel";
/// `UIViewNoIntrinsicMetric`
const NO_SIZE: f64 = -1.0;
/// How wide the room for a symbol is, whatever its size and that of the text beside it.
const SYMBOL_ROOM: f64 = 24.0;
const NEWER_PICTURE_NEARER: f64 = 4.0;
/// The same in a sidebar.
const SIDEBAR_SYMBOL_ROOM: f64 = 28.0;
const PARTS: [(&str, &str); 3] = [
    (PICTURE, "imageLayoutGuide"),
    (TEXT, "textLayoutGuide"),
    (SECOND, "secondaryTextLayoutGuide"),
];

pub(super) fn register() {
    view_class(PICTURE_CLASS, "UIImageView");
    methods(
        view_class(CLASS, "UIView"),
        &[
            ("initWithConfiguration:", init_with as usize),
            ("configuration", configuration as usize),
            ("setConfiguration:", set_configuration as usize),
            ("supportsConfiguration:", supports as usize),
            ("layoutSubviews", lay_out as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", own_size as usize),
            ("systemLayoutSizeFittingSize:", fitting as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                fitting_with as usize,
            ),
            ("imageLayoutGuide", picture_guide as usize),
            ("textLayoutGuide", text_guide as usize),
            ("secondaryTextLayoutGuide", second_guide as usize),
        ],
    );
}

// ----- Making -----

/// `-[UIListContentConfiguration makeContentView]`
pub(super) extern "C" fn make(settings: Id, _: Sel) -> Id {
    let view = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
    counted::autorelease(runtime::send(view, "initWithConfiguration:", &[settings]))
}

extern "C" fn init_with(this: Id, _: Sel, settings: Id) -> Id {
    let this = super_init_frame(this, "UIView", Rect::new(0.0, 0.0, 320.0, 44.0));
    runtime::send(this, "setConfiguration:", &[settings]);
    this
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    match get_id(this, SETTINGS) {
        0 => 0,
        settings => counted::autorelease(runtime::send(settings, "copy", &[])),
    }
}

extern "C" fn supports(_this: Id, _: Sel, settings: Id) -> bool {
    settings != 0 && runtime::is_kind_of(settings, runtime::class_named(content::CLASS))
}

// ----- Giving the parts their looks -----

extern "C" fn set_configuration(this: Id, selector: Sel, settings: Id) {
    if !supports(this, selector, settings) {
        return;
    }
    let copy = runtime::send(settings, "copy", &[]);
    property_set_object(this, SETTINGS, copy);
    counted::release(copy);
    show_picture(this, copy);
    show_text(this, TEXT, copy, ["text", "attributedText", "textProperties"]);
    let second = ["secondaryText", "secondaryAttributedText", "secondaryTextProperties"];
    show_text(this, SECOND, copy, second);
    runtime::send(this, "invalidateIntrinsicContentSize", &[]);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// The view of a part, made or taken away as needed.
fn part(this: Id, name: &'static str, class: &str, is_needed: bool) -> Id {
    let view = get_id(this, name);
    if !is_needed {
        if view != 0 {
            runtime::send(view, "removeFromSuperview", &[]);
            property_set_object(this, name, 0);
        }
        return 0;
    }
    if view == 0 {
        let made = new_view_named(class, Rect::default());
        property_set_object(this, name, made);
        runtime::send(this, "addSubview:", &[made]);
        counted::release(made);
    }
    get_id(this, name)
}

fn show_picture(this: Id, settings: Id) {
    let image = get_id(settings, "image");
    let view = part(this, PICTURE, PICTURE_CLASS, image != 0);
    if view == 0 {
        return;
    }
    let looks = runtime::send(settings, "imageProperties", &[]);
    let symbols = runtime::send(looks, "preferredSymbolConfiguration", &[]);
    runtime::send(view, "setPreferredSymbolConfiguration:", &[symbols]);
    runtime::send(view, "setImage:", &[image]);
    let tint = runtime::send(looks, "tintColor", &[]);
    let inherited = runtime::send(this, "tintColor", &[]);
    let wants_change = get_id(looks, "tintColorTransformer") != 0;
    let color = if tint == 0 && !wants_change {
        0
    } else {
        runtime::send(looks, "resolvedTintColorForTintColor:", &[inherited])
    };
    runtime::send(view, "setTintColor:", &[color]);
    /// `UIViewContentModeScaleAspectFit`
    const WHOLE: usize = 1;
    runtime::send(view, "setContentMode:", &[WHOLE]);
    let ignores = get_flag(looks, "accessibilityIgnoresInvertColors", false);
    runtime::send(view, "setAccessibilityIgnoresInvertColors:", &[usize::from(ignores)]);
    let layer = runtime::send(view, "layer", &[]);
    let radius = get_float(looks, "cornerRadius", 0.0);
    send_struct(layer, "setCornerRadius:", radius);
    runtime::send(view, "setClipsToBounds:", &[usize::from(radius > 0.0)]);
    let width = get_float(looks, "strokeWidth", 0.0);
    send_struct(layer, "setBorderWidth:", width);
    if width > 0.0 {
        let color = runtime::send(looks, "resolvedStrokeColorForTintColor:", &[inherited]);
        runtime::send(layer, "setBorderColor:", &[runtime::send(color, "CGColor", &[])]);
    }
    send_struct(view, "setAlpha:", get_float(settings, "alpha", 1.0));
}

/// A text as `UIListContentTextTransform` says: 1 upper case, 2 lower case, 3 capitalized.
fn transformed(text: Id, change: usize) -> Id {
    match change {
        1 => runtime::send(text, "localizedUppercaseString", &[]),
        2 => runtime::send(text, "localizedLowercaseString", &[]),
        3 => runtime::send(text, "localizedCapitalizedString", &[]),
        _ => text,
    }
}

fn show_text(this: Id, name: &'static str, settings: Id, [plain, attributed, looks]: [&'static str; 3]) {
    let (plain, attributed) = (get_id(settings, plain), get_id(settings, attributed));
    let is_empty = plain != 0 && string::get(plain).is_empty();
    let view = part(this, name, "UILabel", attributed != 0 || plain != 0 && !is_empty);
    if view == 0 {
        return;
    }
    let looks = runtime::send(settings, looks, &[]);
    for (getter, setter) in [
        ("font", "setFont:"),
        ("resolvedColor", "setTextColor:"),
        ("lineBreakMode", "setLineBreakMode:"),
        ("numberOfLines", "setNumberOfLines:"),
        (
            "adjustsFontForContentSizeCategory",
            "setAdjustsFontForContentSizeCategory:",
        ),
        (
            "allowsDefaultTighteningForTruncation",
            "setAllowsDefaultTighteningForTruncation:",
        ),
    ] {
        runtime::send(view, setter, &[runtime::send(looks, getter, &[])]);
    }
    let shrinks = get_flag(looks, "adjustsFontSizeToFitWidth", false);
    runtime::send(view, "setAdjustsFontSizeToFitWidth:", &[usize::from(shrinks)]);
    send_struct(
        view,
        "setMinimumScaleFactor:",
        get_float(looks, "minimumScaleFactor", 0.0),
    );
    runtime::send(view, "setTextAlignment:", &[alignment(looks)]);
    if attributed == 0 {
        let text = transformed(plain, runtime::send(looks, "transform", &[]));
        runtime::send(view, "setText:", &[text]);
    } else {
        runtime::send(view, "setAttributedText:", &[attributed]);
    }
    send_struct(view, "setAlpha:", get_float(settings, "alpha", 1.0));
}

/// `UIListContentTextAlignment` (natural, center, justified) as an `NSTextAlignment`.
fn alignment(looks: Id) -> usize {
    const NATURAL: usize = 4;
    const CENTER: usize = 1;
    const JUSTIFIED: usize = 3;
    match property_get(looks, "alignment").unwrap_or(0) {
        1 => CENTER,
        2 => JUSTIFIED,
        _ => NATURAL,
    }
}

// ----- Where the parts lie -----

/// Places counted from the leading side, and the whole size.
#[derive(Clone, Copy, Default, Debug)]
struct Places {
    picture: Rect,
    text: Rect,
    second: Rect,
    size: Size,
}

/// The height and width a label needs in this much room.
fn needed(label: Id, width: f64) -> Size {
    if label == 0 {
        return Size::default();
    }
    let selector = runtime::sel("sizeThatFits:");
    let Some(function) = runtime::imp_for(label, selector) else {
        return Size::default();
    };
    let fits: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(function) };
    let size = fits(
        label,
        selector,
        Size {
            width: width.max(0.0),
            height: f64::MAX,
        },
    );
    Size {
        width: size.width.min(width.max(0.0)),
        height: size.height,
    }
}

/// The picture's own size in points, made smaller to the largest allowed one, and the room it gets.
fn picture_sizes(this: Id, settings: Id) -> (Size, Size) {
    let view = get_id(this, PICTURE);
    if view == 0 {
        return Default::default();
    }
    let looks = runtime::send(settings, "imageProperties", &[]);
    let mut size = picture_frame_size(view).unwrap_or_default();
    let most: Size = ask(looks, "maximumSize");
    let limit = |side: f64, most: f64| if most > 0.0 && side > most { most / side } else { 1.0 };
    let scale = limit(size.width, most.width).min(limit(size.height, most.height));
    size.width *= scale;
    size.height *= scale;
    let image = get_id(settings, "image");
    let is_symbol = runtime::send(image, "isSymbolImage", &[]) as u8 != 0;
    let standard = if is_in_sidebar(runtime::send(this, "superview", &[])) {
        SIDEBAR_SYMBOL_ROOM
    } else {
        SYMBOL_ROOM
    };
    let reserved: Size = ask(looks, "reservedLayoutSize");
    let room = |own: f64, reserved: f64, standard: f64| match reserved {
        STANDARD_DIMENSION => standard,
        reserved if reserved > 0.0 => reserved,
        _ if is_symbol => standard,
        _ => own,
    };
    // The standard height never makes a row higher than its text does.
    let room = Size {
        width: room(size.width, reserved.width, standard),
        height: room(size.height, reserved.height, 0.0),
    };
    (size, room)
}

/// The room around everything: the configuration's, or the margins of the view around where those are larger.
fn around(this: Id, settings: Id) -> Insets {
    let mut room = margins(settings, 0);
    let axes = property_get(settings, "axesPreservingSuperviewLayoutMargins").unwrap_or(3);
    let host = runtime::send(this, "superview", &[]);
    if host == 0 {
        return room;
    }
    // The contents of a list's cell have margins of their own.
    let is_row = has_usual_margins(this);
    let outer: Insets = ask(if is_row { this } else { host }, "layoutMargins");
    if axes & 1 != 0 {
        let [leading, trailing] = if reads_leftwards(this) {
            [outer.right, outer.left]
        } else {
            [outer.left, outer.right]
        };
        room.left = room.left.max(leading);
        room.right = room.right.max(trailing);
    }
    if axes & 2 != 0 {
        room.top = room.top.max(outer.top);
        room.bottom = room.bottom.max(outer.bottom);
    }
    room
}

fn arrange(this: Id, width: f64, height: Option<f64>) -> Places {
    let settings = get_id(this, SETTINGS);
    if settings == 0 {
        return Places::default();
    }
    let mut margins = around(this, settings);
    let (mut picture, room) = picture_sizes(this, settings);
    // The newer rows set a picture, and the text after it, nearer to the row's start.
    if newer_looks() && room.width > 0.0 && is_row_content(settings) {
        margins.left = (margins.left - NEWER_PICTURE_NEARER).max(0.0);
    }
    let (first, second) = (get_id(this, TEXT), get_id(this, SECOND));
    let has_text = first != 0 || second != 0;
    let mut start = margins.left + room.width;
    if room.width > 0.0 && has_text {
        start += ask::<f64>(settings, "imageToTextPadding");
    }
    let text_room = (width - margins.right - start).max(0.0);
    let both = first != 0 && second != 0;
    let across = ask::<f64>(settings, "textToSecondaryTextHorizontalPadding");
    let between = ask::<f64>(settings, "textToSecondaryTextVerticalPadding");
    let (one, two) = (needed(first, f64::MAX), needed(second, f64::MAX));
    let is_beside = get_flag(settings, "prefersSideBySideTextAndSecondaryText", false)
        && both
        && one.width + across + two.width <= text_room;
    let (one, two) = if is_beside {
        (one, two)
    } else {
        (needed(first, text_room), needed(second, text_room))
    };
    let texts = if is_beside {
        one.height.max(two.height)
    } else {
        one.height + two.height + if both { between } else { 0.0 }
    };
    let inner = texts.max(room.height);
    let own_height = margins.top + inner + margins.bottom;
    let height = height.unwrap_or(own_height);
    // A symbol makes no row higher, but may fill all of it, margins too.
    if room.height < picture.height && picture.height > height {
        picture.width *= height / picture.height;
        picture.height = height;
    }
    let middle = margins.top + (height - margins.top - margins.bottom) / 2.0;
    let scale = screen_points().2.max(1.0);
    let whole = |value: f64| (value * scale).round() / scale;
    let centered = |tall: f64| whole(middle - tall / 2.0);
    let top = centered(texts);
    let first_width = if alignment(runtime::send(settings, "textProperties", &[])) == 4 {
        one.width
    } else {
        text_room
    };
    let second_width = if alignment(runtime::send(settings, "secondaryTextProperties", &[])) == 4 {
        two.width
    } else {
        text_room
    };
    let text = Rect::new(
        start,
        if is_beside { centered(one.height) } else { top },
        first_width,
        one.height,
    );
    let below = top + one.height + if both { between } else { 0.0 };
    let (text, second) = if is_beside {
        let left = width - margins.right - two.width;
        let text = Rect::new(start, text.origin.y, one.width, one.height);
        (text, Rect::new(left, centered(two.height), two.width, two.height))
    } else {
        (text, Rect::new(start, whole(below), second_width, two.height))
    };
    let widest = if is_beside {
        one.width + across + two.width
    } else {
        one.width.max(two.width)
    };
    Places {
        picture: Rect::new(
            whole(margins.left + (room.width - picture.width) / 2.0),
            centered(picture.height),
            picture.width,
            picture.height,
        ),
        text,
        second,
        size: Size {
            width: start + widest + margins.right,
            height: own_height,
        },
    }
}

// ----- Sizes -----

extern "C" fn size_that_fits(this: Id, _: Sel, room: Size) -> Size {
    let width = if room.width > 0.0 { room.width } else { f64::MAX };
    arrange(this, width, None).size
}

extern "C" fn own_size(this: Id, _: Sel) -> Size {
    let width = frame_of(this).size.width;
    Size {
        width: NO_SIZE,
        height: arrange(this, if width > 0.0 { width } else { f64::MAX }, None)
            .size
            .height,
    }
}

extern "C" fn fitting(this: Id, selector: Sel, wanted: Size) -> Size {
    fitting_with(this, selector, wanted, 50.0, 50.0)
}

extern "C" fn fitting_with(this: Id, _: Sel, wanted: Size, across: f32, down: f32) -> Size {
    const REQUIRED: f32 = 1000.0;
    let own = arrange(this, if wanted.width > 0.0 { wanted.width } else { f64::MAX }, None).size;
    Size {
        width: if across >= REQUIRED {
            wanted.width
        } else {
            own.width.max(wanted.width)
        },
        height: if down >= REQUIRED { wanted.height } else { own.height },
    }
}

// ----- Laying out -----

extern "C" fn lay_out(this: Id, _: Sel) {
    let size = frame_of(this).size;
    let places = arrange(this, size.width, Some(size.height));
    let turned = reads_leftwards(this);
    for ((name, _), mut place) in PARTS.into_iter().zip([places.picture, places.text, places.second]) {
        let view = get_id(this, name);
        if view == 0 {
            continue;
        }
        if turned {
            place.origin.x = size.width - place.origin.x - place.size.width;
        }
        set_frame(view, place);
    }
    list_cells::contents_laid(this);
}

// ----- Guides -----

/// A guide that follows a part of the view, or nothing where the part is missing.
fn guide(this: Id, place: usize) -> Id {
    let (part, key) = PARTS[place];
    let view = get_id(this, part);
    if view == 0 {
        return 0;
    }
    if get_id(this, key) == 0 {
        let made = runtime::send(runtime::class_named("UILayoutGuide"), "new", &[]);
        runtime::send(this, "addLayoutGuide:", &[made]);
        property_set_object(this, key, made);
        counted::release(made);
    }
    let guide = get_id(this, key);
    // The guide is tied to the part shown now.
    let tied = runtime::send(guide, "identifier", &[]);
    let name = format!("{view:x}");
    if tied == 0 || string::get(tied) != name {
        runtime::send(guide, "setIdentifier:", &[string::hand_out(&name)]);
        for anchor in ["leftAnchor", "rightAnchor", "topAnchor", "bottomAnchor"] {
            let [from, to] = [guide, view].map(|item| runtime::send(item, anchor, &[]));
            let rule = runtime::send(from, "constraintEqualToAnchor:", &[to]);
            runtime::send(rule, "setActive:", &[1]);
        }
    }
    guide
}

extern "C" fn picture_guide(this: Id, _: Sel) -> Id {
    guide(this, 0)
}

extern "C" fn text_guide(this: Id, _: Sel) -> Id {
    guide(this, 1)
}

extern "C" fn second_guide(this: Id, _: Sel) -> Id {
    guide(this, 2)
}
