//! `NSShadow` text and drawing drop-shadow configuration (`NSCopying` and `NSSecureCoding`).
//!
//! Used by `controls::register` to expose `NSShadow` alongside `NSAttributedString` and
//! `NSParagraphStyle` text attributes.
//!
//! Uses `shared::readers`, `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: coding key constants, `register`, Objective-C accessors, copying,
//! coding, equality/hashing, and private coder helpers.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{numbers, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::readers::{class_is, get_float, get_id, set_float, OBJECT_INSTANCE_SIZE};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const KEY_OFFSET_WIDTH: &str = "shadow.offsetWidth";
const KEY_OFFSET_HEIGHT: &str = "shadow.offsetHeight";
const KEY_BLUR_RADIUS: &str = "shadow.blurRadius";
const KEY_COLOR: &str = "shadow.color";

const CODER_KEY_OFFSET: &str = "NSShadowOffset";
const CODER_KEY_BLUR_RADIUS: &str = "NSShadowBlurRadius";
const CODER_KEY_COLOR: &str = "NSShadowColor";
const DEFAULT_COLOR_ALPHA: f64 = 1.0 / 3.0;
const HASH_MULTIPLIER: usize = 31;

/// Registers the `NSShadow` class and its `NSCopying` and `NSSecureCoding` methods.
pub fn register() {
    let shadow_class = define_class("NSShadow", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        shadow_class,
        &[("supportsSecureCoding", supports_secure_coding as usize)],
    );
    methods(
        shadow_class,
        &[
            ("init", init as usize),
            ("shadowOffset", shadow_offset as usize),
            ("setShadowOffset:", set_shadow_offset as usize),
            ("shadowBlurRadius", shadow_blur_radius as usize),
            ("setShadowBlurRadius:", set_shadow_blur_radius as usize),
            ("shadowColor", shadow_color as usize),
            ("setShadowColor:", set_shadow_color as usize),
            ("copyWithZone:", copy_with_zone as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

/// UIKit's new shadow is black at a third of full strength, so it shows without a colour set.
extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set_object(this, KEY_COLOR, default_color());
    this
}

extern "C" fn shadow_offset(this: Id, _: Sel) -> Size {
    Size {
        width: get_float(this, KEY_OFFSET_WIDTH, 0.0),
        height: get_float(this, KEY_OFFSET_HEIGHT, 0.0),
    }
}

extern "C" fn set_shadow_offset(this: Id, _: Sel, offset: Size) {
    set_float(this, KEY_OFFSET_WIDTH, offset.width);
    set_float(this, KEY_OFFSET_HEIGHT, offset.height);
}

extern "C" fn shadow_blur_radius(this: Id, _: Sel) -> f64 {
    get_float(this, KEY_BLUR_RADIUS, 0.0)
}

extern "C" fn set_shadow_blur_radius(this: Id, _: Sel, radius: f64) {
    set_float(this, KEY_BLUR_RADIUS, radius);
}

extern "C" fn shadow_color(this: Id, _: Sel) -> Id {
    get_id(this, KEY_COLOR)
}

extern "C" fn set_shadow_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, KEY_COLOR, color);
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named("NSShadow"));
    set_float(copy, KEY_OFFSET_WIDTH, get_float(this, KEY_OFFSET_WIDTH, 0.0));
    set_float(copy, KEY_OFFSET_HEIGHT, get_float(this, KEY_OFFSET_HEIGHT, 0.0));
    set_float(copy, KEY_BLUR_RADIUS, get_float(this, KEY_BLUR_RADIUS, 0.0));
    property_set_object(copy, KEY_COLOR, get_id(this, KEY_COLOR));
    copy
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if coder == 0 {
        return this;
    }
    let offset = decode_size(coder, CODER_KEY_OFFSET);
    set_float(this, KEY_OFFSET_WIDTH, offset.width);
    set_float(this, KEY_OFFSET_HEIGHT, offset.height);
    set_float(this, KEY_BLUR_RADIUS, decode_double(coder, CODER_KEY_BLUR_RADIUS));
    if runtime::responds(coder, "decodeObjectForKey:") {
        let color = runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(CODER_KEY_COLOR)]);
        property_set_object(this, KEY_COLOR, color);
    }
    this
}

extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let offset = shadow_offset(this, 0);
    encode_size(coder, offset, CODER_KEY_OFFSET);
    encode_double(coder, shadow_blur_radius(this, 0), CODER_KEY_BLUR_RADIUS);
    let color = shadow_color(this, 0);
    if color != 0 && runtime::responds(coder, "encodeObject:forKey:") {
        runtime::send(coder, "encodeObject:forKey:", &[color, string::make(CODER_KEY_COLOR)]);
    }
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !class_is(other, "NSShadow") {
        return false;
    }
    let left_offset = shadow_offset(this, 0);
    let right_offset = shadow_offset(other, 0);
    if left_offset != right_offset || shadow_blur_radius(this, 0) != shadow_blur_radius(other, 0) {
        return false;
    }
    let left_color = shadow_color(this, 0);
    let right_color = shadow_color(other, 0);
    if left_color == right_color {
        true
    } else if left_color == 0 || right_color == 0 {
        false
    } else {
        runtime::send(left_color, "isEqual:", &[right_color]) & 0xFF != 0
    }
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let offset = shadow_offset(this, 0);
    let blur = shadow_blur_radius(this, 0);
    let color = shadow_color(this, 0);
    let color_hash = if color != 0 {
        runtime::send(color, "hash", &[])
    } else {
        0
    };
    let mut combined = offset.width.to_bits() as usize;
    combined = combined
        .wrapping_mul(HASH_MULTIPLIER)
        .wrapping_add(offset.height.to_bits() as usize);
    combined = combined
        .wrapping_mul(HASH_MULTIPLIER)
        .wrapping_add(blur.to_bits() as usize);
    combined.wrapping_mul(HASH_MULTIPLIER).wrapping_add(color_hash)
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let offset = shadow_offset(this, 0);
    let blur = shadow_blur_radius(this, 0);
    let color = shadow_color(this, 0);
    let mut text = format!("NSShadow {{{}, {}}}", offset.width, offset.height);
    if blur != 0.0 {
        text.push_str(&format!(" blur = {blur}"));
    }
    let usual = default_color();
    if color != 0 && runtime::send(color, "isEqual:", &[usual]) & 0xFF == 0 {
        text.push_str(&format!(" color = {{{}}}", string::describe(color)));
    }
    string::hand_out(&text)
}

fn default_color() -> Id {
    let color_class = runtime::class_named("UIColor");
    let selector = runtime::sel("colorWithWhite:alpha:");
    match runtime::imp_for(color_class, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Class, Sel, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
            function(color_class, selector, 0.0, DEFAULT_COLOR_ALPHA)
        }
        None => 0,
    }
}

fn decode_size(coder: Id, key: &str) -> Size {
    let key_object = string::make(key);
    if runtime::responds(coder, "decodeCGSizeForKey:") {
        let selector = runtime::sel("decodeCGSizeForKey:");
        if let Some(implementation) = runtime::imp_for(coder, selector) {
            let function: extern "C" fn(Id, Sel, Id) -> Size = unsafe { std::mem::transmute(implementation) };
            return function(coder, selector, key_object);
        }
    }
    if runtime::responds(coder, "decodeObjectForKey:") {
        let value = runtime::send(coder, "decodeObjectForKey:", &[key_object]);
        if value != 0 && string::is_string(value) {
            let [width, height] = numbers(&string::get(value));
            return Size { width, height };
        }
        if value != 0 && runtime::responds(value, "CGSizeValue") {
            let selector = runtime::sel("CGSizeValue");
            if let Some(implementation) = runtime::imp_for(value, selector) {
                let function: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
                return function(value, selector);
            }
        }
    }
    Size::default()
}

fn encode_size(coder: Id, size: Size, key: &str) {
    let key_object = string::make(key);
    if runtime::responds(coder, "encodeCGSize:forKey:") {
        let selector = runtime::sel("encodeCGSize:forKey:");
        if let Some(implementation) = runtime::imp_for(coder, selector) {
            let function: extern "C" fn(Id, Sel, Size, Id) = unsafe { std::mem::transmute(implementation) };
            function(coder, selector, size, key_object);
            return;
        }
    }
    if runtime::responds(coder, "encodeObject:forKey:") {
        let text = string::make(&format!("{{{}, {}}}", size.width, size.height));
        runtime::send(coder, "encodeObject:forKey:", &[text, key_object]);
    }
}

fn decode_double(coder: Id, key: &str) -> f64 {
    if !runtime::responds(coder, "decodeDoubleForKey:") {
        return 0.0;
    }
    let selector = runtime::sel("decodeDoubleForKey:");
    match runtime::imp_for(coder, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(implementation) };
            function(coder, selector, string::make(key))
        }
        None => 0.0,
    }
}

fn encode_double(coder: Id, value: f64, key: &str) {
    if !runtime::responds(coder, "encodeDouble:forKey:") {
        return;
    }
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let function: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        function(coder, selector, value, string::make(key));
    }
}

/// A new shadow of this place (across, down), blur and color; without a color it keeps the usual one.
pub fn make_shadow(place: [f64; 2], blur: f64, color: Option<Id>) -> Id {
    let empty = runtime::send(runtime::class_named("NSShadow"), "alloc", &[]);
    let shadow = runtime::send(empty, "init", &[]);
    set_float(shadow, KEY_OFFSET_WIDTH, place[0]);
    set_float(shadow, KEY_OFFSET_HEIGHT, place[1]);
    set_float(shadow, KEY_BLUR_RADIUS, blur);
    if let Some(color) = color {
        property_set_object(shadow, KEY_COLOR, color);
    }
    shadow
}

/// Where a shadow lies (across, down), its blur and its color, which may be nil.
pub fn shadow_parts(shadow: Id) -> ([f64; 2], f64, Id) {
    let place = shadow_offset(shadow, 0);
    (
        [place.width, place.height],
        shadow_blur_radius(shadow, 0),
        shadow_color(shadow, 0),
    )
}
