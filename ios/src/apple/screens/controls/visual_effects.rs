//! `UIVisualEffectView` with `UIBlurEffect`, `UIVibrancyEffect` and the glass effects.
//!
//! Used by `super::register`. Uses `super::{control_parts, helpers, surfaces}`, `graphics::{geometry, layers}`,
//! `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the styles' looks, `register`, the effects, vibrancy, and the view.
//!
//! Vibrancy keeps only the shape of its content and gives it one colour that mixes with what is behind. Over a
//! game's own GL or Metal picture only the tint shows, as that picture is put on the screen apart from the views.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::control_parts::view_init;
use super::helpers::{call_rect, frame_of, get_id, new_view_named, view_class, OBJECT_INSTANCE_SIZE};
use super::surfaces::glass;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::{show_material, Material};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_PARENT: usize = (1 << 1) | (1 << 4);
/// How a style that doesn't change with the light and dark look shows what is behind it, as measured on an iPhone:
/// its number, its blur, the grey (of 255) for each of 17 even steps from black to white, and how much colour stays.
type Look = (isize, f64, [u8; GREY_STEPS], f32);
const GREY_STEPS: usize = 17;
#[rustfmt::skip]
const LOOKS: [Look; 13] = [
    // `UIBlurEffectStyleExtraLight`
    (0, 20.0, [198, 201, 204, 207, 211, 214, 217, 220, 223, 226, 230, 233, 236, 239, 242, 246, 249], 1.8),
    // `UIBlurEffectStyleLight`
    (1, 30.0, [77, 88, 99, 110, 121, 133, 144, 155, 166, 177, 188, 199, 210, 221, 233, 244, 255], 1.8),
    // `UIBlurEffectStyleDark`
    (2, 20.0, [20, 25, 29, 33, 38, 42, 46, 51, 55, 59, 63, 68, 72, 76, 81, 85, 89], 1.8),
    // `UIBlurEffectStyleSystemUltraThinMaterialLight`
    (11, 22.5, [88, 99, 109, 120, 130, 140, 150, 160, 170, 180, 190, 199, 209, 218, 227, 236, 245], 0.545),
    // `UIBlurEffectStyleSystemThinMaterialLight`
    (12, 29.5, [142, 151, 159, 167, 175, 182, 189, 195, 201, 206, 212, 218, 223, 228, 234, 239, 245], 0.540),
    // `UIBlurEffectStyleSystemMaterialLight`
    (13, 29.5, [197, 199, 201, 204, 208, 212, 216, 220, 224, 228, 231, 235, 238, 241, 243, 244, 245], 0.378),
    // `UIBlurEffectStyleSystemThickMaterialLight`
    (14, 29.5, [233, 234, 234, 235, 236, 239, 240, 242, 243, 244, 245, 246, 247, 247, 247, 247, 246], 0.190),
    // `UIBlurEffectStyleSystemChromeMaterialLight`
    (15, 22.5, [178, 186, 194, 202, 210, 218, 226, 233, 239, 245, 249, 253, 255, 255, 254, 251, 247], 0.273),
    // `UIBlurEffectStyleSystemUltraThinMaterialDark`
    (16, 22.5, [31, 39, 47, 55, 64, 73, 82, 91, 100, 109, 118, 128, 137, 147, 157, 167, 177], 0.551),
    // `UIBlurEffectStyleSystemThinMaterialDark`
    (17, 29.5, [31, 37, 43, 49, 55, 60, 65, 70, 76, 81, 86, 92, 98, 104, 110, 117, 125], 0.536),
    // `UIBlurEffectStyleSystemMaterialDark`
    (18, 29.5, [31, 38, 44, 49, 53, 56, 59, 62, 64, 66, 68, 69, 71, 74, 76, 79, 83], 0.377),
    // `UIBlurEffectStyleSystemThickMaterialDark`
    (19, 29.5, [31, 34, 36, 38, 39, 40, 41, 42, 42, 42, 42, 41, 41, 40, 39, 38, 37], 0.183),
    // `UIBlurEffectStyleSystemChromeMaterialDark`
    (20, 22.5, [19, 31, 42, 51, 59, 64, 70, 72, 74, 76, 78, 78, 79, 80, 82, 84, 87], 0.506),
];
const EXTRA_LIGHT_STYLE: isize = 0;
const LIGHT_STYLE: isize = 1;
const DARK_STYLE: isize = 2;
const REGULAR_STYLE: isize = 4;
const PROMINENT_STYLE: isize = 5;
/// The materials that follow the light and dark look, and how far on their light and dark ones are.
const CHANGING_STYLES: std::ops::RangeInclusive<isize> = 6..=10;
const TO_LIGHT: isize = 5;
const TO_DARK: isize = 10;
/// `UIUserInterfaceStyleDark`.
const DARK_INTERFACE: usize = 2;
/// How solid each `UIVibrancyEffectStyle` draws: label to quaternary label, the three fills, the separator.
const VIBRANCY_ALPHAS: [f64; 8] = [1.0, 0.6, 0.3, 0.18, 0.36, 0.26, 0.18, 0.3];

/// Registers the effect classes and `UIVisualEffectView`.
pub(super) fn register() {
    let effect = define_class("UIVisualEffect", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        effect,
        &[("copyWithZone:", copy as usize), ("copy", copy_plain as usize)],
    );
    let blur = define_class("UIBlurEffect", "UIVisualEffect", OBJECT_INSTANCE_SIZE);
    class_methods(
        blur,
        &[
            ("effectWithStyle:", blur_with_style as usize),
            ("effectWithBlurRadius:", blur_with_radius_method as usize),
        ],
    );
    methods(blur, &[("description", blur_description as usize)]);
    let vibrancy = define_class("UIVibrancyEffect", "UIVisualEffect", OBJECT_INSTANCE_SIZE);
    class_methods(
        vibrancy,
        &[
            ("effectForBlurEffect:", vibrancy_for_blur as usize),
            ("effectForBlurEffect:style:", vibrancy_for_blur_style as usize),
            ("widgetPrimaryVibrancyEffect", widget_vibrancy as usize),
            ("widgetSecondaryVibrancyEffect", widget_vibrancy as usize),
            ("notificationCenterVibrancyEffect", widget_vibrancy as usize),
            ("widgetEffectForVibrancyStyle:", widget_vibrancy_style as usize),
            (
                "notificationCenterVibrancyEffectForVibrancyStyle:",
                widget_vibrancy_style as usize,
            ),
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
            ("didMoveToWindow", came_to_window as usize),
            ("traitCollectionDidChange:", traits_changed as usize),
        ],
    );
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

extern "C" fn copy_plain(this: Id, _: Sel) -> Id {
    runtime::send(this, "retain", &[])
}

/// One effect object per class, style and vibrancy style: effects never change.
fn shared_effect(class: &'static str, style: isize, vibrancy: isize) -> Id {
    static MADE: Mutex<BTreeMap<(&str, isize, isize), usize>> = Mutex::new(BTreeMap::new());
    let key = (class, style, vibrancy);
    if let Some(&made) = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return made as Id;
    }
    let effect = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    property_set(effect, "effectStyle", style as u64);
    property_set(effect, "vibrancyStyle", vibrancy as u64);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *made.entry(key).or_insert(effect as usize) as Id
}

extern "C" fn blur_with_style(_: Class, _: Sel, style: isize) -> Id {
    shared_effect("UIBlurEffect", style, 0)
}

/// A blur effect with an explicit blur radius, used by reordering list backgrounds.
pub(super) fn blur_with_radius(radius: f64) -> Id {
    static MADE: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());
    let key = radius.to_bits();
    if let Some(&made) = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return made as Id;
    }
    let effect = runtime::send(
        runtime::send(runtime::class_named("UIBlurEffect"), "alloc", &[]),
        "init",
        &[],
    );
    property_set(effect, "effectBlurRadius", key);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *made.entry(key).or_insert(effect as usize) as Id
}

extern "C" fn blur_with_radius_method(_: Class, _: Sel, radius: f64) -> Id {
    blur_with_radius(radius)
}

extern "C" fn blur_description(this: Id, _: Sel) -> Id {
    if let Some(bits) = property_get(this, "effectBlurRadius") {
        let radius = f64::from_bits(bits);
        return string::hand_out(&format!("<UIBlurEffect: {this:#x}> blurRadius={radius:.6}"));
    }
    let style = property_get(this, "effectStyle").map_or(REGULAR_STYLE, |value| value as isize);
    let name = match style {
        0 => "UIBlurEffectStyleExtraLight",
        1 => "UIBlurEffectStyleLight",
        2 => "UIBlurEffectStyleDark",
        4 => "UIBlurEffectStyleRegular",
        5 => "UIBlurEffectStyleProminent",
        6 => "UIBlurEffectStyleSystemUltraThinMaterial",
        7 => "UIBlurEffectStyleSystemThinMaterial",
        8 => "UIBlurEffectStyleSystemMaterial",
        9 => "UIBlurEffectStyleSystemThickMaterial",
        10 => "UIBlurEffectStyleSystemChromeMaterial",
        11 => "UIBlurEffectStyleSystemUltraThinMaterialLight",
        12 => "UIBlurEffectStyleSystemThinMaterialLight",
        13 => "UIBlurEffectStyleSystemMaterialLight",
        14 => "UIBlurEffectStyleSystemThickMaterialLight",
        15 => "UIBlurEffectStyleSystemChromeMaterialLight",
        16 => "UIBlurEffectStyleSystemUltraThinMaterialDark",
        17 => "UIBlurEffectStyleSystemThinMaterialDark",
        18 => "UIBlurEffectStyleSystemMaterialDark",
        19 => "UIBlurEffectStyleSystemThickMaterialDark",
        20 => "UIBlurEffectStyleSystemChromeMaterialDark",
        _ => "UIBlurEffectStyleRegular",
    };
    string::hand_out(&format!("<UIBlurEffect: {this:#x}> style={name}"))
}

fn blur_style_of(blur: Id) -> isize {
    property_get(blur, "effectStyle").map_or(REGULAR_STYLE, |style| style as isize)
}

extern "C" fn vibrancy_for_blur(_: Class, _: Sel, blur: Id) -> Id {
    shared_effect("UIVibrancyEffect", blur_style_of(blur), 0)
}

extern "C" fn vibrancy_for_blur_style(_: Class, _: Sel, blur: Id, vibrancy: isize) -> Id {
    shared_effect("UIVibrancyEffect", blur_style_of(blur), vibrancy)
}

extern "C" fn widget_vibrancy(_: Class, _: Sel) -> Id {
    shared_effect("UIVibrancyEffect", REGULAR_STYLE, 0)
}

extern "C" fn widget_vibrancy_style(_: Class, _: Sel, vibrancy: isize) -> Id {
    shared_effect("UIVibrancyEffect", REGULAR_STYLE, vibrancy)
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

/// Whether `view` is shown in the dark look.
pub(super) fn is_dark(view: Id) -> bool {
    let traits = runtime::send(view, "traitCollection", &[]);
    runtime::send(traits, "userInterfaceStyle", &[]) == DARK_INTERFACE
}

/// The look of a style on `view`.
fn look_of(style: isize, view: Id) -> &'static Look {
    let is_dark = is_dark(view);
    let style = match style {
        REGULAR_STYLE if !is_dark => LIGHT_STYLE,
        PROMINENT_STYLE if !is_dark => EXTRA_LIGHT_STYLE,
        style if CHANGING_STYLES.contains(&style) => style + if is_dark { TO_DARK } else { TO_LIGHT },
        style => style,
    };
    let find = |style: isize| LOOKS.iter().find(|look| look.0 == style);
    find(style).or_else(|| find(DARK_STYLE)).unwrap_or(&LOOKS[0])
}

// ----- Vibrancy -----

/// Whether a blur style is shown dark on `view`.
fn is_dark_style(style: isize, view: Id) -> bool {
    let number = look_of(style, view).0;
    number == DARK_STYLE || number > TO_DARK + 5
}

/// Gives the content one colour in its own shape, mixed with what is behind it.
fn tint_vibrantly(content: Id, effect: Id, dark: bool) {
    let layer = runtime::send(content, "layer", &[]);
    if effect == 0 {
        runtime::send(layer, "setFilters:", &[0]);
        runtime::send(layer, "setCompositingFilter:", &[0]);
        return;
    }
    let vibrancy = property_get(effect, "vibrancyStyle").unwrap_or(0) as usize;
    let alpha = VIBRANCY_ALPHAS.get(vibrancy).copied().unwrap_or(1.0);
    let level = if dark { 1.0 } else { 0.0 };
    let number = |value: f64| counted::autorelease(collections::number_float(value));
    // Red, green, blue and alpha rows: every colour becomes the level, the alpha is scaled.
    let mut table = [0.0; 20];
    for row in 0..3 {
        table[row * 5 + 4] = level;
    }
    table[18] = alpha;
    let values: Vec<Id> = table.iter().map(|&value| number(value)).collect();
    let filter_class = runtime::class_named("CAFilter");
    let filter = runtime::send(filter_class, "filterWithType:", &[string::hand_out("colorMatrix")]);
    let matrix = collections::array_autoreleased(&values);
    runtime::send(
        filter,
        "setValue:forKey:",
        &[matrix, string::hand_out("inputColorMatrix")],
    );
    let filters = collections::array_autoreleased(&[filter]);
    runtime::send(layer, "setFilters:", &[filters]);
    let mixing = if dark { "plusL" } else { "plusD" };
    runtime::send(layer, "setCompositingFilter:", &[string::hand_out(mixing)]);
}

extern "C" fn set_effect(this: Id, _: Sel, effect: Id) {
    // Apple's property copies, so a glass effect changed later shows only when set again.
    let copy = match effect {
        0 => 0,
        effect => runtime::send(effect, "copy", &[]),
    };
    property_set_object(this, "effect", copy);
    counted::release(copy);
    if copy != 0 {
        content_view(this, 0);
    }
    show_effect(this);
}

fn show_effect(view: Id) {
    let effect = get_id(view, "effect");
    let layer = runtime::send(view, "layer", &[]);
    let is_vibrancy = effect != 0 && runtime::is_kind_of(effect, runtime::class_named("UIVibrancyEffect"));
    let content = get_id(view, "effectContent");
    if content != 0 {
        let dark = is_vibrancy && is_dark_style(blur_style_of(effect), view);
        tint_vibrantly(content, if is_vibrancy { effect } else { 0 }, dark);
    }
    if glass::is_glass(effect) {
        return glass::show(view, effect, is_dark(view));
    }
    glass::remove(view);
    if glass::is_container(effect) {
        show_material(layer, None);
        return glass::start_merging(view);
    }
    if effect == 0 || !runtime::is_kind_of(effect, runtime::class_named("UIBlurEffect")) {
        return show_material(layer, None);
    }
    let style = property_get(effect, "effectStyle").map_or(REGULAR_STYLE, |style| style as isize);
    let &(style_number, default_radius, greys, strength) = look_of(style, view);
    let radius = property_get(effect, "effectBlurRadius").map_or(default_radius, f64::from_bits);
    let greys = greys.iter().map(|&grey| f32::from(grey) / 255.0).collect();
    let first = style_number < TO_LIGHT;
    show_material(layer, Some((radius, &Material { greys, strength, first })));
}

/// The light and dark look can be another one where the view has come to.
extern "C" fn came_to_window(this: Id, _: Sel) {
    show_effect(this);
}

extern "C" fn traits_changed(this: Id, _: Sel, _before: Id) {
    show_effect(this);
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
