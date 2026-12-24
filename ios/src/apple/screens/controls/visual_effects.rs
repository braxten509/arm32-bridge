//! `UIVisualEffectView` with `UIBlurEffect` and `UIVibrancyEffect`.
//!
//! Used by `super::register`. Uses `super::{control_parts, helpers}`, `graphics::geometry`,
//! `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the styles' tints, `register`, the effects, and the view.
//!
//! What is behind the view is not blurred: a blur style is drawn as a see-through tint of about its
//! brightness. Vibrancy changes nothing about how its content is drawn.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::control_parts::{paint, view_init};
use super::helpers::{call_rect, frame_of, get_id, new_view_named, view_class, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_PARENT: usize = (1 << 1) | (1 << 4);
/// Grey level and opacity for each `UIBlurEffectStyle`, from extra light (0) to dark chrome (20).
const TINTS: [(f64, f64); 21] = [
    (0.97, 0.82),
    (1.0, 0.30),
    (0.11, 0.73),
    (0.05, 0.85),
    (0.95, 0.80),
    (0.97, 0.88),
    (0.96, 0.55),
    (0.96, 0.66),
    (0.96, 0.78),
    (0.96, 0.90),
    (0.97, 0.84),
    (0.96, 0.55),
    (0.96, 0.66),
    (0.96, 0.78),
    (0.96, 0.90),
    (0.97, 0.84),
    (0.12, 0.55),
    (0.12, 0.66),
    (0.12, 0.78),
    (0.12, 0.90),
    (0.10, 0.84),
];
const REGULAR_STYLE: isize = 4;

/// Registers the effect classes and `UIVisualEffectView`.
pub(super) fn register() {
    let effect = define_class("UIVisualEffect", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        effect,
        &[("copyWithZone:", copy as usize), ("copy", copy_plain as usize)],
    );
    let blur = define_class("UIBlurEffect", "UIVisualEffect", OBJECT_INSTANCE_SIZE);
    class_methods(blur, &[("effectWithStyle:", blur_with_style as usize)]);
    let vibrancy = define_class("UIVibrancyEffect", "UIVisualEffect", OBJECT_INSTANCE_SIZE);
    class_methods(
        vibrancy,
        &[
            ("effectForBlurEffect:", vibrancy_for_blur as usize),
            ("effectForBlurEffect:style:", vibrancy_for_blur_style as usize),
            ("widgetPrimaryVibrancyEffect", widget_vibrancy as usize),
            ("widgetSecondaryVibrancyEffect", widget_vibrancy as usize),
            ("notificationCenterVibrancyEffect", widget_vibrancy as usize),
        ],
    );
    let view = view_class("UIVisualEffectView", "UIView");
    methods(
        view,
        &[
            ("initWithEffect:", init_with_effect as usize),
            ("initWithFrame:", init_with_frame as usize),
            ("effect", effect_of as usize),
            ("setEffect:", set_effect as usize),
            ("contentView", content_view as usize),
        ],
    );
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

extern "C" fn copy_plain(this: Id, _: Sel) -> Id {
    runtime::send(this, "retain", &[])
}

/// One effect object per class and style: effects never change.
fn shared_effect(class: &'static str, style: isize) -> Id {
    static MADE: Mutex<BTreeMap<(&str, isize), usize>> = Mutex::new(BTreeMap::new());
    if let Some(&made) = MADE.lock().unwrap().get(&(class, style)) {
        return made as Id;
    }
    let effect = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    property_set(effect, "effectStyle", style as u64);
    *MADE.lock().unwrap().entry((class, style)).or_insert(effect as usize) as Id
}

extern "C" fn blur_with_style(_: Class, _: Sel, style: isize) -> Id {
    shared_effect("UIBlurEffect", style)
}

extern "C" fn vibrancy_for_blur(_: Class, _: Sel, blur: Id) -> Id {
    let style = property_get(blur, "effectStyle").map_or(REGULAR_STYLE, |style| style as isize);
    shared_effect("UIVibrancyEffect", style)
}

extern "C" fn vibrancy_for_blur_style(this: Class, selector: Sel, blur: Id, _vibrancy: isize) -> Id {
    vibrancy_for_blur(this, selector, blur)
}

extern "C" fn widget_vibrancy(_: Class, _: Sel) -> Id {
    shared_effect("UIVibrancyEffect", REGULAR_STYLE)
}

/// The view's content view, made the first time.
extern "C" fn content_view(this: Id, _: Sel) -> Id {
    match get_id(this, "effectContent") {
        0 => {
            let size = frame_of(this).size;
            let content = new_view_named("UIView", Rect::new(0.0, 0.0, size.width, size.height));
            runtime::send(content, "setAutoresizingMask:", &[FILLS_PARENT]);
            property_set_object(this, "effectContent", content);
            runtime::send(this, "addSubview:", &[content]);
            content
        }
        content => content,
    }
}

extern "C" fn effect_of(this: Id, _: Sel) -> Id {
    get_id(this, "effect")
}

extern "C" fn set_effect(this: Id, _: Sel, effect: Id) {
    property_set_object(this, "effect", effect);
    let mut tint = [0.0; 4];
    if effect != 0 {
        let class = lock().class_of(effect);
        let blur = runtime::class_named("UIBlurEffect");
        if lock().is_subclass(class, blur) {
            let style = property_get(effect, "effectStyle").map_or(REGULAR_STYLE, |style| style as isize);
            let (grey, opacity) = usize::try_from(style)
                .ok()
                .and_then(|index| TINTS.get(index).copied())
                .unwrap_or(TINTS[REGULAR_STYLE as usize]);
            tint = [grey, grey, grey, opacity];
        }
    }
    paint(this, tint);
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let this = view_init(this, frame);
    content_view(this, 0);
    this
}

extern "C" fn init_with_effect(this: Id, _: Sel, effect: Id) -> Id {
    let this = call_rect(this, "initWithFrame:", Rect::default());
    set_effect(this, 0, effect);
    this
}
