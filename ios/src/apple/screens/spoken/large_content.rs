//! The large content viewer: holding a bar item shows it big in the middle of the screen.
//!
//! Used by `super::register`. Uses `screens::{controls, views}`, `graphics::geometry`,
//! `core_data::string`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the text size, the interaction, the large copy, and images
//! that grow with the text size.
//!
//! As on iOS it appears only at the accessibility text sizes.

use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::{color_of, get_id, new_view_named};
use crate::apple::screens::views::key_window;
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The side of the large copy and the room inside it.
const SIDE: f64 = 220.0;
const MARGIN: f64 = 20.0;
const TITLE_HEIGHT: f64 = 60.0;
/// `UIGestureRecognizerState`.
const BEGAN: isize = 1;
const CHANGED: isize = 2;
const ENDED: isize = 3;
/// `UIControlEventTouchUpInside`.
const TAPPED: usize = 1 << 6;
/// How much bigger than at the ordinary size the body text is, by accessibility category.
const GROWTH: [(&str, f64); 5] = [
    ("AccessibilityM", 28.0 / 17.0),
    ("AccessibilityL", 33.0 / 17.0),
    ("AccessibilityXL", 40.0 / 17.0),
    ("AccessibilityXXL", 47.0 / 17.0),
    ("AccessibilityXXXL", 53.0 / 17.0),
];

/// The large copy on screen and the item it shows, both held.
static SHOWN: Mutex<(Id, Id)> = Mutex::new((0, 0));
static PLAIN_IMAGE_SIZE: OnceLock<usize> = OnceLock::new();

pub(super) fn register() {
    let interaction = runtime::class_named("UILargeContentViewerInteraction");
    class_methods(interaction, &[("isEnabled", enabled as usize)]);
    methods(
        interaction,
        &[
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
            ("gestureRecognizerForExclusionRelationship", recognizer as usize),
            ("_held:", held as usize),
        ],
    );
    let image_view = runtime::class_named("UIImageView");
    let measure = runtime::sel("intrinsicContentSize");
    let plain = runtime::lock().lookup(image_view, measure);
    if let Some(plain) = plain {
        let _ = PLAIN_IMAGE_SIZE.set(plain);
    }
    methods(image_view, &[("intrinsicContentSize", image_size as usize)]);
}

// ----- The text size -----

/// How much content grows at the text size a view has; 1 at the ordinary sizes.
fn growth(view: Id) -> f64 {
    let traits = runtime::send(view, "traitCollection", &[]);
    let category = runtime::send(traits, "preferredContentSizeCategory", &[]);
    if category == 0 {
        return 1.0;
    }
    let category = string::get(category);
    let found = GROWTH.into_iter().find(|(end, _)| category.ends_with(end));
    found.map_or(1.0, |(_, factor)| factor)
}

extern "C" fn enabled(_: Class, _: Sel) -> bool {
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    growth(screen) > 1.0
}

// ----- The interaction -----

extern "C" fn recognizer(this: Id, _: Sel) -> Id {
    if get_id(this, "gesture") == 0 {
        let gesture = runtime::send(runtime::class_named("UILongPressGestureRecognizer"), "alloc", &[]);
        let gesture = runtime::send(gesture, "initWithTarget:action:", &[this, runtime::sel("_held:")]);
        property_set_object(this, "gesture", gesture);
        runtime::send(gesture, "release", &[]);
    }
    get_id(this, "gesture")
}

extern "C" fn will_move(this: Id, _: Sel, _next: Id) {
    let (view, gesture) = (get_id(this, "view"), get_id(this, "gesture"));
    if view != 0 && gesture != 0 {
        runtime::send(view, "removeGestureRecognizer:", &[gesture]);
    }
}

extern "C" fn did_move(this: Id, selector: Sel, view: Id) {
    property_set(this, "view", view as u64);
    if view != 0 {
        runtime::send(view, "addGestureRecognizer:", &[recognizer(this, selector)]);
    }
}

/// The nearest view at `point` of `view` that wants to be shown large.
fn item_at(view: Id, point: Point) -> Id {
    let selector = runtime::sel("hitTest:withEvent:");
    let Some(found) = runtime::imp_for(view, selector) else {
        return 0;
    };
    let test: extern "C" fn(Id, Sel, Point, Id) -> Id = unsafe { std::mem::transmute(found) };
    let mut current = test(view, selector, point, 0);
    while current != 0 {
        if ask::<bool>(current, "showsLargeContentViewer") {
            return current;
        }
        if current == view {
            break;
        }
        current = runtime::send(current, "superview", &[]);
    }
    0
}

fn location(gesture: Id, view: Id) -> Point {
    let selector = runtime::sel("locationInView:");
    match runtime::imp_for(gesture, selector) {
        Some(found) => {
            let place: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
            place(gesture, selector, view)
        }
        None => Point::default(),
    }
}

extern "C" fn held(this: Id, _: Sel, gesture: Id) {
    let view = get_id(this, "view");
    let state = runtime::send(gesture, "state", &[]) as isize;
    let point = location(gesture, view);
    match state {
        BEGAN | CHANGED if growth(view) > 1.0 => show(item_at(view, point)),
        ENDED => {
            let item = hide();
            let delegate = get_id(this, "delegate");
            let ends = "largeContentViewerInteraction:didEndOnItem:atPoint:";
            if delegate != 0 && runtime::responds(delegate, ends) {
                if let Some(found) = runtime::imp_to_tell(delegate, runtime::sel(ends)) {
                    let tell: extern "C" fn(Id, Sel, Id, Id, Point) = unsafe { std::mem::transmute(found) };
                    tell(delegate, runtime::sel(ends), this, item, point);
                }
            } else if item != 0 && runtime::responds(item, "sendActionsForControlEvents:") {
                runtime::send(item, "sendActionsForControlEvents:", &[TAPPED]);
            }
            runtime::send(item, "release", &[]);
        }
        BEGAN | CHANGED => {}
        _ => {
            runtime::send(hide(), "release", &[]);
        }
    }
}

// ----- The large copy -----

/// Takes the copy away, giving the item it showed (which the caller lets go of).
fn hide() -> Id {
    let mut shown = SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (copy, item) = std::mem::take(&mut *shown);
    drop(shown);
    if copy != 0 {
        runtime::send(copy, "removeFromSuperview", &[]);
        runtime::send(copy, "release", &[]);
    }
    item
}

fn show(item: Id) {
    let now = SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).1;
    if now == item {
        return;
    }
    runtime::send(hide(), "release", &[]);
    if item == 0 {
        return;
    }
    let window = key_window();
    let screen = ask::<Rect>(window, "bounds").size;
    let place = Rect::new((screen.width - SIDE) / 2.0, (screen.height - SIDE) / 2.0, SIDE, SIDE);
    let copy = new_view_named("UIView", place);
    runtime::send(copy, "setUserInteractionEnabled:", &[0]);
    runtime::send(copy, "setBackgroundColor:", &[color_of([0.1, 0.1, 0.1, 0.85])]);
    send_struct(runtime::send(copy, "layer", &[]), "setCornerRadius:", 20.0_f64);
    let title = runtime::send(item, "largeContentTitle", &[]);
    let image = runtime::send(item, "largeContentImage", &[]);
    let inner = SIDE - 2.0 * MARGIN;
    if image != 0 {
        let height = if title == 0 { inner } else { inner - TITLE_HEIGHT };
        let picture = new_view_named("UIImageView", Rect::new(MARGIN, MARGIN, inner, height));
        // `UIViewContentModeScaleAspectFit`.
        runtime::send(picture, "setContentMode:", &[1]);
        runtime::send(picture, "setImage:", &[image]);
        runtime::send(picture, "setTintColor:", &[color_of([1.0; 4])]);
        runtime::send(copy, "addSubview:", &[picture]);
        runtime::send(picture, "release", &[]);
    }
    if title != 0 {
        let top = if image == 0 {
            MARGIN
        } else {
            SIDE - MARGIN - TITLE_HEIGHT
        };
        let height = if image == 0 { inner } else { TITLE_HEIGHT };
        let label = new_view_named("UILabel", Rect::new(MARGIN, top, inner, height));
        runtime::send(label, "setText:", &[title]);
        runtime::send(label, "setTextColor:", &[color_of([1.0; 4])]);
        // `NSTextAlignmentCenter`.
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(label, "setNumberOfLines:", &[0]);
        runtime::send(copy, "addSubview:", &[label]);
        runtime::send(label, "release", &[]);
    }
    runtime::send(window, "addSubview:", &[copy]);
    runtime::send(item, "retain", &[]);
    *SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (copy, item);
}

// ----- Images that grow -----

extern "C" fn image_size(this: Id, selector: Sel) -> Size {
    let Some(&plain) = PLAIN_IMAGE_SIZE.get() else {
        return Size::default();
    };
    let plain: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(plain) };
    let size = plain(this, selector);
    let adjusts = property_get(this, "adjustsImageSizeForAccessibilityContentSizeCategory").unwrap_or(0) != 0;
    // A view without an image says it has no size of its own with a negative number.
    if !adjusts || size.width < 0.0 {
        return size;
    }
    let factor = growth(this);
    Size {
        width: size.width * factor,
        height: size.height * factor,
    }
}
