//! Additional iOS 6.1 selectors for `UIView`, `UIWindow`, `UIImage`, `UIImageView`, `UIButton`, and `UILabel`.
//!
//! Used by `super::register` during UIKit control setup to close remaining selector gaps without
//! overriding any existing method implementation (`add_missing_methods`).
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::geometry`,
//! `screens::views`, `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, shared
//! `add_missing_methods` helper, generated properties, and per-class handlers.

use super::helpers::{frame_of, get_float, get_id, set_float, text_of, Insets};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views::{image_changed, image_info, view_state_mut};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_set_new, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Attaches remaining missing iOS 6.1 selectors onto view, window, image, button, and label classes.
pub(super) fn register() {
    register_view_extras();
    register_window_extras();
    register_image_extras();
    register_button_and_label_extras();
}

/// Attaches only selectors not already present on `class` or its superclasses.
pub(super) fn add_missing_methods(class: Class, list: &[(&str, usize)]) {
    if class == 0 {
        return;
    }
    let missing: Vec<(&str, usize)> = list
        .iter()
        .copied()
        .filter(|&(name, _)| {
            let selector = runtime::sel(name);
            runtime::lock().lookup(class, selector).is_none()
        })
        .collect();
    if !missing.is_empty() {
        methods(class, &missing);
    }
}

/// Shared `restorationIdentifier` getter for `UIView` and `UIViewController`.
pub(super) extern "C" fn restoration_identifier(this: Id, _: Sel) -> Id {
    get_id(this, "restorationIdentifier")
}

/// Shared `setRestorationIdentifier:` setter for `UIView` and `UIViewController`.
pub(super) extern "C" fn set_restoration_identifier(this: Id, _: Sel, value: Id) {
    let stored = if value == 0 { 0 } else { string::make(&text_of(value)) };
    property_set_new(this, "restorationIdentifier", stored);
}

fn add_missing_class_methods(class: Class, list: &[(&str, usize)]) {
    if class == 0 {
        return;
    }
    let missing: Vec<(&str, usize)> = list
        .iter()
        .copied()
        .filter(|&(name, _)| !runtime::responds(class, name))
        .collect();
    if !missing.is_empty() {
        class_methods(class, &missing);
    }
}

fn register_view_extras() {
    let view = runtime::class_named("UIView");
    add_missing_class_methods(view, &[("requiresConstraintBasedLayout", stubs::return_false as usize)]);
    add_missing_methods(
        view,
        &[
            (
                "exchangeSubviewAtIndex:withSubviewAtIndex:",
                view_exchange_subviews as usize,
            ),
            ("clearsContextBeforeDrawing", view_clears_context as usize),
            ("contentStretch", view_content_stretch as usize),
            ("setContentStretch:", view_set_content_stretch as usize),
            ("restorationIdentifier", restoration_identifier as usize),
            ("setRestorationIdentifier:", set_restoration_identifier as usize),
            ("encodeRestorableStateWithCoder:", stubs::ignore_object as usize),
            ("decodeRestorableStateWithCoder:", stubs::ignore_object as usize),
            ("alignmentRectForFrame:", alignment_rect_for_frame as usize),
            ("frameForAlignmentRect:", frame_for_alignment_rect as usize),
            ("alignmentRectInsets", zero_insets as usize),
            ("viewForBaselineLayout", return_self as usize),
            ("hasAmbiguousLayout", stubs::return_false as usize),
            ("exerciseAmbiguityInLayout", stubs::return_nothing as usize),
            ("gestureRecognizerShouldBegin:", return_true_for_object as usize),
        ],
    );
}

fn register_window_extras() {
    let window = runtime::class_named("UIWindow");
    add_missing_methods(
        window,
        &[
            ("becomeKeyWindow", stubs::return_nothing as usize),
            ("resignKeyWindow", stubs::return_nothing as usize),
            ("sendEvent:", stubs::ignore_object as usize),
            ("convertPoint:fromWindow:", window_convert_point_from as usize),
            ("convertPoint:toWindow:", window_convert_point_to as usize),
            ("convertRect:fromWindow:", window_convert_rect_from as usize),
            ("convertRect:toWindow:", window_convert_rect_to as usize),
        ],
    );
}

fn register_image_extras() {
    let image = runtime::class_named("UIImage");
    add_missing_class_methods(
        image,
        &[
            ("animatedImageNamed:duration:", image_animated_named as usize),
            ("animatedImageWithImages:duration:", image_animated_list as usize),
            (
                "animatedResizableImageNamed:capInsets:duration:",
                image_animated_resizable as usize,
            ),
            (
                "animatedResizableImageNamed:capInsets:resizingMode:duration:",
                image_animated_resizable_mode as usize,
            ),
        ],
    );
    add_missing_methods(
        image,
        &[
            ("images", image_images as usize),
            ("duration", image_duration as usize),
            ("resizingMode", image_resizing_mode as usize),
            ("drawAsPatternInRect:", image_draw_pattern as usize),
        ],
    );
    let _ = (image_set_images_unused, image_set_duration_unused);

    let image_view = runtime::class_named("UIImageView");
    add_missing_methods(
        image_view,
        &[
            ("highlightedImage", image_view_highlighted_image as usize),
            ("setHighlightedImage:", image_view_set_highlighted_image as usize),
            ("initWithImage:highlightedImage:", image_view_init_pair as usize),
        ],
    );
}

fn register_button_and_label_extras() {
    let button = runtime::class_named("UIButton");
    add_missing_methods(
        button,
        &[
            ("font", button_font as usize),
            ("setFont:", button_set_font as usize),
            ("lineBreakMode", button_line_break as usize),
            ("setLineBreakMode:", button_set_line_break as usize),
            ("titleShadowOffset", button_shadow_offset as usize),
            ("setTitleShadowOffset:", button_set_shadow_offset as usize),
        ],
    );

    let label = runtime::class_named("UILabel");
    add_missing_methods(
        label,
        &[
            ("preferredMaxLayoutWidth", label_max_width as usize),
            ("adjustsLetterSpacingToFitWidth", label_adjusts_spacing as usize),
            ("setAdjustsLetterSpacingToFitWidth:", label_set_adjusts_spacing as usize),
        ],
    );
    let _ = label_set_max_width_unused;
}

define_property!(view_clears_context, view_set_clears_unused, "clearsContext", bool, true);
define_property!(image_images, image_set_images_unused, "animatedImages", id, 0);
define_property!(image_duration, image_set_duration_unused, "animatedDuration", f64, 0.0);
define_property!(
    image_view_highlighted_image,
    image_view_set_highlighted_image,
    "highlightedImage",
    id,
    0
);
define_property!(
    label_max_width,
    label_set_max_width_unused,
    "preferredMaxLayoutWidth",
    f64,
    0.0
);
define_property!(
    label_adjusts_spacing,
    label_set_adjusts_spacing,
    "adjustsLetterSpacing",
    bool,
    false
);

extern "C" fn view_exchange_subviews(this: Id, _: Sel, first: isize, second: isize) {
    let _ = view_set_clears_unused;
    if first < 0 || second < 0 || first == second {
        return;
    }
    let list = &mut view_state_mut(this).subviews;
    let (left, right) = (first as usize, second as usize);
    if left < list.len() && right < list.len() {
        list.swap(left, right);
    }
}

extern "C" fn view_content_stretch(this: Id, _: Sel) -> Rect {
    Rect::new(
        get_float(this, "contentStretch.x", 0.0),
        get_float(this, "contentStretch.y", 0.0),
        get_float(this, "contentStretch.w", 1.0),
        get_float(this, "contentStretch.h", 1.0),
    )
}

extern "C" fn view_set_content_stretch(this: Id, _: Sel, rect: Rect) {
    set_float(this, "contentStretch.x", rect.origin.x);
    set_float(this, "contentStretch.y", rect.origin.y);
    set_float(this, "contentStretch.w", rect.size.width);
    set_float(this, "contentStretch.h", rect.size.height);
}

extern "C" fn alignment_rect_for_frame(this: Id, _: Sel, frame: Rect) -> Rect {
    let insets: Insets = ask(this, "alignmentRectInsets");
    Rect::new(
        frame.origin.x + insets.left,
        frame.origin.y + insets.top,
        frame.size.width - insets.left - insets.right,
        frame.size.height - insets.top - insets.bottom,
    )
}

extern "C" fn frame_for_alignment_rect(this: Id, _: Sel, rect: Rect) -> Rect {
    let insets: Insets = ask(this, "alignmentRectInsets");
    Rect::new(
        rect.origin.x - insets.left,
        rect.origin.y - insets.top,
        rect.size.width + insets.left + insets.right,
        rect.size.height + insets.top + insets.bottom,
    )
}

extern "C" fn zero_insets(_this: Id, _: Sel) -> Insets {
    Insets::default()
}

extern "C" fn return_self(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn window_convert_point_from(this: Id, _: Sel, point: Point, other: Id) -> Point {
    let source = if other != 0 {
        frame_of(other).origin
    } else {
        Point::default()
    };
    let target = frame_of(this).origin;
    Point {
        x: point.x + source.x - target.x,
        y: point.y + source.y - target.y,
    }
}

extern "C" fn window_convert_point_to(this: Id, _: Sel, point: Point, other: Id) -> Point {
    let source = frame_of(this).origin;
    let target = if other != 0 {
        frame_of(other).origin
    } else {
        Point::default()
    };
    Point {
        x: point.x + source.x - target.x,
        y: point.y + source.y - target.y,
    }
}

extern "C" fn window_convert_rect_from(this: Id, selector: Sel, rect: Rect, other: Id) -> Rect {
    Rect {
        origin: window_convert_point_from(this, selector, rect.origin, other),
        size: rect.size,
    }
}

extern "C" fn window_convert_rect_to(this: Id, selector: Sel, rect: Rect, other: Id) -> Rect {
    Rect {
        origin: window_convert_point_to(this, selector, rect.origin, other),
        size: rect.size,
    }
}

extern "C" fn image_animated_named(class: Class, _: Sel, name: Id, duration: f64) -> Id {
    let base = text_of(name);
    let mut frames = Vec::new();
    for index in 0..=1024 {
        let candidate = runtime::send(class, "imageNamed:", &[string::make(&format!("{base}{index}"))]);
        if candidate != 0 {
            frames.push(candidate);
        } else if index > 1 {
            break;
        }
    }
    if frames.is_empty() {
        return runtime::send(class, "imageNamed:", &[name]);
    }
    image_animated_list(class, 0, collections::array_from(&frames), duration)
}

extern "C" fn image_animated_list(_: Class, _: Sel, list: Id, duration: f64) -> Id {
    let items = collections::array_items(list);
    let Some(&first) = items.first() else {
        return 0;
    };
    // A picture of its own, as the first frame may be in use by itself.
    let made = image_changed(first, |_| {});
    property_set_object(made, "animatedImages", collections::array_autoreleased(&items));
    set_float(made, "animatedDuration", duration);
    made
}

extern "C" fn image_animated_resizable(class: Class, _: Sel, name: Id, _insets: Insets, duration: f64) -> Id {
    image_animated_named(class, 0, name, duration)
}

extern "C" fn image_animated_resizable_mode(
    class: Class,
    _: Sel,
    name: Id,
    _insets: Insets,
    _mode: isize,
    duration: f64,
) -> Id {
    image_animated_named(class, 0, name, duration)
}

extern "C" fn image_resizing_mode(this: Id, _: Sel) -> isize {
    isize::from(image_info(this).is_some_and(|info| info.caps.is_some() && !info.tile))
}

extern "C" fn image_draw_pattern(this: Id, _: Sel, rect: Rect) {
    let selector = runtime::sel("drawInRect:");
    if let Some(imp) = runtime::imp_for(this, selector) {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(imp) };
        function(this, selector, rect);
    }
}

extern "C" fn image_view_init_pair(this: Id, _: Sel, image: Id, highlighted: Id) -> Id {
    let view = runtime::send(this, "initWithImage:", &[image]);
    if view != 0 {
        property_set_object(view, "highlightedImage", highlighted);
    }
    view
}

extern "C" fn button_font(this: Id, _: Sel) -> Id {
    runtime::send(runtime::send(this, "titleLabel", &[]), "font", &[])
}

extern "C" fn button_set_font(this: Id, _: Sel, font: Id) {
    runtime::send(runtime::send(this, "titleLabel", &[]), "setFont:", &[font]);
}

extern "C" fn button_line_break(this: Id, _: Sel) -> isize {
    runtime::send(runtime::send(this, "titleLabel", &[]), "lineBreakMode", &[]) as isize
}

extern "C" fn button_set_line_break(this: Id, _: Sel, mode: isize) {
    runtime::send(
        runtime::send(this, "titleLabel", &[]),
        "setLineBreakMode:",
        &[mode as usize],
    );
}

extern "C" fn button_shadow_offset(this: Id, _: Sel) -> Size {
    let label = runtime::send(this, "titleLabel", &[]);
    let selector = runtime::sel("shadowOffset");
    if let Some(imp) = runtime::imp_for(label, selector) {
        let function: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(imp) };
        function(label, selector)
    } else {
        Size::default()
    }
}

extern "C" fn button_set_shadow_offset(this: Id, _: Sel, offset: Size) {
    let label = runtime::send(this, "titleLabel", &[]);
    let selector = runtime::sel("setShadowOffset:");
    if let Some(imp) = runtime::imp_for(label, selector) {
        let function: extern "C" fn(Id, Sel, Size) = unsafe { std::mem::transmute(imp) };
        function(label, selector, offset);
    }
}

extern "C" fn return_true_for_object(_this: Id, _: Sel, _object: Id) -> bool {
    true
}
