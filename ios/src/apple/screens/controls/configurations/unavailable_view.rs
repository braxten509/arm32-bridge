//! `UIContentUnavailableView`, and the one a screen shows over itself for its configuration.
//!
//! Used by `super::{register, unavailable}`. Uses `super::{background_view, states, unavailable, unavailable_places}`,
//! `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making, showing a configuration, laying out, and view controllers.

use super::background_view;
use super::states::{of_view, UNAVAILABLE_STATE};
use super::system_color;
use super::unavailable::{self, style_of, Style};
use super::unavailable_places::{arrange, SETTINGS};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_float, get_id, later, new_view_named, reads_leftwards, set_frame, super_init_frame,
    view_class,
};
use crate::apple::screens::controls::spinners::PAGE;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UIContentUnavailableView";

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
            ("intrinsicContentSize", own_size as usize),
            ("systemLayoutSizeFittingSize:", fitting as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                fitting_with as usize,
            ),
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

/// Whether the content moves with a finger where it is higher than the view; else some of it goes.
extern "C" fn is_scrollable(this: Id, _: Sel) -> bool {
    get_flag(this, "scrollEnabled", false)
}

extern "C" fn set_scrollable(this: Id, _: Sel, value: bool) {
    property_set(this, "scrollEnabled", value.into());
    runtime::send(holder(this), "setScrollEnabled:", &[usize::from(value)]);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// The scroll view all parts lie in.
fn holder(this: Id) -> Id {
    const KEY: &str = "scrollView";
    if get_id(this, KEY) == 0 {
        let made = new_view_named("UIScrollView", Rect::default());
        runtime::send(made, "setScrollEnabled:", &[usize::from(is_scrollable(this, 0))]);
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
        runtime::send(spinner, "setActivityIndicatorViewStyle:", &[PAGE as usize]);
        runtime::send(spinner, "setColor:", &[system_color("secondaryLabelColor")]);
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
    let symbols = runtime::send(looks, "preferredSymbolConfiguration", &[]);
    runtime::send(view, "setPreferredSymbolConfiguration:", &[symbols]);
    runtime::send(view, "setImage:", &[image]);
    runtime::send(view, "setTintColor:", &[runtime::send(looks, "tintColor", &[])]);
    /// `UIViewContentModeScaleToFill`: a picture with a largest size is squeezed into it.
    const FILLS: usize = 0;
    runtime::send(view, "setContentMode:", &[FILLS]);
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
    let places = arrange(this, size, is_scrollable(this, 0));
    let turned = reads_leftwards(this);
    for part in places.parts {
        let mut place = part.place;
        if turned {
            place.origin.x = size.width - place.origin.x - place.size.width;
        }
        set_frame(part.view, place);
        send_struct(part.view, "setAlpha:", if part.fits { 1.0f64 } else { 0.0 });
    }
    let content = Size {
        width: size.width,
        height: match is_scrollable(this, 0) {
            true => places.size.height.max(size.height),
            false => size.height,
        },
    };
    send_struct(holder, "setContentSize:", content);
}

/// How large the parts are that have room in `wanted`; a side of 0 is as long as it likes.
extern "C" fn size_that_fits(this: Id, _: Sel, wanted: Size) -> Size {
    let or_endless = |side: f64| if side > 0.0 { side } else { f64::MAX };
    let width = or_endless(wanted.width);
    let own = arrange(this, Size { width, ..wanted }, is_scrollable(this, 0)).size;
    Size {
        height: own.height.min(or_endless(wanted.height)),
        ..own
    }
}

extern "C" fn own_size(this: Id, selector: Sel) -> Size {
    size_that_fits(this, selector, Size::default())
}

extern "C" fn fitting(this: Id, selector: Sel, wanted: Size) -> Size {
    fitting_with(this, selector, wanted, 50.0, 50.0)
}

extern "C" fn fitting_with(this: Id, selector: Sel, wanted: Size, across: f32, down: f32) -> Size {
    const REQUIRED: f32 = 1000.0;
    let width = if across >= REQUIRED { wanted.width } else { 0.0 };
    let own = size_that_fits(this, selector, Size { width, height: 0.0 });
    Size {
        width: if across >= REQUIRED {
            wanted.width
        } else {
            own.width.max(wanted.width)
        },
        height: if down >= REQUIRED {
            wanted.height
        } else {
            own.height.max(wanted.height)
        },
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
