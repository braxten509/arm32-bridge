//! Saving `UIImage`s in archives under Apple's own keys, and marks a copy of a picture keeps.
//!
//! Used by `super::pictures::register` and its colored copies.
//! Uses `graphics::drawing` for the pixels, `super::symbols` for symbols, and `screens::views` for a picture's facts.
//!
//! Main parts, in order: `register`, marks, writing, and reading.

use super::symbols;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{image_cg, ui_image_png_representation, uikit_image_from_cg};
use crate::apple::graphics::geometry::numbers;
use crate::apple::screens::views::{image_changed, image_info, ImageInfo};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const SYMBOL: &str = "symbolName";
const SYMBOL_LOOK: &str = "symbolConfiguration";
pub(super) const BASELINE: &str = "baselineOffset";
const FLIPS: &str = "flipsForRightToLeft";
const FRAMES: &str = "animatedImages";
const FRAMES_TIME: &str = "animatedDuration";

/// The class and all its names in archives Apple's phones wrote.
const OTHER_NAMES: [&str; 2] = ["_UIResizableImage", "_UIAnimatedImage"];
/// What a saved picture may hold.
const PARTS: [&str; 5] = ["NSString", "NSData", "NSArray", "UIImage", "UIImageSymbolConfiguration"];
const IMAGE_SIZE: usize = 16;

pub(super) fn register(class: Class) {
    for name in OTHER_NAMES {
        define_class(name, "UIImage", IMAGE_SIZE);
    }
    class_methods(class, &[("supportsSecureCoding", yes as usize)]);
    methods(
        class,
        &[
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("imageFlippedForRightToLeftLayoutDirection", with_flipping as usize),
            ("flipsForRightToLeftLayoutDirection", flips as usize),
            ("imageWithBaselineOffsetFromBottom:", with_baseline as usize),
            ("imageWithoutBaseline", without_baseline as usize),
            ("baselineOffsetFromBottom", baseline as usize),
            ("hasBaseline", has_baseline as usize),
        ],
    );
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

// ----- Marks -----

/// A copy of `picture` that keeps its marks, after `change` has altered its settings.
pub(super) fn copy(picture: Id, change: impl FnOnce(&mut ImageInfo)) -> Id {
    keep_marks(picture, image_changed(picture, change))
}

/// Gives `made` the marks of the picture it was made from.
pub(super) fn keep_marks(picture: Id, made: Id) -> Id {
    if made == 0 {
        return 0;
    }
    for key in [SYMBOL, SYMBOL_LOOK, FRAMES] {
        if let Some(value) = property_get(picture, key).filter(|&value| value != 0) {
            property_set_object(made, key, value as Id);
        }
    }
    for key in [BASELINE, FLIPS, FRAMES_TIME] {
        if let Some(value) = property_get(picture, key) {
            property_set(made, key, value);
        }
    }
    made
}

extern "C" fn with_flipping(this: Id, _: Sel) -> Id {
    let made = copy(this, |_| {});
    property_set(made, FLIPS, 1);
    made
}

extern "C" fn flips(this: Id, _: Sel) -> bool {
    property_get(this, FLIPS).unwrap_or(0) != 0
}

extern "C" fn with_baseline(this: Id, _: Sel, offset: f64) -> Id {
    let made = copy(this, |_| {});
    property_set(made, BASELINE, offset.to_bits());
    made
}

/// Nothing stands for no baseline, as an offset of zero is one.
extern "C" fn without_baseline(this: Id, _: Sel) -> Id {
    let made = copy(this, |_| {});
    property_set(made, BASELINE, f64::NAN.to_bits());
    made
}

fn baseline_of(picture: Id) -> Option<f64> {
    property_get(picture, BASELINE)
        .map(f64::from_bits)
        .filter(|offset| !offset.is_nan())
}

extern "C" fn baseline(this: Id, _: Sel) -> f64 {
    baseline_of(this).unwrap_or(0.0)
}

extern "C" fn has_baseline(this: Id, _: Sel) -> bool {
    baseline_of(this).is_some()
}

// ----- Writing -----

fn put_object(coder: Id, key: &str, value: Id) {
    runtime::send(coder, "encodeObject:forKey:", &[value, string::hand_out(key)]);
}

fn put_number(coder: Id, key: &str, value: i64) {
    let arguments = [value as usize, string::hand_out(key)];
    runtime::send(coder, "encodeInteger:forKey:", &arguments);
}

fn put_float(coder: Id, key: &str, value: f64) {
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let function: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        function(coder, selector, value, string::hand_out(key));
    }
}

fn put_insets(coder: Id, key: &str, [top, left, bottom, right]: [f64; 4]) {
    let text = format!("{{{top}, {left}, {bottom}, {right}}}");
    put_object(coder, key, string::hand_out(&text));
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let Some(info) = image_info(this) else { return };
    let object = |key: &'static str| property_get(this, key).unwrap_or(0) as Id;
    if object(SYMBOL) != 0 {
        put_object(coder, "UIImageName", object(SYMBOL));
        put_object(coder, "UIImageSymbolConfiguration", object(SYMBOL_LOOK));
        put_number(coder, "UIIsSystemImage", 1);
    } else {
        put_object(coder, "UIImageData", ui_image_png_representation(this));
    }
    let (across, down) = match info.orientation {
        2 | 3 | 6 | 7 => (info.pixels.1, info.pixels.0),
        _ => info.pixels,
    };
    let size = string::hand_out(&format!("{{{across}, {down}}}"));
    put_object(coder, "UIImageSizeInPixels", size);
    put_float(coder, "UIScale", info.scale);
    put_number(coder, "UIImageOrientation", info.orientation);
    put_number(coder, "UIRenderingMode", info.rendering_mode);
    put_number(coder, "UIImageIsFlippedInRightToLeft", i64::from(flips(this, 0)));
    if let Some(caps) = info.caps {
        put_insets(coder, "UICapInsets", caps);
        put_number(coder, "UIResizingMode", i64::from(!info.tile));
    }
    if info.aligned != [0.0; 4] {
        put_insets(coder, "UIImageAlignmentRectInsets", info.aligned);
    }
    if let Some(offset) = baseline_of(this) {
        put_float(coder, "UIBaselineOffsetFromBottom", offset);
    }
    if object(FRAMES) != 0 {
        // The first frame may be this very picture's twin, but never the picture itself.
        put_object(coder, "UIImages", object(FRAMES));
        let time = property_get(this, FRAMES_TIME).map_or(0.0, f64::from_bits);
        put_float(coder, "UIDuration", time);
    }
}

// ----- Reading -----

fn has(coder: Id, key: &str) -> bool {
    runtime::send(coder, "containsValueForKey:", &[string::hand_out(key)]) & 0xFF != 0
}

fn object(coder: Id, key: &str) -> Id {
    match has(coder, key) {
        true => {
            let classes = collections::array_autoreleased(&PARTS.map(runtime::class_named));
            let classes = runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[classes]);
            let arguments = [classes, string::hand_out(key)];
            runtime::send(coder, "decodeObjectOfClasses:forKey:", &arguments)
        }
        false => 0,
    }
}

fn number(coder: Id, key: &str) -> i64 {
    match has(coder, key) {
        true => runtime::send(coder, "decodeIntegerForKey:", &[string::hand_out(key)]) as i64,
        false => 0,
    }
}

fn float(coder: Id, key: &str) -> Option<f64> {
    let selector = runtime::sel("decodeDoubleForKey:");
    let implementation = runtime::imp_for(coder, selector).filter(|_| has(coder, key))?;
    let function: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(function(coder, selector, string::hand_out(key)))
}

fn insets(coder: Id, key: &str) -> Option<[f64; 4]> {
    let text = object(coder, key);
    string::is_string(text).then(|| numbers(&string::get(text)))
}

/// The plain picture an archive holds: a symbol, one of the app's own by name, or pixels.
fn pixels(coder: Id) -> Id {
    let name = object(coder, "UIImageName");
    if string::is_string(name) {
        if number(coder, "UIIsSystemImage") != 0 {
            return symbols::named(name, object(coder, "UIImageSymbolConfiguration"), None);
        }
        let picture = runtime::send(runtime::class_named("UIImage"), "imageNamed:", &[name]);
        if picture != 0 {
            return picture;
        }
    }
    let data = object(coder, "UIImageData");
    if data == 0 {
        return 0;
    }
    runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[data])
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let plain = pixels(coder);
    if plain == 0 {
        return this;
    }
    let is_symbol = symbols::is_symbol(plain);
    let base = match is_symbol {
        true => plain,
        // Without what the file itself said about its size and turning.
        false => counted::autorelease(uikit_image_from_cg(image_cg(plain), 1.0, 0)),
    };
    let made = copy(base, |info| {
        if !is_symbol {
            info.scale = float(coder, "UIScale").filter(|scale| *scale > 0.0).unwrap_or(1.0);
            info.orientation = number(coder, "UIImageOrientation");
        }
        info.rendering_mode = number(coder, "UIRenderingMode");
        info.caps = insets(coder, "UICapInsets");
        info.tile = info.caps.is_some() && number(coder, "UIResizingMode") == 0;
        if let Some(aligned) = insets(coder, "UIImageAlignmentRectInsets") {
            info.aligned = aligned;
        }
    });
    if number(coder, "UIImageIsFlippedInRightToLeft") != 0 {
        property_set(made, FLIPS, 1);
    }
    if let Some(offset) = float(coder, "UIBaselineOffsetFromBottom") {
        property_set(made, BASELINE, offset.to_bits());
    }
    let frames = object(coder, "UIImages");
    if collections::is_array(frames) {
        property_set_object(made, FRAMES, frames);
        property_set(made, FRAMES_TIME, float(coder, "UIDuration").unwrap_or(0.0).to_bits());
    }
    counted::retain(made)
}
