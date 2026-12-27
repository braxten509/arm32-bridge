//! `UICalendarViewDecoration`: the dot, picture or view a day carries under its number.
//!
//! Used by `super` and `super::drawing`. Uses `controls::helpers`, `shared::{counted, object, properties}`,
//! `apple_objects::runtime` and `apple_system::mach`.
//!
//! The app's delegate makes one for each day shown; a custom one asks its block for the view when drawn.
//!
//! Main parts, in order: `register`, the makers, and drawing.

use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{frame_of, get_id, new_view_named, set_frame};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CLASS: &str = "UICalendarViewDecoration";
/// What a decoration shows.
const DOT: u64 = 0;
const PICTURE: u64 = 1;
const CUSTOM: u64 = 2;
/// `UICalendarViewDecorationSize` medium, the usual one.
const MEDIUM: isize = 1;

pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", 8);
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithImage:color:size:", init_picture as usize),
            ("initWithCustomViewProvider:", init_custom as usize),
        ],
    );
    class_methods(
        class,
        &[
            ("decorationWithColor:size:", colored_dot as usize),
            ("decorationWithImage:", picture as usize),
            ("decorationWithImage:color:size:", tinted_picture as usize),
            ("decorationWithCustomViewProvider:", custom as usize),
        ],
    );
}

fn set_up(this: Id, kind: u64, image: Id, color: Id, size: isize) -> Id {
    property_set(this, "decorationKind", kind);
    property_set_object(this, "decorationImage", image);
    property_set_object(this, "decorationColor", color);
    property_set(this, "decorationSize", size as u64);
    this
}

fn made(class: Class, kind: u64, image: Id, color: Id, size: isize) -> Id {
    counted::autorelease(set_up(runtime::alloc_instance(class), kind, image, color, size))
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    set_up(this, DOT, 0, 0, MEDIUM)
}

extern "C" fn init_picture(this: Id, _: Sel, image: Id, color: Id, size: isize) -> Id {
    let kind = if image == 0 { DOT } else { PICTURE };
    set_up(this, kind, image, color, size)
}

extern "C" fn init_custom(this: Id, _: Sel, provider: Id) -> Id {
    set_up(this, CUSTOM, 0, 0, MEDIUM);
    let own = if provider == 0 {
        0
    } else {
        runtime::send(provider, "copy", &[])
    };
    property_set_object(this, "decorationProvider", own);
    counted::release(own);
    this
}

extern "C" fn colored_dot(class: Class, _: Sel, color: Id, size: isize) -> Id {
    made(class, DOT, 0, color, size)
}

extern "C" fn picture(class: Class, _: Sel, image: Id) -> Id {
    made(class, PICTURE, image, 0, MEDIUM)
}

extern "C" fn tinted_picture(class: Class, _: Sel, image: Id, color: Id, size: isize) -> Id {
    let kind = if image == 0 { DOT } else { PICTURE };
    made(class, kind, image, color, size)
}

extern "C" fn custom(class: Class, _: Sel, provider: Id) -> Id {
    let made = made(class, CUSTOM, 0, 0, MEDIUM);
    let own = if provider == 0 {
        0
    } else {
        runtime::send(provider, "copy", &[])
    };
    property_set_object(made, "decorationProvider", own);
    counted::release(own);
    made
}

fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    runtime::send(parent, "addSubview:", &[view]);
    counted::autorelease(view);
    view
}

/// Draws a decoration centered in `room` of a day's cell.
pub(super) fn draw(decoration: Id, cell: Id, room: Rect) {
    let size = property_get(decoration, "decorationSize").map_or(MEDIUM, |value| value as isize);
    let color = match get_id(decoration, "decorationColor") {
        0 => runtime::send(runtime::class_named("UIColor"), "systemGrayColor", &[]),
        own => own,
    };
    let middle = (
        room.origin.x + room.size.width / 2.0,
        room.origin.y + room.size.height / 2.0,
    );
    let square = |side: f64| Rect::new(middle.0 - side / 2.0, middle.1 - side / 2.0, side, side);
    match property_get(decoration, "decorationKind").unwrap_or(DOT) {
        PICTURE => {
            let side = [10.0, 14.0, 18.0][size.clamp(0, 2) as usize];
            let view = part(cell, "UIImageView", square(side));
            runtime::send(view, "setContentMode:", &[1]);
            runtime::send(view, "setTintColor:", &[color]);
            runtime::send(view, "setImage:", &[get_id(decoration, "decorationImage")]);
        }
        CUSTOM => {
            let provider = get_id(decoration, "decorationProvider");
            if provider == 0 {
                return;
            }
            // SAFETY: a `UIView *(^)(void)`.
            let invoke: extern "C" fn(usize) -> Id =
                unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
            let view = invoke(provider);
            if view == 0 {
                return;
            }
            let own = frame_of(view).size;
            let width = if own.width > 0.0 {
                own.width.min(room.size.width)
            } else {
                room.size.width
            };
            let height = if own.height > 0.0 {
                own.height.min(room.size.height)
            } else {
                room.size.height
            };
            set_frame(
                view,
                Rect::new(middle.0 - width / 2.0, middle.1 - height / 2.0, width, height),
            );
            runtime::send(cell, "addSubview:", &[view]);
        }
        _ => {
            let side = [4.0, 6.0, 8.0][size.clamp(0, 2) as usize];
            let dot = part(cell, "UIView", square(side));
            runtime::send(dot, "setBackgroundColor:", &[color]);
            send_struct(runtime::send(dot, "layer", &[]), "setCornerRadius:", side / 2.0);
        }
    }
}
