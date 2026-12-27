//! `NSAdaptiveImageGlyph` (Genmoji): inline HEIC image glyphs stored, archived, and drawn in text.
//!
//! Used by `super::attributed::register`, `super::attributed_archives`, and
//! `crate::apple::graphics::drawing::text::styles`. Implements `-initWithImageContent:`,
//! `-imageContent`, `-contentIdentifier`, `-contentDescription`, `+contentType`, `NSCopying`,
//! `NSSecureCoding`, and `+[NSAttributedString attributedStringWithAdaptiveImageGlyph:attributes:]`.
//!
//! Uses `super::{adaptive_image_heic, collections, data, string}`, `crate::apple::shared::{counted,
//! object, properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, public helpers (`adaptive_glyph_attribute_key`,
//! `image_for_glyph`), and Objective-C methods.

use std::sync::OnceLock;

use super::adaptive_image_heic::parse_heic_glyph_metadata;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;
const ADAPTIVE_GLYPH_UTI: &str = "com.apple.adaptive-image-glyph";
const ADAPTIVE_GLYPH_ATTRIBUTE: &str = "CTAdaptiveImageProvider";
const ATTACHMENT_CHARACTER: &str = "\u{FFFC}";

/// Persistent `NSString` key for `CTAdaptiveImageProvider` so text style lookups never re-allocate.
pub(crate) fn adaptive_glyph_attribute_key() -> Id {
    static KEY: OnceLock<Id> = OnceLock::new();
    *KEY.get_or_init(|| string::make(ADAPTIVE_GLYPH_ATTRIBUTE))
}

/// Registers `NSAdaptiveImageGlyph` and `+[NSAttributedString attributedStringWithAdaptiveImageGlyph:attributes:]`.
pub(super) fn register() {
    let class = define_class("NSAdaptiveImageGlyph", "NSObject", OBJECT_SIZE);
    class_methods(
        class,
        &[
            ("contentType", glyph_content_type as usize),
            ("supportsSecureCoding", stubs::return_true as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithImageContent:", glyph_init_with_content as usize),
            ("imageContent", glyph_image_content as usize),
            ("contentIdentifier", glyph_content_identifier as usize),
            ("contentDescription", glyph_content_description as usize),
            ("copyWithZone:", glyph_copy as usize),
            ("encodeWithCoder:", glyph_encode as usize),
            ("initWithCoder:", glyph_decode as usize),
            ("isEqual:", glyph_is_equal as usize),
            ("hash", glyph_hash as usize),
            ("description", glyph_description as usize),
        ],
    );
    class_methods(
        runtime::class_named("NSAttributedString"),
        &[(
            "attributedStringWithAdaptiveImageGlyph:attributes:",
            attributed_string_with_glyph as usize,
        )],
    );
}

/// Decodes a `UIImage` from an `NSAdaptiveImageGlyph`'s `imageContent` for text rendering.
pub(crate) fn image_for_glyph(glyph: Id) -> Id {
    if glyph == 0 {
        return 0;
    }
    let cached = property_get(glyph, "cachedImage").unwrap_or(0) as Id;
    if cached != 0 {
        return cached;
    }
    let content = glyph_image_content(glyph, 0);
    if content == 0 {
        return 0;
    }
    let image = runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[content]);
    if image != 0 {
        property_set_object(glyph, "cachedImage", image);
    }
    image
}

extern "C" fn glyph_content_type(_: Class, _: Sel) -> Id {
    let ut_type_class = runtime::class_named("UTType");
    if ut_type_class == 0 {
        return 0;
    }
    runtime::send(
        ut_type_class,
        "typeWithIdentifier:",
        &[string::hand_out(ADAPTIVE_GLYPH_UTI)],
    )
}

extern "C" fn glyph_init_with_content(this: Id, _: Sel, content: Id) -> Id {
    if content == 0 {
        counted::release(this);
        return 0;
    }
    let raw = data::bytes(content);
    let Some((identifier, description)) = parse_heic_glyph_metadata(&raw) else {
        counted::release(this);
        return 0;
    };
    let copied = data::make(&raw);
    property_set_object(this, "imageContent", copied);
    counted::release(copied);
    let identifier_object = string::make(&identifier);
    let description_object = string::make(&description);
    property_set_object(this, "contentIdentifier", identifier_object);
    property_set_object(this, "contentDescription", description_object);
    counted::release(identifier_object);
    counted::release(description_object);
    this
}

extern "C" fn glyph_image_content(this: Id, _: Sel) -> Id {
    property_get(this, "imageContent").unwrap_or(0) as Id
}

extern "C" fn glyph_content_identifier(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "contentIdentifier").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::hand_out("")
    }
}

extern "C" fn glyph_content_description(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "contentDescription").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::hand_out("")
    }
}

extern "C" fn glyph_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn glyph_encode(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let content = glyph_image_content(this, 0);
    if content != 0 {
        runtime::send(
            coder,
            "encodeObject:forKey:",
            &[content, string::hand_out("NSImageContent")],
        );
    }
    let identifier = glyph_content_identifier(this, 0);
    if identifier != 0 {
        runtime::send(
            coder,
            "encodeObject:forKey:",
            &[identifier, string::hand_out("NSContentIdentifier")],
        );
    }
    let description = glyph_content_description(this, 0);
    if description != 0 {
        runtime::send(
            coder,
            "encodeObject:forKey:",
            &[description, string::hand_out("NSContentDescription")],
        );
    }
}

extern "C" fn glyph_decode(this: Id, selector: Sel, coder: Id) -> Id {
    if coder == 0 {
        counted::release(this);
        return 0;
    }
    let content = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSData"), string::hand_out("NSImageContent")],
    );
    if content == 0 {
        counted::release(this);
        return 0;
    }
    let result = glyph_init_with_content(this, selector, content);
    if result == 0 {
        return 0;
    }
    let string_class = runtime::class_named("NSString");
    let identifier = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[string_class, string::hand_out("NSContentIdentifier")],
    );
    if identifier != 0 {
        property_set_object(result, "contentIdentifier", identifier);
    }
    let description = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[string_class, string::hand_out("NSContentDescription")],
    );
    if description != 0 {
        property_set_object(result, "contentDescription", description);
    }
    result
}

extern "C" fn glyph_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 {
        return false;
    }
    let glyph_class = runtime::class_named("NSAdaptiveImageGlyph");
    if runtime::send(other, "isKindOfClass:", &[glyph_class]) & 0xFF == 0 {
        return false;
    }
    let first = glyph_image_content(this, 0);
    let second = glyph_image_content(other, 0);
    if first == 0 || second == 0 {
        return first == second;
    }
    data::bytes(first) == data::bytes(second)
}

extern "C" fn glyph_hash(this: Id, _: Sel) -> usize {
    let content = glyph_image_content(this, 0);
    if content == 0 {
        return 0;
    }
    let mut hash: usize = 5381;
    for byte in data::bytes(content) {
        hash = hash.wrapping_mul(33).wrapping_add(usize::from(byte));
    }
    hash
}

extern "C" fn glyph_description(this: Id, _: Sel) -> Id {
    let identifier = string::get(glyph_content_identifier(this, 0));
    string::hand_out(&format!("<NSAdaptiveImageGlyph: {this:#x} id=\"{identifier}\">"))
}

extern "C" fn attributed_string_with_glyph(class: Class, _: Sel, glyph: Id, attributes: Id) -> Id {
    let mut pairs = if attributes == 0 {
        Vec::new()
    } else {
        collections::dictionary_pairs(attributes)
    };
    pairs.retain(|(key, _)| string::get(*key) != ADAPTIVE_GLYPH_ATTRIBUTE);
    if glyph != 0 {
        pairs.push((adaptive_glyph_attribute_key(), glyph));
    }
    let merged = collections::dictionary_from(&pairs);
    let text = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithString:attributes:",
        &[string::hand_out(ATTACHMENT_CHARACTER), merged],
    );
    counted::release(merged);
    counted::autorelease(text)
}
