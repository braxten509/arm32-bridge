//! `NSTextAttachment`, and `+[NSAttributedString attributedStringWithAttachment:]`.
//!
//! Used by `super::attributed::register`. Uses `super::string`, `graphics::geometry`,
//! `screens::views`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making an attachment, its properties, and where it sits.
//!
//! An attachment is kept in the text (as U+FFFC with `NSAttachment`), but labels and text views do
//! not yet draw its picture.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::views::image_points;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The character that stands for an attachment.
const ATTACHMENT_CHARACTER: &str = "\u{FFFC}";

/// Registers `NSTextAttachment` and the attributed string that carries one.
pub(super) fn register() {
    let class = define_class("NSTextAttachment", "NSObject", 8);
    class_methods(class, &[("textAttachmentWithImage:", with_image as usize)]);
    methods(
        class,
        &[
            ("initWithData:ofType:", init_with_data as usize),
            ("contents", contents as usize),
            ("setContents:", set_contents as usize),
            ("fileType", file_type as usize),
            ("setFileType:", set_file_type as usize),
            ("image", image as usize),
            ("setImage:", set_image as usize),
            ("fileWrapper", file_wrapper as usize),
            ("setFileWrapper:", set_file_wrapper as usize),
            ("bounds", bounds as usize),
            ("setBounds:", set_bounds as usize),
            ("imageForBounds:textContainer:characterIndex:", image_for as usize),
            (
                "attachmentBoundsForTextContainer:proposedLineFragment:glyphPosition:characterIndex:",
                bounds_for as usize,
            ),
        ],
    );
    class_methods(
        runtime::class_named("NSAttributedString"),
        &[("attributedStringWithAttachment:", string_with as usize)],
    );
}

extern "C" fn with_image(class: Class, _: Sel, picture: Id) -> Id {
    let this = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(this, "attachmentImage", picture);
    runtime::send(this, "autorelease", &[])
}

extern "C" fn init_with_data(this: Id, _: Sel, data: Id, kind: Id) -> Id {
    property_set_object(this, "attachmentContents", data);
    property_set_object(this, "attachmentType", kind);
    this
}

extern "C" fn string_with(class: Class, _: Sel, attachment: Id) -> Id {
    let attributes = runtime::send(
        runtime::class_named("NSDictionary"),
        "dictionaryWithObject:forKey:",
        &[attachment, string::make("NSAttachment")],
    );
    let text = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithString:attributes:",
        &[string::make(ATTACHMENT_CHARACTER), attributes],
    );
    runtime::send(text, "autorelease", &[])
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

macro_rules! object_property {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            stored(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            property_set_object(this, $key, value);
        }
    };
}
object_property!(contents, set_contents, "attachmentContents");
object_property!(file_type, set_file_type, "attachmentType");
object_property!(image, set_image, "attachmentImage");
object_property!(file_wrapper, set_file_wrapper, "attachmentWrapper");

extern "C" fn bounds(this: Id, _: Sel) -> Rect {
    match property_get(this, "attachmentBounds") {
        Some(rect) if rect != 0 => unsafe { *(rect as *const Rect) },
        _ => Rect::default(),
    }
}

extern "C" fn set_bounds(this: Id, _: Sel, rect: Rect) {
    let kept = crate::loader::symbols::leak(rect) as *const Rect as u64;
    crate::apple::shared::properties::property_set(this, "attachmentBounds", kept);
}

/// The picture set on the attachment, else one made from its contents.
extern "C" fn image_for(this: Id, selector: Sel, _bounds: Rect, _container: Id, _index: usize) -> Id {
    match image(this, selector) {
        0 => match contents(this, selector) {
            0 => 0,
            data => runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[data]),
        },
        picture => picture,
    }
}

/// The bounds set on the attachment, else its picture's size on the baseline.
extern "C" fn bounds_for(this: Id, selector: Sel, _container: Id, _line: Rect, _glyph: Point, _index: usize) -> Rect {
    let own = bounds(this, selector);
    if own != Rect::default() {
        return own;
    }
    match image_for(this, selector, own, 0, 0) {
        0 => own,
        picture => Rect {
            origin: Point::default(),
            size: image_points(picture),
        },
    }
}
