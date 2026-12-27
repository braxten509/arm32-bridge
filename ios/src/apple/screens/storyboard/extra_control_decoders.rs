//! `-initWithCoder:` decoders for modern UIKit controls and visual effect views.
//!
//! Used by `super::register` to decode storyboard and nib archives for `UIStackView`,
//! `UISwitch`, `UISegmentedControl`, `UIStepper`, `UIDatePicker`, `UIVisualEffectView`,
//! `UIBlurEffect`, and `UIVibrancyEffect`.
//!
//! Uses `super::coder`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::screens::views`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, stack and switch decoders, segmented control and stepper
//! decoders, date picker decoder, and visual effect view/effect decoders.

use super::coder::{
    bool_for, double_for, get_id, integer_for, object_for, own_send, own_send_double, super_init_with_coder,
};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{property_get, property_set, property_set_object, view_state};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `-initWithCoder:` decoders for stack views, switches, segments, steppers, pickers, and effects.
pub(super) fn register() {
    let segment = define_class("UISegment", "UIView", 8);
    methods(segment, &[("initWithCoder:", segment_init as usize)]);
    define_class("_UIVisualEffectContentView", "UIView", 8);
    for (class, decoder) in [
        ("UIStackView", stack_view_init_with_coder as usize),
        ("UISwitch", switch_init_with_coder as usize),
        ("UISegmentedControl", segmented_control_init_with_coder as usize),
        ("UIStepper", stepper_init_with_coder as usize),
        ("UIDatePicker", date_picker_init_with_coder as usize),
        ("UIVisualEffectView", visual_effect_view_init_with_coder as usize),
        ("UIBlurEffect", blur_effect_init_with_coder as usize),
        ("UIVibrancyEffect", vibrancy_effect_init_with_coder as usize),
    ] {
        let class_id = runtime::class_named(class);
        if class_id != 0 {
            methods(class_id, &[("initWithCoder:", decoder)]);
        }
    }
}

/// `-[UIStackView initWithCoder:]`: decodes axis, distribution, alignment, spacing, and arranged views.
extern "C" fn stack_view_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIStackView", coder);
    if this == 0 {
        return 0;
    }
    for (key, setter) in [
        ("UIStackViewAxis", "setAxis:"),
        ("UIStackViewDistribution", "setDistribution:"),
        ("UIStackViewAlignment", "setAlignment:"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    if let Some(spacing) = double_for(coder, "UIStackViewSpacing") {
        own_send_double(this, "setSpacing:", spacing);
    }
    for (key, setter) in [
        ("UIStackViewBaselineRelative", "setBaselineRelativeArrangement:"),
        (
            "UIStackViewLayoutMarginsRelative",
            "setLayoutMarginsRelativeArrangement:",
        ),
    ] {
        if let Some(flag) = bool_for(coder, key) {
            own_send(this, setter, &[usize::from(flag)]);
        }
    }
    if let Some(views) = object_for(coder, "UIStackViewArrangedSubviews") {
        for view in collections::array_items(views) {
            own_send(this, "addArrangedSubview:", &[view]);
        }
    }
    this
}

/// `-[UISwitch initWithCoder:]`: decodes on/off state and tint colors.
extern "C" fn switch_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UISwitch", coder);
    if this == 0 {
        return 0;
    }
    if let Some(on) = bool_for(coder, "UISwitchOn") {
        own_send(this, "setOn:", &[usize::from(on)]);
    }
    for (key, setter) in [
        ("UIOnTintColor", "setOnTintColor:"),
        ("UISwitchOnTintColor", "setOnTintColor:"),
        ("UIThumbTintColor", "setThumbTintColor:"),
        ("UISwitchThumbTintColor", "setThumbTintColor:"),
        ("UIOnImage", "setOnImage:"),
        ("UIOffImage", "setOffImage:"),
    ] {
        if let Some(color) = object_for(coder, key) {
            own_send(this, setter, &[color]);
        }
    }
    if let Some(enabled) = bool_for(coder, "UISwitchEnabled") {
        own_send(this, "setEnabled:", &[usize::from(enabled)]);
    }
    this
}

extern "C" fn segment_init(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UISegment", coder);
    let info = object_for(coder, "UISegmentInfo")
        .or_else(|| object_for(coder, "UISegmentTitle"))
        .or_else(|| object_for(coder, "UISegmentImage"))
        .unwrap_or(0);
    property_set_object(this, "segmentInfo", info);
    if let Some(width) = double_for(coder, "UISegmentWidth") {
        property_set(this, "segmentWidth", width.to_bits());
    }
    if let Some(enabled) = bool_for(coder, "UISegmentEnabled") {
        property_set(this, "segmentEnabled", u64::from(enabled));
    }
    this
}

/// `-[UISegmentedControl initWithCoder:]`: decodes archived segments, momentary mode, and selection.
extern "C" fn segmented_control_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UISegmentedControl", coder);
    if this == 0 {
        return 0;
    }
    let items = object_for(coder, "UISegmentInfos").or_else(|| object_for(coder, "UISegments"));
    if let Some(array) = items {
        let segment = runtime::class_named("UISegment");
        for (index, item) in collections::array_items(array)
            .into_iter()
            .filter(|&item| item != 0)
            .enumerate()
        {
            let archived = runtime::is_kind_of(item, segment);
            let content = if archived { get_id(item, "segmentInfo") } else { item };
            let insert = if content == 0 || string::is_string(content) {
                "insertSegmentWithTitle:atIndex:animated:"
            } else {
                "insertSegmentWithImage:atIndex:animated:"
            };
            runtime::send(this, insert, &[content, index, 0]);
            if archived {
                apply_segment_settings(this, item, index);
            }
        }
    }
    if let Some(tint) = object_for(coder, "UISegmentedControlTintColor") {
        own_send(this, "setTintColor:", &[tint]);
    }
    if let Some(momentary) = bool_for(coder, "UIMomentary") {
        own_send(this, "setMomentary:", &[usize::from(momentary)]);
    }
    if let Some(selected) = integer_for(coder, "UISelectedSegmentIndex") {
        own_send(this, "setSelectedSegmentIndex:", &[selected as usize]);
    }
    this
}

fn apply_segment_settings(control: Id, item: Id, index: usize) {
    if let Some(value) = property_get(item, "segmentEnabled") {
        own_send(control, "setEnabled:forSegmentAtIndex:", &[value as usize, index]);
    }
    if let Some(width) = property_get(item, "segmentWidth") {
        let selector = runtime::sel("setWidth:forSegmentAtIndex:");
        if let Some(implementation) = runtime::imp_for(control, selector) {
            let call: extern "C" fn(Id, Sel, f64, usize) = unsafe { std::mem::transmute(implementation) };
            call(control, selector, f64::from_bits(width), index);
        }
    }
}

/// `-[UIStepper initWithCoder:]`: decodes value range, step, and repeat/wrap flags.
extern "C" fn stepper_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIStepper", coder);
    if this == 0 {
        return 0;
    }
    if let Some(minimum) = double_for(coder, "UIMinimumValue") {
        own_send_double(this, "setMinimumValue:", minimum);
    }
    if let Some(maximum) = double_for(coder, "UIMaximumValue") {
        own_send_double(this, "setMaximumValue:", maximum);
    }
    if let Some(step) = double_for(coder, "UIStepValue").filter(|&step| step > 0.0) {
        own_send_double(this, "setStepValue:", step);
    }
    if let Some(value) = double_for(coder, "UIValue") {
        own_send_double(this, "setValue:", value);
    }
    for (key, setter) in [
        ("UIContinuous", "setContinuous:"),
        ("UIAutorepeat", "setAutorepeat:"),
        ("UIWraps", "setWraps:"),
    ] {
        if let Some(flag) = bool_for(coder, key) {
            own_send(this, setter, &[usize::from(flag)]);
        }
    }
    this
}

/// `-[UIDatePicker initWithCoder:]`: decodes picker mode, dates, interval, and countdown duration.
extern "C" fn date_picker_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIDatePicker", coder);
    if this == 0 {
        return 0;
    }
    if let Some(mode) = integer_for(coder, "UIDatePickerMode") {
        own_send(this, "setDatePickerMode:", &[mode as usize]);
    }
    for (key, setter) in [
        ("UIDate", "setDate:"),
        ("UIMinimumDate", "setMinimumDate:"),
        ("UIMaximumDate", "setMaximumDate:"),
    ] {
        if let Some(date) = object_for(coder, key) {
            own_send(this, setter, &[date]);
        }
    }
    if let Some(interval) = integer_for(coder, "UIMinuteInterval").filter(|&value| value > 0) {
        own_send(this, "setMinuteInterval:", &[interval as usize]);
    }
    if let Some(duration) = double_for(coder, "UICountDownDuration") {
        own_send_double(this, "setCountDownDuration:", duration);
    }
    this
}

/// `-[UIVisualEffectView initWithCoder:]`: restores the archived content view and visual effect.
extern "C" fn visual_effect_view_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIVisualEffectView", coder);
    if this == 0 {
        return 0;
    }
    if let Some(content) = object_for(coder, "UIVisualEffectViewContentView").filter(|&view| view != 0) {
        let existing = get_id(this, "effectContent");
        if existing != 0 && existing != content {
            runtime::send(existing, "removeFromSuperview", &[]);
        }
        property_set_object(this, "effectContent", content);
        if view_state(content).superview != this {
            own_send(this, "addSubview:", &[content]);
        }
    }
    if let Some(effect) = object_for(coder, "UIVisualEffectViewEffect") {
        own_send(this, "setEffect:", &[effect]);
    }
    this
}

/// `-[UIBlurEffect initWithCoder:]`: decodes the archived `UIBlurEffectStyle`.
extern "C" fn blur_effect_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if this == 0 {
        return 0;
    }
    if let Some(style) = integer_for(coder, "UIBlurEffectStyle") {
        property_set(this, "effectStyle", style as u64);
    }
    this
}

/// `-[UIVibrancyEffect initWithCoder:]`: decodes the archived blur style for vibrancy effects.
extern "C" fn vibrancy_effect_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if this == 0 {
        return 0;
    }
    let style = integer_for(coder, "UIVibrancyEffectBlurStyle").or_else(|| integer_for(coder, "UIBlurEffectStyle"));
    if let Some(style) = style {
        property_set(this, "effectStyle", style as u64);
    }
    this
}
