//! `UIColorWell`: a ring of hues around the chosen color; a tap opens the color picker.
//!
//! Used by `super`. Uses `super::{on, part, clear_parts}`, `controls::helpers`, `graphics`, `shared` and
//! `apple_objects::runtime`.
//!
//! The well is the picker's delegate while it is open, so that a color chosen there fills the well and the
//! app hears of it as a changed value.
//!
//! Main parts, in order: `register`, the settings, drawing, and the picker.

use super::{clear_parts, on, part, TOUCH_UP_INSIDE, VALUE_CHANGED};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    colored, frame_of, get_flag, get_id, new_object, new_view_named, set_frame, super_init_frame, view_class,
};
use crate::apple::screens::controls::own_size_changed;
use crate::apple::screens::views::window_of;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const SIDE: f64 = 28.0;
const DETACHED_SIDE: f64 = 36.0;
const DOTS: usize = 24;

pub(super) fn register() {
    let well = view_class("UIColorWell", "UIControl");
    methods(
        well,
        &[
            ("initWithFrame:", init as usize),
            ("didMoveToWindow", moved_to_window as usize),
            ("layoutSubviews", layout as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("selectedColor", selected as usize),
            ("setSelectedColor:", set_selected as usize),
            ("supportsAlpha", alpha as usize),
            ("setSupportsAlpha:", set_alpha as usize),
            ("supportsEyedropper", eyedropper as usize),
            ("setSupportsEyedropper:", set_eyedropper as usize),
            ("maximumLinearExposure", exposure as usize),
            ("setMaximumLinearExposure:", set_exposure as usize),
            ("gamebridgeOpenPicker:", open as usize),
            (
                "colorPickerViewController:didSelectColor:continuously:",
                picked as usize,
            ),
            ("colorPickerViewControllerDidFinish:", finished as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIControl", frame);
    let tap = new_view_named("UIButton", Rect::default());
    on(tap, this, "gamebridgeOpenPicker:", TOUCH_UP_INSIDE);
    runtime::send(this, "addSubview:", &[tap]);
    property_set(this, "wellButton", tap as u64);
    counted::release(tap);
    draw(this);
    this
}

fn side_of(this: Id) -> f64 {
    if window_of(this) == 0 {
        DETACHED_SIDE
    } else {
        SIDE
    }
}

extern "C" fn moved_to_window(this: Id, _: Sel) {
    own_size_changed(this);
    draw(this);
}

extern "C" fn layout(this: Id, _: Sel) {
    draw(this);
}

extern "C" fn size_that_fits(this: Id, _: Sel, _size: Size) -> Size {
    let side = side_of(this);
    Size {
        width: side,
        height: side,
    }
}

extern "C" fn intrinsic(this: Id, _: Sel) -> Size {
    let side = side_of(this);
    Size {
        width: side,
        height: side,
    }
}

// ----- Settings -----

extern "C" fn title(this: Id, _: Sel) -> Id {
    get_id(this, "title")
}

extern "C" fn set_title(this: Id, _: Sel, value: Id) {
    let own = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, "title", own);
    counted::release(own);
}

extern "C" fn selected(this: Id, _: Sel) -> Id {
    get_id(this, "selectedColor")
}

extern "C" fn set_selected(this: Id, _: Sel, color: Id) {
    property_set_object(this, "selectedColor", color);
    draw(this);
}

extern "C" fn alpha(this: Id, _: Sel) -> bool {
    get_flag(this, "supportsAlpha", true)
}

extern "C" fn set_alpha(this: Id, _: Sel, value: bool) {
    property_set(this, "supportsAlpha", value.into());
}

extern "C" fn eyedropper(this: Id, _: Sel) -> bool {
    get_flag(this, "supportsEyedropper", true)
}

extern "C" fn set_eyedropper(this: Id, _: Sel, value: bool) {
    property_set(this, "supportsEyedropper", value.into());
}

extern "C" fn exposure(this: Id, _: Sel) -> f64 {
    property_get(this, "maximumLinearExposure").map_or(1.0, f64::from_bits)
}

extern "C" fn set_exposure(this: Id, _: Sel, value: f64) {
    property_set(this, "maximumLinearExposure", value.to_bits());
}

// ----- Drawing -----

/// The color of a hue turned `turn` of the way round.
fn hue(turn: f64) -> [f64; 4] {
    let channel = |shift: f64| {
        let place = (turn * 6.0 + shift).rem_euclid(6.0);
        (place.min(4.0 - place)).clamp(0.0, 1.0)
    };
    [channel(2.0), channel(0.0), channel(4.0), 1.0]
}

fn disc(parent: Id, middle: (f64, f64), side: f64, color: Id) {
    let frame = Rect::new(middle.0 - side / 2.0, middle.1 - side / 2.0, side, side);
    let view = part(parent, "UIView", frame);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(view, "setBackgroundColor:", &[color]);
    send_struct(runtime::send(view, "layer", &[]), "setCornerRadius:", side / 2.0);
}

fn draw(this: Id) {
    clear_parts(this);
    let size = frame_of(this).size;
    let side = size.width.min(size.height).max(SIDE);
    let middle = (size.width / 2.0, size.height / 2.0);
    for index in 0..DOTS {
        let turn = index as f64 / DOTS as f64;
        let angle = turn * std::f64::consts::TAU;
        let ring = side / 2.0 - 3.0;
        let place = (middle.0 + ring * angle.cos(), middle.1 + ring * angle.sin());
        disc(this, place, 5.0, colored(hue(turn)));
    }
    let color = get_id(this, "selectedColor");
    if color != 0 {
        disc(this, middle, side - 10.0, color);
    }
    let tap = get_id(this, "wellButton");
    if tap != 0 {
        set_frame(tap, Rect::new(0.0, 0.0, size.width, size.height));
        runtime::send(this, "bringSubviewToFront:", &[tap]);
    }
}

// ----- The picker -----

/// The view controller showing `view`, or whatever it has presented on top.
fn presenter_of(view: Id) -> Id {
    let class = runtime::class_named("UIViewController");
    let mut current = view;
    while current != 0 && runtime::send(current, "isKindOfClass:", &[class]) & 0xFF == 0 {
        current = runtime::send(current, "nextResponder", &[]);
    }
    while current != 0 {
        match runtime::send(current, "presentedViewController", &[]) {
            0 => break,
            above => current = above,
        }
    }
    current
}

extern "C" fn open(this: Id, _: Sel, _sender: Id) {
    let presenter = presenter_of(this);
    if presenter == 0 || !get_flag(this, "enabled", true) {
        return;
    }
    let picker = new_object("UIColorPickerViewController");
    runtime::send(picker, "setSupportsAlpha:", &[usize::from(alpha(this, 0))]);
    runtime::send(picker, "setSelectedColor:", &[get_id(this, "selectedColor")]);
    runtime::send(picker, "setTitle:", &[get_id(this, "title")]);
    runtime::send(picker, "setDelegate:", &[this]);
    runtime::send(presenter, "presentViewController:animated:completion:", &[picker, 1, 0]);
    counted::release(picker);
}

extern "C" fn picked(this: Id, _: Sel, _picker: Id, color: Id, _continuously: u8) {
    set_selected(this, 0, color);
    runtime::send(this, "sendActionsForControlEvents:", &[VALUE_CHANGED]);
}

/// Nothing is left to do: the well has had each color as it was chosen.
extern "C" fn finished(_this: Id, _: Sel, _picker: Id) {}
