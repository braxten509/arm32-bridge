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
use super::state::view_state;
use super::view::view_init_with_frame;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::{animation, drawing};
use crate::apple::screens::controls::{self, Insets};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIImageRenderingMode` numbers.
const AUTOMATIC: i64 = 0;
const TEMPLATE: i64 = 2;
const IMAGE_VIEW_INSTANCE_SIZE: usize = 16;
const DEFAULT_FRAME_RATE: f64 = 30.0;
/// Key and key path of an image view's frame-by-frame animation on its layer.
const IMAGE_ANIMATION: &str = "contents";
const RESOLVED_IMAGE: &str = "resolvedImage";
const RESOLVED_HIGHLIGHTED: &str = "resolvedHighlightedImage";
const RESOLVED_ANIMATION: &str = "resolvedAnimationImages";
const RESOLVED_HIGHLIGHTED_ANIMATION: &str = "resolvedHighlightedAnimationImages";
const RESOLVED_SCALE: &str = "resolvedSymbolScale";
const RESOLVED_IMAGE_CATEGORY: &str = "resolvedImageCategory";
const RESOLVED_HIGHLIGHTED_CATEGORY: &str = "resolvedHighlightedCategory";
const RESOLVED_ANIMATION_CATEGORY: &str = "resolvedAnimationCategory";
const RESOLVED_HIGHLIGHTED_ANIMATION_CATEGORY: &str = "resolvedHighlightedAnimationCategory";
const INSTALLED_ANIMATION: &str = "installedAnimationImages";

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

/// Whether only the picture's shape counts: it says so, or an untinted symbol or system button's picture leaves it open.
fn drawn_in_tint(view: Id, image: Id) -> bool {
    match image_info(image).map(|info| info.rendering_mode) {
        Some(TEMPLATE) => true,
        Some(AUTOMATIC) => {
            controls::is_system_button_picture(view)
                || (controls::is_symbol_image(image) && property_get(image, "symbolTintColor").unwrap_or(0) == 0)
        }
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

/// Returns `view`'s primary image resolved under its `preferredSymbolConfiguration` (cached, no per-frame allocation).
pub fn image_view_resolved_image(view: Id) -> Id {
    let image = property_get(view, "image").unwrap_or(0) as Id;
    cached_resolved(view, image, RESOLVED_IMAGE, RESOLVED_IMAGE_CATEGORY)
}

/// Returns `view`'s highlighted image resolved under its `preferredSymbolConfiguration` (cached, no per-frame allocation).
pub fn image_view_resolved_highlighted_image(view: Id) -> Id {
    let highlighted = property_get(view, "highlightedImage").unwrap_or(0) as Id;
    cached_resolved(view, highlighted, RESOLVED_HIGHLIGHTED, RESOLVED_HIGHLIGHTED_CATEGORY)
}

/// Returns the highlighted image while `view` is highlighted and has one, else its main image,
/// resolved under `view`'s `preferredSymbolConfiguration`.
pub fn image_view_shown(view: Id) -> Id {
    let highlighted = property_get(view, "highlightedImage").unwrap_or(0) as Id;
    if highlighted != 0 && image_view_highlighted(view, 0) {
        return image_view_resolved_highlighted_image(view);
    }
    image_view_resolved_image(view)
}

/// Returns the `UIImage` frame shown by `view`'s running animation at media time `now`, if any.
pub fn image_view_animating_at(view: Id, now: f64) -> Option<Id> {
    let layer = view_state(view).layer;
    let shown = animation::presented_contents_at(layer, now)?;
    let installed = property_get(view, INSTALLED_ANIMATION).unwrap_or(0) as Id;
    let pictures = if installed != 0 {
        collections::array_items(installed)
    } else {
        image_view_resolved_animation_list(view)
    };
    pictures
        .into_iter()
        .find(|&picture| drawing::image_cg(picture) == shown)
}

/// Defines `UIImageView` and attaches image, highlight, draw-mode, symbol configuration, and animation methods.
pub(super) fn register() {
    let image_view = define_class("UIImageView", "UIView", IMAGE_VIEW_INSTANCE_SIZE);
    methods(
        image_view,
        &[
            ("initWithImage:", image_view_init_with_image as usize),
            ("isUserInteractionEnabled", image_view_user_interaction as usize),
            ("image", image_view_image as usize),
            ("setImage:", image_view_set_image as usize),
            ("highlightedImage", image_view_highlighted_image as usize),
            ("setHighlightedImage:", image_view_set_highlighted_image as usize),
            ("isHighlighted", image_view_highlighted as usize),
            ("setHighlighted:", image_view_set_highlighted as usize),
            ("preferredSymbolConfiguration", image_view_preferred_symbol as usize),
            (
                "setPreferredSymbolConfiguration:",
                image_view_set_preferred_symbol as usize,
            ),
            ("alignmentRectInsets", image_view_alignment_insets as usize),
            (
                "traitCollectionDidChange:",
                image_view_trait_collection_did_change as usize,
            ),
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
define_property!(
    image_view_highlighted_image,
    store_highlighted_image,
    "highlightedImage",
    id,
    0
);
define_property!(
    image_view_preferred_symbol,
    store_preferred_symbol,
    "preferredSymbolConfiguration",
    id,
    0
);

/// `-setImage:`: a picture of another size changes the view's own size.
extern "C" fn image_view_set_image(this: Id, selector: Sel, image: Id) {
    store_image(this, selector, image);
    property_set_object(this, RESOLVED_IMAGE, 0);
    property_set_object(this, RESOLVED_IMAGE_CATEGORY, 0);
    controls::own_size_changed(this);
}

extern "C" fn image_view_set_highlighted_image(this: Id, selector: Sel, image: Id) {
    store_highlighted_image(this, selector, image);
    property_set_object(this, RESOLVED_HIGHLIGHTED, 0);
    property_set_object(this, RESOLVED_HIGHLIGHTED_CATEGORY, 0);
    controls::own_size_changed(this);
}

define_property!(image_view_highlighted, store_highlighted, "highlighted", bool, false);

extern "C" fn image_view_set_highlighted(this: Id, selector: Sel, value: u8) {
    let changed = image_view_highlighted(this, 0) != (value != 0);
    store_highlighted(this, selector, value);
    if changed {
        controls::own_size_changed(this);
    }
}

extern "C" fn image_view_set_preferred_symbol(this: Id, selector: Sel, configuration: Id) {
    store_preferred_symbol(this, selector, configuration);
    clear_resolved_cache(this);
    refresh_running_animation(this);
    controls::own_size_changed(this);
}

extern "C" fn image_view_alignment_insets(this: Id, _selector: Sel) -> Insets {
    let shown = image_view_shown(this);
    let [top, left, bottom, right] = image_info(shown).map_or([0.0; 4], |info| info.aligned);
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn image_view_trait_collection_did_change(this: Id, _selector: Sel, _previous: Id) {
    clear_resolved_cache(this);
    refresh_running_animation(this);
    controls::own_size_changed(this);
}

fn clear_resolved_cache(view: Id) {
    for key in [
        RESOLVED_IMAGE,
        RESOLVED_HIGHLIGHTED,
        RESOLVED_ANIMATION,
        RESOLVED_HIGHLIGHTED_ANIMATION,
        RESOLVED_IMAGE_CATEGORY,
        RESOLVED_HIGHLIGHTED_CATEGORY,
        RESOLVED_ANIMATION_CATEGORY,
        RESOLVED_HIGHLIGHTED_ANIMATION_CATEGORY,
    ] {
        property_set_object(view, key, 0);
    }
}

fn same_category(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && string::get(first) == string::get(second))
}

/// Invalidates all resolved caches if the display scale changed, and only `cache_key` if its category changed.
fn sync_cache_entry(view: Id, cache_key: &'static str, category_key: &'static str, traits: Id) {
    let scale_bits = super::screen_points().2.to_bits();
    if property_get(view, RESOLVED_SCALE) != Some(scale_bits) {
        clear_resolved_cache(view);
        property_set(view, RESOLVED_SCALE, scale_bits);
    }
    let category = if traits != 0 {
        runtime::send(traits, "preferredContentSizeCategory", &[])
    } else {
        0
    };
    let saved_category = property_get(view, category_key).unwrap_or(0) as Id;
    if !same_category(category, saved_category) {
        property_set_object(view, cache_key, 0);
        property_set_object(view, category_key, category);
    }
}

/// Resolves `source` under `view`'s `preferredSymbolConfiguration` and `traitCollection`, caching under `cache_key`.
fn cached_resolved(view: Id, source: Id, cache_key: &'static str, category_key: &'static str) -> Id {
    if source == 0 {
        return 0;
    }
    let preferred = property_get(view, "preferredSymbolConfiguration").unwrap_or(0) as Id;
    let uses_text_style = controls::symbol_uses_text_style(source, preferred);
    if (preferred == 0 && !uses_text_style) || !controls::is_symbol_image(source) {
        return source;
    }
    let traits = if uses_text_style {
        runtime::send(view, "traitCollection", &[])
    } else {
        0
    };
    sync_cache_entry(view, cache_key, category_key, traits);
    if let Some(cached) = property_get(view, cache_key).filter(|&cached| cached != 0) {
        return cached as Id;
    }
    let resolved = controls::resolve_symbol_image_for_traits(source, preferred, traits);
    property_set_object(view, cache_key, resolved);
    resolved
}
// UIKit's private -setDrawMode: (a button's parts: 1 dimmed when disabled,
// 2 darker when pressed); drawn as `image_view_drawn`.
define_property!(image_view_draw_mode, image_view_set_draw_mode, "drawMode", i32, 0);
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

/// Returns the active list of `UIImage` frames for `view`'s animation, resolved under `preferredSymbolConfiguration`.
fn image_view_resolved_animation_list(view: Id) -> Vec<Id> {
    let highlighted = image_view_highlighted_animation_images(view, 0);
    let use_highlighted = image_view_highlighted(view, 0) && highlighted != 0;
    let list = if use_highlighted {
        highlighted
    } else {
        image_view_animation_images(view, 0)
    };
    if list == 0 {
        return Vec::new();
    }
    let preferred = property_get(view, "preferredSymbolConfiguration").unwrap_or(0) as Id;
    let items = collections::array_items(list);
    let uses_text_style = items
        .iter()
        .any(|&picture| controls::symbol_uses_text_style(picture, preferred));
    if preferred == 0 && !uses_text_style {
        return items;
    }
    let traits = if uses_text_style {
        runtime::send(view, "traitCollection", &[])
    } else {
        0
    };
    let (cache_key, category_key) = if use_highlighted {
        (RESOLVED_HIGHLIGHTED_ANIMATION, RESOLVED_HIGHLIGHTED_ANIMATION_CATEGORY)
    } else {
        (RESOLVED_ANIMATION, RESOLVED_ANIMATION_CATEGORY)
    };
    sync_cache_entry(view, cache_key, category_key, traits);
    if let Some(cached) = property_get(view, cache_key).filter(|&cached| cached != 0) {
        return collections::array_items(cached as Id);
    }
    let resolved: Vec<Id> = items
        .into_iter()
        .map(|picture| controls::resolve_symbol_image_for_traits(picture, preferred, traits))
        .collect();
    let kept = collections::array_from(&resolved);
    property_set_object(view, cache_key, kept);
    counted::release(kept);
    resolved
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
    property_set_object(this, RESOLVED_ANIMATION, 0);
    property_set_object(this, RESOLVED_ANIMATION_CATEGORY, 0);
}

extern "C" fn image_view_set_highlighted_animation_images(this: Id, selector: Sel, list: Id) {
    keep_copy(this, selector, list, image_view_set_highlighted_animation_images_kept);
    property_set_object(this, RESOLVED_HIGHLIGHTED_ANIMATION, 0);
    property_set_object(this, RESOLVED_HIGHLIGHTED_ANIMATION_CATEGORY, 0);
}

/// Replaces the installed frame list and keyframe animation together when a running animation's resolved frames change.
fn refresh_running_animation(view: Id) {
    if !image_view_is_animating(view, 0) {
        return;
    }
    let installed = property_get(view, INSTALLED_ANIMATION).unwrap_or(0) as Id;
    let current = if installed == 0 {
        Vec::new()
    } else {
        collections::array_items(installed)
    };
    let pictures = image_view_resolved_animation_list(view);
    if pictures == current {
        return;
    }
    if pictures.is_empty() {
        image_view_stop_animating(view, 0);
    } else {
        install_animation(view, &pictures);
    }
}

/// Installs `pictures` as the active frame map and discrete `CAKeyframeAnimation` on `view`'s layer.
fn install_animation(view: Id, pictures: &[Id]) {
    let kept = collections::array_from(pictures);
    property_set_object(view, INSTALLED_ANIMATION, kept);
    counted::release(kept);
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
    set("keyPath", string::hand_out(IMAGE_ANIMATION));
    set("values", collections::array_from(&values));
    set("calculationMode", string::hand_out("discrete"));
    let repeats = image_view_animation_repeat_count(view, 0);
    set(
        "repeatCount",
        collections::number_float(if repeats > 0 {
            repeats as f64
        } else {
            f32::INFINITY as f64
        }),
    );
    let duration = image_view_animation_duration(view, 0);
    set(
        "duration",
        collections::number_float(if duration != 0.0 {
            duration
        } else {
            pictures.len() as f64 / DEFAULT_FRAME_RATE
        }),
    );
    set("removedOnCompletion", collections::number_bool(repeats > 0));
    let layer = runtime::send(view, "layer", &[]);
    runtime::send(layer, "addAnimation:forKey:", &[handle, string::make(IMAGE_ANIMATION)]);
}

/// Starts a discrete `CAKeyframeAnimation` over the image view's `CGImage` frames.
extern "C" fn image_view_start_animating(this: Id, _selector: Sel) {
    let pictures = image_view_resolved_animation_list(this);
    if pictures.is_empty() || image_view_is_animating(this, 0) {
        return;
    }
    install_animation(this, &pictures);
}

extern "C" fn image_view_stop_animating(this: Id, _selector: Sel) {
    if image_view_is_animating(this, 0) {
        runtime::send(
            runtime::send(this, "layer", &[]),
            "removeAnimationForKey:",
            &[string::make(IMAGE_ANIMATION)],
        );
    }
    property_set_object(this, INSTALLED_ANIMATION, 0);
}

extern "C" fn image_view_is_animating(this: Id, _selector: Sel) -> bool {
    runtime::send(
        runtime::send(this, "layer", &[]),
        "animationForKey:",
        &[string::make(IMAGE_ANIMATION)],
    ) != 0
}
