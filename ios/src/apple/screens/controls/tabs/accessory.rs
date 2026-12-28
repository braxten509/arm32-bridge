//! `UITabAccessory`: a view of the app's that stands on the tab bar, as a player's controls do.
//!
//! Used by `super` and `super::controller`. Uses `controls::helpers`, `graphics`, `screens::traits`,
//! `shared::{counted, object, properties}` and `apple_objects::runtime`.
//!
//! The view sits in a capsule above the bar; while the bar is minimized it moves down beside the circle. Its
//! trait `tabAccessoryEnvironment` says which of the two it is.
//!
//! Main parts, in order: `register`, the class, and layout.

use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{colored, frame_of, get_id, new_view_named, set_frame};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};

const HEIGHT: f64 = 48.0;
const SIDE: f64 = 12.0;
const GAP: f64 = 8.0;
/// Where the capsule starts beside a minimized bar's circle.
const BESIDE: f64 = 72.0;
/// `UITabAccessoryEnvironment`.
const REGULAR: usize = 1;
const INLINE: usize = 2;
const FILL: Shade = ([1.0, 1.0, 1.0, 0.94], [0.16, 0.16, 0.18, 0.94]);
const EDGE: [f64; 4] = [0.0, 0.0, 0.0, 0.1];

pub(super) fn register() {
    let class = define_class("UITabAccessory", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithContentView:", init as usize),
            ("contentView", content_view as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, content: Id) -> Id {
    property_set_object(this, "contentView", content);
    this
}

extern "C" fn content_view(this: Id, _: Sel) -> Id {
    get_id(this, "contentView")
}

/// The capsule around the accessory's view, made when first laid out.
fn capsule_of(accessory: Id) -> Id {
    let known = get_id(accessory, "capsule");
    if known != 0 {
        return known;
    }
    let made = new_view_named("UIView", Rect::default());
    runtime::send(made, "setBackgroundColor:", &[shade_color(FILL)]);
    runtime::send(made, "setClipsToBounds:", &[1]);
    let layer = runtime::send(made, "layer", &[]);
    send_struct(layer, "setCornerRadius:", HEIGHT / 2.0);
    send_struct(layer, "setBorderWidth:", 0.5f64);
    let edge = runtime::send(colored(EDGE), "CGColor", &[]);
    runtime::send(layer, "setBorderColor:", &[edge]);
    property_set_object(accessory, "capsule", made);
    counted::release(made);
    made
}

/// Takes an accessory that is being replaced off the screen.
pub(super) fn take_out(accessory: Id) {
    if accessory == 0 {
        return;
    }
    let capsule = get_id(accessory, "capsule");
    if capsule != 0 {
        runtime::send(capsule, "removeFromSuperview", &[]);
    }
}

/// Places the accessory and says how much of the content's height it takes.
pub(super) fn lay_out(accessory: Id, container: Id, content: Rect, bottom_bar: bool, minimized: bool) -> f64 {
    if accessory == 0 {
        return 0.0;
    }
    let view = get_id(accessory, "contentView");
    if view == 0 {
        return 0.0;
    }
    let capsule = capsule_of(accessory);
    if view_state(capsule).superview != container {
        runtime::send(container, "addSubview:", &[capsule]);
    }
    let height = frame_of(container).size.height;
    let inline = bottom_bar && minimized;
    let frame = if inline {
        let top = height - super::bar::bar_height() + (super::bar::bar_height() - HEIGHT) / 2.0;
        let wide = (frame_of(container).size.width - BESIDE - SIDE).max(0.0);
        Rect::new(BESIDE, top, wide, HEIGHT)
    } else {
        let bottom = if bottom_bar {
            height - super::bar::bar_height()
        } else {
            content.origin.y + content.size.height
        };
        let wide = (content.size.width - 2.0 * SIDE).max(0.0);
        Rect::new(content.origin.x + SIDE, bottom - HEIGHT - GAP, wide, HEIGHT)
    };
    set_frame(capsule, frame);
    if view_state(view).superview != capsule {
        runtime::send(capsule, "addSubview:", &[view]);
        runtime::send(view, "setAutoresizingMask:", &[18]);
    }
    set_frame(view, Rect::new(0.0, 0.0, frame.size.width, frame.size.height));
    let overrides = runtime::send(view, "traitOverrides", &[]);
    let environment = if inline { INLINE } else { REGULAR };
    runtime::send(overrides, "setTabAccessoryEnvironment:", &[environment]);
    if inline {
        0.0
    } else {
        HEIGHT + 2.0 * GAP
    }
}
