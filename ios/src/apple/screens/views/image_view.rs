//! `UIImageView` properties, highlight/draw-mode image selection, and keyframe animations.
//!
//! Used by `views::mod` (re-exporting `image_view_drawn`, `image_view_shown`,
//! `image_view_animating_at`) and `graphics::pictures` (snapshotting image views).
//!
//! Uses `super::{image, view}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::{animation, drawing, geometry}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, public picture-selection helpers (`image_view_drawn`,
//! `image_view_shown`, `image_view_animating_at`), `register`, properties, and animation methods.

use super::image::{image_info, image_size};
use super::view::{view_init_with_frame, view_state};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::{animation, drawing};
use crate::apple::screens::controls;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIImageRenderingMode` numbers.
const AUTOMATIC: i64 = 0;
const TEMPLATE: i64 = 2;
const IMAGE_VIEW_INSTANCE_SIZE: usize = 16;
const DEFAULT_FRAME_RATE: f64 = 30.0;
/// Key and key path of an image view's frame-by-frame animation on its layer.
const IMAGE_ANIMATION: &str = "contents";

/// Returns the `UIImage` drawn for `image`: a template in the view's tint color, and darkened when
/// the image view has a non-zero draw mode.
pub fn image_view_drawn(view: Id, image: Id) -> Id {
    let image = match drawn_in_tint(view, image) {
        true => tinted(view, image),
        false => image,
    };
    if image == 0 || image_view_draw_mode(view, 0) == 0 {
        return image;
    }
    match drawing::darker_image(image) {
        0 => image,
        darker => darker,
    }
}

/// Whether only the picture's shape counts: it says so, or a system button's picture leaves it open.
fn drawn_in_tint(view: Id, image: Id) -> bool {
    match image_info(image).map(|info| info.rendering_mode) {
        Some(TEMPLATE) => true,
        Some(AUTOMATIC) => controls::is_system_button_picture(view),
        _ => false,
    }
}

fn tinted(view: Id, image: Id) -> Id {
    let Some(color) = drawing::color_rgba(controls::tint_of(view)) else {
        return image;
    };
    match drawing::tinted_image(image, color) {
        0 => image,
        tinted => tinted,
    }
}

/// Returns the highlighted image while `view` is highlighted and has one, else its main image.
pub fn image_view_shown(view: Id) -> Id {
    let highlighted = property_get(view, "highlightedImage").unwrap_or(0) as Id;
    if highlighted != 0 && image_view_highlighted(view, 0) {
        return highlighted;
    }
    property_get(view, "image").unwrap_or(0) as Id
}

/// Returns the `UIImage` frame shown by `view`'s running animation at media time `now`, if any.
pub fn image_view_animating_at(view: Id, now: f64) -> Option<Id> {
    let layer = view_state(view).layer;
    let shown = animation::presented_contents_at(layer, now)?;
    image_view_animation_list(view)
        .into_iter()
        .find(|&picture| drawing::image_cg(picture) == shown)
}

/// Defines `UIImageView` and attaches image, highlight, draw-mode, and animation methods.
pub(super) fn register() {
    let image_view = define_class("UIImageView", "UIView", IMAGE_VIEW_INSTANCE_SIZE);
    methods(
        image_view,
        &[
            ("initWithImage:", image_view_init_with_image as usize),
            ("isUserInteractionEnabled", image_view_user_interaction as usize),
            ("image", image_view_image as usize),
            ("setImage:", image_view_set_image as usize),
            ("isHighlighted", image_view_highlighted as usize),
            ("setHighlighted:", image_view_set_highlighted as usize),
            ("drawMode", image_view_draw_mode as usize),
            ("setDrawMode:", image_view_set_draw_mode as usize),
            ("animationImages", image_view_animation_images as usize),
            ("setAnimationImages:", image_view_set_animation_images as usize),
            (
                "highlightedAnimationImages",
                image_view_highlighted_animation_images as usize,
            ),
            (
                "setHighlightedAnimationImages:",
                image_view_set_highlighted_animation_images as usize,
            ),
            ("animationDuration", image_view_animation_duration as usize),
            ("setAnimationDuration:", image_view_set_animation_duration as usize),
            ("animationRepeatCount", image_view_animation_repeat_count as usize),
            (
                "setAnimationRepeatCount:",
                image_view_set_animation_repeat_count as usize,
            ),
            ("startAnimating", image_view_start_animating as usize),
            ("stopAnimating", image_view_stop_animating as usize),
            ("isAnimating", image_view_is_animating as usize),
        ],
    );
}

define_property!(image_view_image, store_image, "image", id, 0);

/// `-setImage:`: a picture of another size changes the view's own size.
extern "C" fn image_view_set_image(this: Id, selector: Sel, image: Id) {
    store_image(this, selector, image);
    controls::own_size_changed(this);
}

define_property!(
    image_view_highlighted,
    image_view_set_highlighted,
    "highlighted",
    bool,
    false
);
// UIKit's private -setDrawMode: (a button's parts: 1 dimmed when disabled,
// 2 darker when pressed); drawn as `image_view_drawn`.
define_property!(image_view_draw_mode, image_view_set_draw_mode, "drawMode", isize, 0);
define_property!(
    image_view_animation_images,
    image_view_set_animation_images_kept,
    "animationImages",
    id,
    0
);
define_property!(
    image_view_highlighted_animation_images,
    image_view_set_highlighted_animation_images_kept,
    "highlightedAnimationImages",
    id,
    0
);
define_property!(
    image_view_animation_duration,
    image_view_set_animation_duration,
    "animationDuration",
    f64,
    0.0
);
define_property!(
    image_view_animation_repeat_count,
    image_view_set_animation_repeat_count,
    "animationRepeatCount",
    isize,
    0
);

/// Stores a retained copy of `list` (nil stays nil) so later caller mutations do not affect it.
fn keep_copy(this: Id, selector: Sel, list: Id, keep: extern "C" fn(Id, Sel, Id)) {
    let copy = if list == 0 { 0 } else { runtime::send(list, "copy", &[]) };
    keep(this, selector, copy);
    counted::release(copy);
}

/// Returns the active list of `UIImage` frames for `view`'s animation.
fn image_view_animation_list(view: Id) -> Vec<Id> {
    let highlighted = image_view_highlighted_animation_images(view, 0);
    let list = if image_view_highlighted(view, 0) && highlighted != 0 {
        highlighted
    } else {
        image_view_animation_images(view, 0)
    };
    if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    }
}

extern "C" fn image_view_user_interaction(this: Id, _selector: Sel) -> bool {
    property_get(this, "userInteraction").is_some_and(|value| value != 0)
}

extern "C" fn image_view_init_with_image(this: Id, _selector: Sel, image: Id) -> Id {
    let size = if image != 0 {
        image_size(image, 0)
    } else {
        Size::default()
    };
    view_init_with_frame(
        this,
        0,
        Rect {
            origin: Point::default(),
            size,
        },
    );
    property_set_object(this, "image", image);
    this
}

extern "C" fn image_view_set_animation_images(this: Id, selector: Sel, list: Id) {
    keep_copy(this, selector, list, image_view_set_animation_images_kept);
}

extern "C" fn image_view_set_highlighted_animation_images(this: Id, selector: Sel, list: Id) {
    keep_copy(this, selector, list, image_view_set_highlighted_animation_images_kept);
}

/// Starts a discrete `CAKeyframeAnimation` over the image view's `CGImage` frames.
extern "C" fn image_view_start_animating(this: Id, _selector: Sel) {
    let pictures = image_view_animation_list(this);
    if pictures.is_empty() || image_view_is_animating(this, 0) {
        return;
    }
    let values: Vec<Id> = pictures
        .iter()
        .map(|&picture| drawing::image_cg(picture))
        .filter(|&cg_image| cg_image != 0)
        .collect();
    let handle = runtime::send(
        runtime::send(runtime::class_named("CAKeyframeAnimation"), "alloc", &[]),
        "init",
        &[],
    );
    let set = |key: &str, value: Id| runtime::send(handle, "setValue:forKey:", &[value, string::make(key)]);
    set("keyPath", string::make(IMAGE_ANIMATION));
    set("values", collections::array_from(&values));
    set("calculationMode", string::make("discrete"));
    let repeats = image_view_animation_repeat_count(this, 0);
    set(
        "repeatCount",
        collections::number_float(if repeats > 0 {
            repeats as f64
        } else {
            f32::INFINITY as f64
        }),
    );
    let duration = image_view_animation_duration(this, 0);
    set(
        "duration",
        collections::number_float(if duration != 0.0 {
            duration
        } else {
            pictures.len() as f64 / DEFAULT_FRAME_RATE
        }),
    );
    set("removedOnCompletion", collections::number_bool(repeats > 0));
    let layer = runtime::send(this, "layer", &[]);
    runtime::send(layer, "addAnimation:forKey:", &[handle, string::make(IMAGE_ANIMATION)]);
}

extern "C" fn image_view_stop_animating(this: Id, _selector: Sel) {
    if image_view_is_animating(this, 0) {
        runtime::send(
            runtime::send(this, "layer", &[]),
            "removeAnimationForKey:",
            &[string::make(IMAGE_ANIMATION)],
        );
    }
}

extern "C" fn image_view_is_animating(this: Id, _selector: Sel) -> bool {
    runtime::send(
        runtime::send(this, "layer", &[]),
        "animationForKey:",
        &[string::make(IMAGE_ANIMATION)],
    ) != 0
}
