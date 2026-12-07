//! Additional iOS 6.1 selectors for `UIView`, `UIWindow`, `UIImage`, `UIImageView`, `UIButton`, and `UILabel`.
//!
//! Used by `super::register` during UIKit control setup to close remaining selector gaps without
//! overriding any existing method implementation (`add_missing_methods`).
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::geometry`,
//! `screens::views`, `shared::{counted, object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: intrinsic-size and layout-priority constants, `register`, shared
//! `add_missing_methods` helper, generated properties, and per-class handlers.

use super::helpers::{frame_of, get_flag, get_float, get_id, insets_property, set_float, text_of, Insets};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views::{image_info, view_state_mut};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NO_INTRINSIC_METRIC: f64 = -1.0;
const DEFAULT_HUGGING_PRIORITY: f32 = 250.0;
const DEFAULT_COMPRESSION_PRIORITY: f32 = 750.0;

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
    property_set_object(this, "restorationIdentifier", stored);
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
            ("alignmentRectForFrame:", identity_rect as usize),
            ("frameForAlignmentRect:", identity_rect as usize),
            ("alignmentRectInsets", zero_insets as usize),
            ("intrinsicContentSize", view_intrinsic_size as usize),
            ("invalidateIntrinsicContentSize", stubs::return_nothing as usize),
            ("viewForBaselineLayout", return_self as usize),
            ("systemLayoutSizeFittingSize:", view_fitting_size as usize),
            (
                "translatesAutoresizingMaskIntoConstraints",
                view_translates_mask as usize,
            ),
            (
                "setTranslatesAutoresizingMaskIntoConstraints:",
                view_set_translates_mask as usize,
            ),
            ("constraints", view_constraints as usize),
            ("addConstraint:", view_add_constraint as usize),
            ("addConstraints:", view_add_constraints as usize),
            ("removeConstraint:", view_remove_constraint as usize),
            ("removeConstraints:", view_remove_constraints as usize),
            ("needsUpdateConstraints", view_needs_constraints as usize),
            ("setNeedsUpdateConstraints", view_set_needs_constraints as usize),
            ("updateConstraints", view_update_constraints as usize),
            ("updateConstraintsIfNeeded", view_update_constraints_if_needed as usize),
            ("constraintsAffectingLayoutForAxis:", empty_array_for_integer as usize),
            ("hasAmbiguousLayout", stubs::return_false as usize),
            ("exerciseAmbiguityInLayout", stubs::return_nothing as usize),
            ("contentHuggingPriorityForAxis:", view_hugging_priority as usize),
            ("setContentHuggingPriority:forAxis:", view_set_hugging_priority as usize),
            (
                "contentCompressionResistancePriorityForAxis:",
                view_compression_priority as usize,
            ),
            (
                "setContentCompressionResistancePriority:forAxis:",
                view_set_compression_priority as usize,
            ),
            ("gestureRecognizerShouldBegin:", return_true_for_object as usize),
            ("viewPrintFormatter", stubs::return_nil as usize),
            ("drawRect:forViewPrintFormatter:", ignore_rect_object as usize),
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
            ("imageWithCIImage:", image_nil_one as usize),
            ("imageWithCIImage:scale:orientation:", image_nil_core_image as usize),
        ],
    );
    add_missing_methods(
        image,
        &[
            ("CIImage", stubs::return_nil as usize),
            ("alignmentRectInsets", image_alignment_insets as usize),
            ("imageWithAlignmentRectInsets:", image_with_alignment_insets as usize),
            ("images", image_images as usize),
            ("duration", image_duration as usize),
            ("resizingMode", image_resizing_mode as usize),
            ("drawAsPatternInRect:", image_draw_pattern as usize),
            ("initWithCIImage:", image_init_nil_one as usize),
            ("initWithCIImage:scale:orientation:", image_init_nil_core_image as usize),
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
            ("tintColor", button_tint as usize),
            ("setTintColor:", button_set_tint as usize),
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

define_property!(
    view_translates_mask,
    view_set_translates_mask,
    "translatesMask",
    bool,
    true
);
define_property!(view_clears_context, view_set_clears_unused, "clearsContext", bool, true);
insets_property!(
    image_alignment_insets,
    image_set_alignment_insets,
    "alignmentRectInsets"
);
define_property!(image_images, image_set_images_unused, "animatedImages", id, 0);
define_property!(image_duration, image_set_duration_unused, "animatedDuration", f64, 0.0);
define_property!(
    image_view_highlighted_image,
    image_view_set_highlighted_image,
    "highlightedImage",
    id,
    0
);
define_property!(button_tint, button_set_tint, "tintColor", id, 0);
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

extern "C" fn identity_rect(_this: Id, _: Sel, rect: Rect) -> Rect {
    rect
}

extern "C" fn zero_insets(_this: Id, _: Sel) -> Insets {
    Insets::default()
}

extern "C" fn view_intrinsic_size(_this: Id, _: Sel) -> Size {
    Size {
        width: NO_INTRINSIC_METRIC,
        height: NO_INTRINSIC_METRIC,
    }
}

extern "C" fn return_self(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn view_fitting_size(this: Id, _: Sel, target: Size) -> Size {
    let selector = runtime::sel("sizeThatFits:");
    if let Some(imp) = runtime::imp_for(this, selector) {
        let function: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(imp) };
        return function(this, selector, target);
    }
    frame_of(this).size
}

extern "C" fn view_constraints(this: Id, _: Sel) -> Id {
    collections::array_from(&collections::array_items(get_id(this, "constraints")))
}

extern "C" fn view_add_constraint(this: Id, _: Sel, constraint: Id) {
    if constraint == 0 {
        return;
    }
    let mut items = collections::array_items(get_id(this, "constraints"));
    if !items.contains(&constraint) {
        items.push(constraint);
        property_set_object(this, "constraints", collections::array_from(&items));
    }
}

extern "C" fn view_add_constraints(this: Id, _: Sel, list: Id) {
    for item in collections::array_items(list) {
        view_add_constraint(this, 0, item);
    }
}

extern "C" fn view_remove_constraint(this: Id, _: Sel, constraint: Id) {
    let mut items = collections::array_items(get_id(this, "constraints"));
    items.retain(|&existing| existing != constraint);
    property_set_object(this, "constraints", collections::array_from(&items));
}

extern "C" fn view_remove_constraints(this: Id, _: Sel, list: Id) {
    let removed = collections::array_items(list);
    let mut items = collections::array_items(get_id(this, "constraints"));
    items.retain(|existing| !removed.contains(existing));
    property_set_object(this, "constraints", collections::array_from(&items));
}

extern "C" fn view_needs_constraints(this: Id, _: Sel) -> bool {
    get_flag(this, "needsUpdateConstraints", false)
}

extern "C" fn view_set_needs_constraints(this: Id, _: Sel) {
    property_set(this, "needsUpdateConstraints", 1);
}

extern "C" fn view_update_constraints(this: Id, _: Sel) {
    property_set(this, "needsUpdateConstraints", 0);
}

extern "C" fn view_update_constraints_if_needed(this: Id, _: Sel) {
    if view_needs_constraints(this, 0) {
        runtime::send(this, "updateConstraints", &[]);
    }
}

fn axis_key(hugging: bool, axis: isize) -> &'static str {
    match (hugging, axis) {
        (true, 0) => "huggingPriority.h",
        (true, _) => "huggingPriority.v",
        (false, 0) => "compressionPriority.h",
        (false, _) => "compressionPriority.v",
    }
}

extern "C" fn view_hugging_priority(this: Id, _: Sel, axis: isize) -> f32 {
    get_float(this, axis_key(true, axis), DEFAULT_HUGGING_PRIORITY as f64) as f32
}

extern "C" fn view_set_hugging_priority(this: Id, _: Sel, priority: f32, axis: isize) {
    set_float(this, axis_key(true, axis), priority as f64);
}

extern "C" fn view_compression_priority(this: Id, _: Sel, axis: isize) -> f32 {
    get_float(this, axis_key(false, axis), DEFAULT_COMPRESSION_PRIORITY as f64) as f32
}

extern "C" fn view_set_compression_priority(this: Id, _: Sel, priority: f32, axis: isize) {
    set_float(this, axis_key(false, axis), priority as f64);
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
    property_set_object(first, "animatedImages", collections::array_from(&items));
    set_float(first, "animatedDuration", duration);
    first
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

extern "C" fn image_with_alignment_insets(this: Id, _: Sel, insets: Insets) -> Id {
    image_set_alignment_insets(this, 0, insets);
    this
}

extern "C" fn image_resizing_mode(this: Id, _: Sel) -> isize {
    isize::from(image_info(this).is_some_and(|info| !info.tile))
}

extern "C" fn image_draw_pattern(this: Id, _: Sel, rect: Rect) {
    let selector = runtime::sel("drawInRect:");
    if let Some(imp) = runtime::imp_for(this, selector) {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(imp) };
        function(this, selector, rect);
    }
}

extern "C" fn image_nil_one(_: Class, _: Sel, _value: Id) -> Id {
    0
}

extern "C" fn image_nil_core_image(_: Class, _: Sel, _value: Id, _scale: f64, _orientation: isize) -> Id {
    0
}

extern "C" fn image_init_nil_one(this: Id, _: Sel, _value: Id) -> Id {
    counted::release(this);
    0
}

extern "C" fn image_init_nil_core_image(this: Id, _: Sel, _value: Id, _scale: f64, _orientation: isize) -> Id {
    counted::release(this);
    0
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

extern "C" fn empty_array_for_integer(_this: Id, _: Sel, _axis: isize) -> Id {
    collections::array_from(&[])
}

extern "C" fn return_true_for_object(_this: Id, _: Sel, _object: Id) -> bool {
    true
}

extern "C" fn ignore_rect_object(_this: Id, _: Sel, _rect: Rect, _object: Id) {}
