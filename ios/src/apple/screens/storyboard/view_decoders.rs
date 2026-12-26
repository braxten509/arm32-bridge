//! `-initWithCoder:` decoders for core UIKit views, windows, labels, images, progress, colors, and fonts.
//!
//! Used by `super::register` to attach decoding methods to `NSObject`, `UIView`, `UIWindow`,
//! `UILabel`, `UIImageView`, `UIProgressView`, `UIColor`, and `UIFont`.
//!
//! Uses `super::coder`, `crate::apple::core_data::{collections, data, progress}`,
//! `crate::apple::graphics::geometry`, `crate::apple::screens::{controls, views}`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: decoding constants, `register`, view/window/label/image/progress
//! decoders, and color/font/`awakeFromNib` decoders.

use super::coder::{
    bool_for, contains, decode_bool, decode_double, decode_integer, decode_point, decode_rect, decode_size, double_for,
    framework_imp, get_id, integer_for, object_for, own_send, own_send_double, own_send_size, send_with,
    super_init_with_coder, text_for,
};
use super::layout_decoders;
use crate::apple::core_data::string;
use crate::apple::core_data::{collections, data, progress};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls;
use crate::apple::screens::views::{property_set, property_set_object, reported_screen_points, view_state_mut};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const AUTORESIZING_MASK_BITS: isize = 0x3f;
const COLOR_PARTS_OFFSET: usize = 8;
const DEFAULT_FONT_SIZE: f64 = 12.0;

/// Attaches `-initWithCoder:` and `-awakeFromNib` methods to core view, color, and font classes.
pub(super) fn register() {
    methods(
        runtime::class_named("NSObject"),
        &[("awakeFromNib", awake_from_nib as usize)],
    );
    for (class, decoder) in [
        ("UIView", view_init_with_coder as usize),
        ("UIWindow", window_init_with_coder as usize),
        ("UILabel", label_init_with_coder as usize),
        ("UIProgressView", progress_init_with_coder as usize),
        ("UIColor", color_init_with_coder as usize),
        ("UIFont", font_init_with_coder as usize),
    ] {
        methods(runtime::class_named(class), &[("initWithCoder:", decoder)]);
    }
    for (class, encoder) in [("UIColor", color_encode as usize), ("UIFont", font_encode as usize)] {
        let class = runtime::class_named(class);
        methods(class, &[("encodeWithCoder:", encoder)]);
        class_methods(
            class,
            &[(
                "supportsSecureCoding",
                crate::apple::shared::stubs::return_true as usize,
            )],
        );
    }
    methods(
        runtime::class_named("UIImageView"),
        &[
            ("initWithCoder:", image_view_init_with_coder as usize),
            ("highlightedImage", image_view_highlighted_image as usize),
            ("setHighlightedImage:", image_view_set_highlighted_image as usize),
        ],
    );
}

fn encode_double(coder: Id, key: &str, value: f64) {
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let call: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        call(coder, selector, value, string::make(key));
    }
}

extern "C" fn color_encode(this: Id, _: Sel, coder: Id) {
    let parts = unsafe { *((this + COLOR_PARTS_OFFSET) as *const [f64; 4]) };
    for (key, part) in ["UIRed", "UIGreen", "UIBlue", "UIAlpha"].into_iter().zip(parts) {
        encode_double(coder, key, part);
    }
}

extern "C" fn font_encode(this: Id, _: Sel, coder: Id) {
    let (name, size) = controls::font_name_and_size(this);
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[string::make(&name), string::make("UIFontName")],
    );
    encode_double(coder, "UIFontPointSize", size);
}

fn coded_text(coder: Id, key: &str) -> Option<String> {
    if !runtime::responds(coder, "decodeObjectOfClass:forKey:") {
        return text_for(coder, key);
    }
    let value = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSString"), string::make(key)],
    );
    string::is_string(value).then(|| string::get(value))
}

/// Computes a view's frame from `UIFrame`, or from `UIBounds` size centered at `UICenter`.
fn decoded_frame(coder: Id) -> Rect {
    if contains(coder, "UIFrame") {
        return decode_rect(coder, "UIFrame");
    }
    let size = if contains(coder, "UIBounds") {
        decode_rect(coder, "UIBounds").size
    } else {
        Size::default()
    };
    match contains(coder, "UICenter").then(|| decode_point(coder, "UICenter")) {
        Some(center) => Rect::new(
            center.x - size.width / 2.0,
            center.y - size.height / 2.0,
            size.width,
            size.height,
        ),
        None => Rect {
            origin: Point::default(),
            size,
        },
    }
}

/// `-[UIView initWithCoder:]`: runs framework `-initWithFrame:`, adds subviews, and applies state.
///
/// Calls the nearest framework class's `-initWithFrame:` (skipping game overrides, as iOS does
/// while decoding), then adds decoded `UISubviews` and applies every archived view attribute.
///
/// Absent nib keys default to `NO`/`0`/`nil` (alpha `1.0`), so nib views accept touches unless
/// `UIUserInteractionDisabled` is set. Visual properties go through normal setters while touch
/// and autoresizing flags are written directly.
extern "C" fn view_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let frame = decoded_frame(coder);
    let this = match framework_imp(this, "initWithFrame:") {
        Some((implementation, selector)) => unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect) -> Id>(implementation)(this, selector, frame)
        },
        None => this,
    };
    if this == 0 {
        return 0;
    }
    if !contains(coder, "UIFrame") && contains(coder, "UIBounds") {
        view_state_mut(this).bounds_origin = decode_rect(coder, "UIBounds").origin;
    }
    if let Some(subviews) = object_for(coder, "UISubviews") {
        for child in collections::array_items(subviews) {
            runtime::send(this, "addSubview:", &[child]);
        }
    }
    layout_decoders::decode_layout(this, coder);
    send_with(this, "setOpaque:", decode_bool(coder, "UIOpaque") as u8);
    send_with(this, "setHidden:", decode_bool(coder, "UIHidden") as u8);
    if let Some(color) = object_for(coder, "UIBackgroundColor").filter(|&color| color != 0) {
        send_with(this, "setBackgroundColor:", color);
    }
    property_set(this, "tag", decode_integer(coder, "UITag") as u64);
    property_set(
        this,
        "userInteraction",
        !decode_bool(coder, "UIUserInteractionDisabled") as u64,
    );
    property_set(
        this,
        "multipleTouch",
        decode_bool(coder, "UIMultipleTouchEnabled") as u64,
    );
    property_set(this, "exclusiveTouch", decode_bool(coder, "UIExclusiveTouch") as u64);
    property_set(this, "autoresizes", decode_bool(coder, "UIAutoresizeSubviews") as u64);
    property_set(
        this,
        "autoresizing",
        (decode_integer(coder, "UIAutoresizingMask") & AUTORESIZING_MASK_BITS) as u64,
    );
    send_with(this, "setAlpha:", double_for(coder, "UIAlpha").unwrap_or(1.0));
    send_with(
        this,
        "setClearsContextBeforeDrawing:",
        bool_for(coder, "UIClearsContextBeforeDrawing").unwrap_or(true) as u8,
    );
    send_with(this, "setContentMode:", decode_integer(coder, "UIContentMode"));
    send_with(this, "setClipsToBounds:", decode_bool(coder, "UIClipsToBounds") as u8);
    this
}

/// `-[UIWindow initWithCoder:]`: hides the window, optionally resizes to full screen, and sets root.
extern "C" fn window_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIWindow", coder);
    if this == 0 {
        return 0;
    }
    send_with(this, "setHidden:", 1u8);
    if decode_bool(coder, "UIResizesToFullScreen") {
        let (width, height, _) = reported_screen_points();
        if let Some((implementation, selector)) = framework_imp(this, "setFrame:") {
            unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect)>(implementation)(
                    this,
                    selector,
                    Rect::new(0.0, 0.0, width, height),
                )
            }
        }
    }
    if let Some(root) = object_for(coder, "UIRootViewController").filter(|&root| root != 0) {
        runtime::send(this, "setRootViewController:", &[root]);
    }
    this
}

/// `-[UILabel initWithCoder:]`: decodes text, font, colors, shadow, alignment, and sizing flags.
extern "C" fn label_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UILabel", coder);
    if this == 0 {
        return 0;
    }
    for (key, setter) in [
        ("UIText", "setText:"),
        ("UIFont", "setFont:"),
        ("UITextColor", "setTextColor:"),
        ("UIShadowColor", "setShadowColor:"),
        ("UIHighlightedColor", "setHighlightedTextColor:"),
    ] {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
    if contains(coder, "UIShadowOffset") {
        own_send_size(this, "setShadowOffset:", decode_size(coder, "UIShadowOffset"));
    }
    for (key, setter) in [
        ("UITextAlignment", "setTextAlignment:"),
        ("UINumberOfLines", "setNumberOfLines:"),
        ("UILineBreakMode", "setLineBreakMode:"),
        ("UIBaselineAdjustment", "setBaselineAdjustment:"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    // Older nibs keep a smallest font size, newer ones a scale; ours keep
    // one value for both, and the size is what this UIKit works with.
    for (key, setter) in [
        ("UIMinimumFontSize", "setMinimumFontSize:"),
        ("UIPreferredMaxLayoutWidth", "setPreferredMaxLayoutWidth:"),
    ] {
        if let Some(value) = double_for(coder, key) {
            own_send_double(this, setter, value);
        }
    }
    if let Some(adjusts) = bool_for(coder, "UIAdjustsFontSizeToFit") {
        own_send(this, "setAdjustsFontSizeToFitWidth:", &[adjusts as usize]);
    }
    for (key, setter) in [("UIEnabled", "setEnabled:"), ("UIHighlighted", "setHighlighted:")] {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
    this
}

/// `-[UIImageView initWithCoder:]`: decodes the default image and optional highlighted image.
extern "C" fn image_view_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIImageView", coder);
    if this == 0 {
        return 0;
    }
    if let Some(image) = object_for(coder, "UIImage") {
        own_send(this, "setImage:", &[image]);
    }
    if let Some(image) = object_for(coder, "UIHighlightedImage") {
        property_set_object(this, "highlightedImage", image);
    }
    this
}

extern "C" fn image_view_highlighted_image(this: Id, _: Sel) -> Id {
    get_id(this, "highlightedImage")
}

extern "C" fn image_view_set_highlighted_image(this: Id, _: Sel, image: Id) {
    property_set_object(this, "highlightedImage", image);
}

/// `-[UIProgressView initWithCoder:]`: decodes progress value, style, tint colors, and images.
extern "C" fn progress_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIProgressView", coder);
    if this == 0 {
        return 0;
    }
    if let Some(value) = double_for(coder, "UIProgress") {
        progress::set_progress(this, runtime::sel("setProgress:"), value as f32);
    }
    if let Some(style) = integer_for(coder, "UIProgressViewStyle") {
        property_set(this, "progressViewStyle", style as u64);
    }
    for (key, setter) in [
        (
            "UIProgressTintColor",
            progress::set_progress_tint as extern "C" fn(Id, Sel, Id),
        ),
        ("UITrackTintColor", progress::set_track_tint),
        ("UIProgressImage", progress::set_progress_image),
        ("UITrackImage", progress::set_track_image),
    ] {
        if let Some(value) = object_for(coder, key) {
            setter(this, runtime::sel(key), value);
        }
    }
    this
}

/// Parses space- or comma-separated floating-point color components from `NSRGB` or `NSWhite` data.
fn numbers_in(bytes_object: Id) -> Vec<f64> {
    let bytes = data::bytes(bytes_object);
    String::from_utf8_lossy(&bytes)
        .split(|character: char| character.is_whitespace() || character == ',' || character == '\0')
        .filter_map(|part| part.parse::<f64>().ok())
        .collect()
}

/// `-[UIColor initWithCoder:]`: resolves named system colors, float components, or legacy text data.
extern "C" fn color_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if let Some(name) = coded_text(coder, "UISystemColorName") {
        let class = runtime::class_named("UIColor");
        let secure = runtime::responds(coder, "requiresSecureCoding")
            && runtime::send(coder, "requiresSecureCoding", &[]) & 0xff != 0;
        if (!secure || crate::apple::screens::views::is_named_color(&name)) && runtime::responds(class, &name) {
            return runtime::send(class, &name, &[]);
        }
    }
    let alpha = double_for(coder, "UIAlpha");
    let parts = if contains(coder, "UIRed") {
        [
            decode_double(coder, "UIRed"),
            decode_double(coder, "UIGreen"),
            decode_double(coder, "UIBlue"),
            alpha.unwrap_or(1.0),
        ]
    } else if let Some(white) = double_for(coder, "UIWhite") {
        [white, white, white, alpha.unwrap_or(1.0)]
    } else if let Some(rgb) = object_for(coder, "NSRGB") {
        match numbers_in(rgb)[..] {
            [red, green, blue, alpha, ..] => [red, green, blue, alpha],
            [red, green, blue] => [red, green, blue, 1.0],
            _ => [0.0, 0.0, 0.0, 1.0],
        }
    } else if let Some(white) = object_for(coder, "NSWhite") {
        match numbers_in(white)[..] {
            [white, alpha, ..] => [white, white, white, alpha],
            [white] => [white, white, white, 1.0],
            _ => [0.0, 0.0, 0.0, 1.0],
        }
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    // UIColor keeps its RGBA parts immediately after the isa pointer.
    unsafe { *((this + COLOR_PARTS_OFFSET) as *mut [f64; 4]) = parts };
    this
}

/// `-[UIFont initWithCoder:]`: returns a shared named or system font at the decoded point size.
extern "C" fn font_init_with_coder(_this: Id, _: Sel, coder: Id) -> Id {
    let size = double_for(coder, "UIFontPointSize")
        .filter(|&size| size > 0.0)
        .unwrap_or(DEFAULT_FONT_SIZE);
    let name = coded_text(coder, "UIFontName").unwrap_or_default();
    if name.is_empty() || bool_for(coder, "UISystemFont").unwrap_or(false) {
        let traits = integer_for(coder, "UIFontTraits").unwrap_or(0);
        return controls::system_font(traits, size);
    }
    controls::font(&name, size)
}

/// `-[NSObject awakeFromNib]`: default no-op implementation.
extern "C" fn awake_from_nib(_this: Id, _: Sel) {}
