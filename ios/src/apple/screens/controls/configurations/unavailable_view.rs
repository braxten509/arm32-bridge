//! `UIContentUnavailableView`, and the one a screen shows over itself for its configuration.
//!
//! Used by `super::{register, unavailable}`. Uses `super::{background_view, states, unavailable}`,
//! `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making, showing a configuration, laying out, and view controllers.

use super::background_view;
use super::states::{of_view, UNAVAILABLE_STATE};
use super::unavailable::{self, margins, style_of, Style};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_float, get_id, later, new_view_named, set_frame, super_init_frame, view_class, Insets,
};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UIContentUnavailableView";
const SETTINGS: &str = "configuration";
/// The parts from top to bottom.
const PARTS: [&str; 6] = ["spinner", "picture", "text", "second", "button", "secondButton"];
/// How wide texts get at most, and the least room at the sides.
const WIDEST: f64 = 500.0;
const SIDE: f64 = 16.0;
/// The size of a symbol above the text.
const SYMBOL_POINTS: f64 = 48.0;

pub(super) fn register() {
    methods(
        view_class(CLASS, "UIView"),
        &[
            ("initWithConfiguration:", init_with as usize),
            ("configuration", configuration as usize),
            ("setConfiguration:", set_configuration as usize),
            ("supportsConfiguration:", supports as usize),
            ("isScrollEnabled", is_scrollable as usize),
            ("setScrollEnabled:", set_scrollable as usize),
            ("layoutSubviews", lay_out as usize),
            ("sizeThatFits:", size_that_fits as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("contentUnavailableConfiguration", of_controller as usize),
            ("setContentUnavailableConfiguration:", set_of_controller as usize),
            ("contentUnavailableConfigurationState", state_of_controller as usize),
            (
                "setNeedsUpdateContentUnavailableConfiguration",
                need_controller_update as usize,
            ),
            (
                "updateContentUnavailableConfigurationUsingState:",
                update_controller as usize,
            ),
        ],
    );
}

// ----- Making -----

/// `-[UIContentUnavailableConfiguration makeContentView]`
pub(super) extern "C" fn make(settings: Id, _: Sel) -> Id {
    let view = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
    counted::autorelease(runtime::send(view, "initWithConfiguration:", &[settings]))
}

extern "C" fn init_with(this: Id, _: Sel, settings: Id) -> Id {
    let this = super_init_frame(this, "UIView", Rect::default());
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
    settings != 0 && runtime::is_kind_of(settings, runtime::class_named(unavailable::CLASS))
}

/// The content moves with a finger where it is higher than the view.
extern "C" fn is_scrollable(this: Id, _: Sel) -> bool {
    get_flag(this, "scrollEnabled", true)
}

extern "C" fn set_scrollable(this: Id, _: Sel, value: bool) {
    property_set(this, "scrollEnabled", value.into());
    runtime::send(holder(this), "setScrollEnabled:", &[usize::from(value)]);
}

/// The scroll view all parts lie in.
fn holder(this: Id) -> Id {
    const KEY: &str = "scrollView";
    if get_id(this, KEY) == 0 {
        let made = new_view_named("UIScrollView", Rect::default());
        property_set_object(this, KEY, made);
        runtime::send(this, "addSubview:", &[made]);
        counted::release(made);
    }
    get_id(this, KEY)
}

// ----- Showing a configuration -----

extern "C" fn set_configuration(this: Id, selector: Sel, settings: Id) {
    if !supports(this, selector, settings) {
        return;
    }
    let copy = runtime::send(settings, "copy", &[]);
    property_set_object(this, SETTINGS, copy);
    counted::release(copy);
    show_background(this, runtime::send(copy, "background", &[]));
    let is_loading = style_of(copy) == Style::Loading;
    let spinner = part(this, "spinner", "UIActivityIndicatorView", is_loading);
    if spinner != 0 {
        /// `UIActivityIndicatorViewStyleLarge`
        const LARGE: usize = 101;
        runtime::send(spinner, "setActivityIndicatorViewStyle:", &[LARGE]);
        runtime::send(spinner, "startAnimating", &[]);
    }
    show_picture(this, copy);
    show_text(this, "text", copy, ["text", "attributedText", "textProperties"]);
    let second = ["secondaryText", "secondaryAttributedText", "secondaryTextProperties"];
    show_text(this, "second", copy, second);
    show_button(this, "button", copy, ["button", "buttonProperties"]);
    show_button(
        this,
        "secondButton",
        copy,
        ["secondaryButton", "secondaryButtonProperties"],
    );
    runtime::send(this, "setNeedsLayout", &[]);
}

fn show_background(this: Id, settings: Id) {
    const KEY: &str = "backgroundPart";
    if get_id(this, KEY) == 0 {
        let made = background_view::made(settings, Rect::default());
        property_set_object(this, KEY, made);
        runtime::send(this, "insertSubview:atIndex:", &[made, 0]);
        counted::release(made);
    } else {
        runtime::send(get_id(this, KEY), "setConfiguration:", &[settings]);
    }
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
        runtime::send(holder(this), "addSubview:", &[made]);
        counted::release(made);
    }
    get_id(this, name)
}

fn show_picture(this: Id, settings: Id) {
    let image = get_id(settings, "image");
    let view = part(this, "picture", "UIImageView", image != 0);
    if view == 0 {
        return;
    }
    let looks = runtime::send(settings, "imageProperties", &[]);
    let symbols = match get_id(looks, "preferredSymbolConfiguration") {
        0 => {
            let class = runtime::class_named("UIImageSymbolConfiguration");
            let selector = runtime::sel("configurationWithPointSize:");
            runtime::imp_for(class, selector).map_or(0, |function| {
                let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(function) };
                make(class, selector, SYMBOL_POINTS)
            })
        }
        own => own,
    };
    runtime::send(view, "setPreferredSymbolConfiguration:", &[symbols]);
    runtime::send(view, "setImage:", &[image]);
    runtime::send(view, "setTintColor:", &[runtime::send(looks, "tintColor", &[])]);
    /// `UIViewContentModeScaleAspectFit`
    const WHOLE: usize = 1;
    runtime::send(view, "setContentMode:", &[WHOLE]);
    let radius = get_float(looks, "cornerRadius", 0.0);
    send_struct(runtime::send(view, "layer", &[]), "setCornerRadius:", radius);
    runtime::send(view, "setClipsToBounds:", &[usize::from(radius > 0.0)]);
}

fn show_text(this: Id, name: &'static str, settings: Id, [plain, attributed, looks]: [&'static str; 3]) {
    let (plain, attributed) = (get_id(settings, plain), get_id(settings, attributed));
    let view = part(this, name, "UILabel", plain != 0 || attributed != 0);
    if view == 0 {
        return;
    }
    let looks = runtime::send(settings, looks, &[]);
    for (getter, setter) in [
        ("font", "setFont:"),
        ("color", "setTextColor:"),
        ("lineBreakMode", "setLineBreakMode:"),
        ("numberOfLines", "setNumberOfLines:"),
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
    // `NSTextAlignment`: 1 is centered, 4 natural.
    let is_centered = property_get(settings, "alignment").unwrap_or(0) == 0;
    runtime::send(view, "setTextAlignment:", &[if is_centered { 1 } else { 4 }]);
    if attributed == 0 {
        runtime::send(view, "setText:", &[plain]);
    } else {
        runtime::send(view, "setAttributedText:", &[attributed]);
    }
}

fn show_button(this: Id, name: &'static str, settings: Id, [button, looks]: [&'static str; 2]) {
    let button = runtime::send(settings, button, &[]);
    let names = ["title", "attributedTitle", "subtitle", "image"];
    let says_something = names.iter().any(|name| get_id(button, name) != 0);
    // A button is made anew, as its action can't be taken from it.
    part(this, name, "UIButton", false);
    if !says_something {
        return;
    }
    let looks = runtime::send(settings, looks, &[]);
    let action = get_id(looks, "primaryAction");
    let class = runtime::class_named("UIButton");
    let view = runtime::send(class, "buttonWithConfiguration:primaryAction:", &[button, action]);
    // The configuration's own texts win over those of the action.
    runtime::send(view, "setConfiguration:", &[button]);
    let menu = get_id(looks, "menu");
    if menu != 0 {
        runtime::send(view, "setMenu:", &[menu]);
        runtime::send(view, "setShowsMenuAsPrimaryAction:", &[usize::from(action == 0)]);
    }
    runtime::send(view, "setEnabled:", &[usize::from(get_flag(looks, "enabled", true))]);
    runtime::send(view, "setRole:", &[property_get(looks, "role").unwrap_or(0) as usize]);
    property_set_object(this, name, view);
    runtime::send(holder(this), "addSubview:", &[view]);
}

// ----- Laying out -----

fn needed(view: Id, width: f64) -> Size {
    let selector = runtime::sel("sizeThatFits:");
    let Some(function) = runtime::imp_for(view, selector) else {
        return Size::default();
    };
    let fits: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(function) };
    let size = fits(
        view,
        selector,
        Size {
            width,
            height: f64::MAX,
        },
    );
    Size {
        width: size.width.min(width),
        ..size
    }
}

/// The size of a part, the picture no larger than the configuration allows.
fn size_of_part(this: Id, name: &str, view: Id, width: f64) -> Size {
    if name != "picture" {
        return needed(view, width);
    }
    let size: Size = ask(view, "intrinsicContentSize");
    let looks = runtime::send(get_id(this, SETTINGS), "imageProperties", &[]);
    let most: Size = ask(looks, "maximumSize");
    let limit = |side: f64, most: f64| if most > 0.0 && side > most { most / side } else { 1.0 };
    let scale = limit(size.width, most.width).min(limit(size.height, most.height));
    Size {
        width: size.width * scale,
        height: size.height * scale,
    }
}

/// The parts one below the other, from 0 down, with their left sides from 0, and the height of all.
fn stacked(this: Id, width: f64) -> (Vec<(Id, Rect)>, f64) {
    let settings = get_id(this, SETTINGS);
    let is_centered = property_get(settings, "alignment").unwrap_or(0) == 0;
    let (mut top, mut last, mut places) = (0.0, "", Vec::new());
    for name in PARTS {
        let view = get_id(this, name);
        if view == 0 {
            continue;
        }
        let gap = match (last, name) {
            ("", _) => 0.0,
            ("spinner" | "picture", _) => get_float(settings, "imageToTextPadding", 0.0),
            (_, "second") => get_float(settings, "textToSecondaryTextPadding", 0.0),
            ("button", _) => get_float(settings, "buttonToSecondaryButtonPadding", 0.0),
            _ => get_float(settings, "textToButtonPadding", 0.0),
        };
        top += gap;
        let size = size_of_part(this, name, view, width);
        let left = if is_centered {
            ((width - size.width) / 2.0).round()
        } else {
            0.0
        };
        places.push((view, Rect::new(left, top, size.width, size.height)));
        top += size.height;
        last = name;
    }
    (places, top)
}

/// The room around the parts: the configuration's own margins, or those of the view around where they are larger.
fn around(this: Id) -> Insets {
    let settings = get_id(this, SETTINGS);
    let mut room = margins(settings, 0);
    let axes = property_get(settings, "axesPreservingSuperviewLayoutMargins").unwrap_or(3);
    let outer: Insets = ask(this, "layoutMargins");
    if axes & 1 != 0 {
        room.left = room.left.max(outer.left).max(SIDE);
        room.right = room.right.max(outer.right).max(SIDE);
    }
    if axes & 2 != 0 {
        room.top = room.top.max(outer.top);
        room.bottom = room.bottom.max(outer.bottom);
    }
    room
}

extern "C" fn lay_out(this: Id, _: Sel) {
    if get_id(this, SETTINGS) == 0 {
        return;
    }
    let size = frame_of(this).size;
    let whole = Rect {
        size,
        ..Rect::default()
    };
    set_frame(get_id(this, "backgroundPart"), whole);
    let holder = holder(this);
    set_frame(holder, whole);
    let room = around(this);
    let width = (size.width - room.left - room.right).clamp(0.0, WIDEST);
    let (places, height) = stacked(this, width);
    let left = room.left + (size.width - room.left - room.right - width) / 2.0;
    let free = size.height - room.top - room.bottom - height;
    let top = room.top + (free / 2.0).max(0.0).round();
    for (view, mut place) in places {
        place.origin.x += left;
        place.origin.y += top;
        set_frame(view, place);
    }
    let content = Size {
        width: size.width,
        height: if free < 0.0 {
            height + room.top + room.bottom
        } else {
            0.0
        },
    };
    send_struct(holder, "setContentSize:", content);
}

extern "C" fn size_that_fits(this: Id, _: Sel, wanted: Size) -> Size {
    let room = around(this);
    let width = (wanted.width - room.left - room.right).clamp(0.0, WIDEST);
    let (places, height) = stacked(this, width);
    let widest = places.iter().map(|(_, place)| place.size.width).fold(0.0, f64::max);
    Size {
        width: widest + room.left + room.right,
        height: height + room.top + room.bottom,
    }
}

// ----- View controllers -----

const OF_CONTROLLER: &str = "contentUnavailableConfiguration";
const VIEW: &str = "contentUnavailableView";
const WAITS: &str = "contentUnavailableWaits";

extern "C" fn of_controller(this: Id, _: Sel) -> Id {
    get_id(this, OF_CONTROLLER)
}

/// Shows the configuration's view over everything else of the screen, or takes it away.
extern "C" fn set_of_controller(this: Id, _: Sel, settings: Id) {
    let copy = if settings == 0 {
        0
    } else {
        runtime::send(settings, "copy", &[])
    };
    property_set_object(this, OF_CONTROLLER, copy);
    counted::release(copy);
    let old = get_id(this, VIEW);
    if copy == 0 {
        if old != 0 {
            runtime::send(old, "removeFromSuperview", &[]);
            property_set_object(this, VIEW, 0);
        }
        return;
    }
    let takes = old != 0
        && runtime::responds(old, "supportsConfiguration:")
        && runtime::send(old, "supportsConfiguration:", &[copy]) as u8 != 0;
    if takes {
        runtime::send(old, "setConfiguration:", &[copy]);
        return;
    }
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    let made = runtime::send(copy, "makeContentView", &[]);
    property_set_object(this, VIEW, made);
    let view = runtime::send(this, "view", &[]);
    let whole = Rect {
        size: frame_of(view).size,
        ..Rect::default()
    };
    set_frame(made, whole);
    /// `UIViewAutoresizingFlexibleWidth` and `…Height`
    const FOLLOWS: usize = 1 << 1 | 1 << 4;
    runtime::send(made, "setAutoresizingMask:", &[FOLLOWS]);
    runtime::send(view, "addSubview:", &[made]);
}

extern "C" fn state_of_controller(this: Id, _: Sel) -> Id {
    let state = of_view(UNAVAILABLE_STATE, this);
    // What is typed into the screen's search field.
    let item = runtime::send(this, "navigationItem", &[]);
    let search = if item != 0 && runtime::responds(item, "searchController") {
        runtime::send(item, "searchController", &[])
    } else {
        0
    };
    if search != 0 {
        let text = runtime::send(runtime::send(search, "searchBar", &[]), "text", &[]);
        runtime::send(state, "setSearchText:", &[text]);
    }
    state
}

/// Asks the controller once later in this turn, however often this is called.
extern "C" fn need_controller_update(this: Id, _: Sel) {
    if get_flag(this, WAITS, false) {
        return;
    }
    property_set(this, WAITS, 1);
    counted::retain(this);
    later(move || {
        property_set(this, WAITS, 0);
        let [state, update] = [
            "_bridgedContentUnavailableConfigurationState",
            "_bridgedUpdateContentUnavailableConfigurationUsingState:",
        ];
        let (state, update) = if runtime::responds(this, state) && runtime::responds(this, update) {
            (state, update)
        } else {
            (
                "contentUnavailableConfigurationState",
                "updateContentUnavailableConfigurationUsingState:",
            )
        };
        let state = runtime::send(this, state, &[]);
        runtime::send(this, update, &[state]);
        counted::release(this);
    });
}

extern "C" fn update_controller(this: Id, _: Sel, state: Id) {
    let settings = get_id(this, OF_CONTROLLER);
    if settings != 0 && runtime::responds(settings, "updatedConfigurationForState:") {
        let updated = runtime::send(settings, "updatedConfigurationForState:", &[state]);
        let view = get_id(this, VIEW);
        if view != 0 {
            runtime::send(view, "setConfiguration:", &[updated]);
        }
    }
}
