//! `UITextLoupeSession`: the magnifier that shows, larger, what a finger covers.
//!
//! Used by `super::{register, interaction}` and programs. Uses `graphics::pictures` for the picture of the view,
//! `super::super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, beginning, following the finger, and ending.

use super::{block, convert_box};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::pictures::view_image;
use crate::apple::screens::controls::helpers::{get_id, new_view_named, set_float_of, set_frame};
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const WIDTH: f64 = 120.0;
const HEIGHT: f64 = 44.0;
/// How far above the finger the loupe floats.
const LIFT: f64 = 56.0;
const LARGER: f64 = 1.4;

pub(super) fn register() {
    let class = define_class("UITextLoupeSession", "NSObject", 8);
    class_methods(
        class,
        &[(
            "beginLoupeSessionAtPoint:fromSelectionWidgetView:inView:",
            begin_at as usize,
        )],
    );
    methods(
        class,
        &[
            ("moveToPoint:withCaretRect:trackingCaret:", move_to as usize),
            ("invalidate", invalidate as usize),
            ("dealloc", dealloc as usize),
        ],
    );
}

extern "C" fn begin_at(_: Class, _: Sel, point: Point, _widget: Id, view: Id) -> Id {
    counted::autorelease(counted::retain(begin(point, view)))
}

/// A session showing the loupe over `point` of `view`, autoreleased; 0 if the view is not on screen.
pub(super) fn begin(point: Point, view: Id) -> Id {
    if view == 0 {
        return 0;
    }
    let window = runtime::send(view, "window", &[]);
    if window == 0 {
        return 0;
    }
    let picture = view_image(view, false, screen_points().2 * LARGER);
    if picture == 0 {
        return 0;
    }
    let loupe = new_view_named("UIView", Rect::new(0.0, 0.0, WIDTH, HEIGHT));
    runtime::send(loupe, "setUserInteractionEnabled:", &[0]);
    runtime::send(loupe, "setClipsToBounds:", &[1]);
    let ground = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(loupe, "setBackgroundColor:", &[ground]);
    let layer = runtime::send(loupe, "layer", &[]);
    set_float_of(layer, "setCornerRadius:", HEIGHT / 2.0);
    set_float_of(layer, "setBorderWidth:", 1.0);
    let edge = runtime::send(runtime::class_named("UIColor"), "separatorColor", &[]);
    runtime::send(layer, "setBorderColor:", &[runtime::send(edge, "CGColor", &[])]);
    let clear = runtime::send(runtime::class_named("UIColor"), "clearColor", &[]);
    let inside = block(loupe, Rect::default(), clear, 0.0);
    runtime::send(runtime::send(inside, "layer", &[]), "setContents:", &[picture]);
    counted::release(picture);
    runtime::send(window, "addSubview:", &[loupe]);

    let class = runtime::class_named("UITextLoupeSession");
    let session = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(session, "loupe", loupe);
    property_set_object(session, "inside", inside);
    property_set_object(session, "source", view);
    counted::release(loupe);
    follow(session, point);
    counted::autorelease(session)
}

/// Floats the loupe above a point of its view, showing what is there.
pub(super) fn follow(session: Id, point: Point) {
    let (loupe, inside, source) = (
        get_id(session, "loupe"),
        get_id(session, "inside"),
        get_id(session, "source"),
    );
    if loupe == 0 {
        return;
    }
    let window = runtime::send(loupe, "superview", &[]);
    let here = convert_box(Rect::new(point.x, point.y, 0.0, 0.0), source, window);
    let bounds: Rect = ask(window, "bounds");
    let left = (here.origin.x - WIDTH / 2.0).clamp(0.0, (bounds.size.width - WIDTH).max(0.0));
    let top = (here.origin.y - LIFT - HEIGHT / 2.0).max(0.0);
    set_frame(loupe, Rect::new(left, top, WIDTH, HEIGHT));
    let shown: Rect = ask(source, "bounds");
    let (across, down) = (point.x - shown.origin.x, point.y - shown.origin.y);
    let whole = Rect::new(
        WIDTH / 2.0 - across * LARGER,
        HEIGHT / 2.0 - down * LARGER,
        shown.size.width * LARGER,
        shown.size.height * LARGER,
    );
    set_frame(inside, whole);
}

extern "C" fn move_to(this: Id, _: Sel, point: Point, caret: Rect, tracking: bool) {
    // While it tracks the caret the loupe stays level with it.
    let point = match tracking && caret.size.height > 0.0 {
        true => Point {
            x: point.x,
            y: caret.origin.y + caret.size.height / 2.0,
        },
        false => point,
    };
    follow(this, point);
}

extern "C" fn invalidate(this: Id, _: Sel) {
    let loupe = get_id(this, "loupe");
    if loupe != 0 {
        runtime::send(loupe, "removeFromSuperview", &[]);
    }
    for part in ["loupe", "inside", "source"] {
        property_set_object(this, part, 0);
    }
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    invalidate(this, selector);
    crate::apple::screens::controls::helpers::object_dealloc(this, selector);
}
