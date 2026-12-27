//! `NSTextAttachment`, and `+[NSAttributedString attributedStringWithAttachment:]`.
//!
//! Used by `super::attributed::register`. Uses `super::{file_wrapper, string}`, `graphics::geometry`,
//! `screens::views`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making an attachment, its properties, and where it sits.
//!
//! An attachment is kept in the text (as U+FFFC with `NSAttachment`), but labels and text views do
//! not yet draw its picture.

use crate::apple::core_data::{file_wrapper, string};
use crate::apple::graphics::drawing::ui_image_png_representation;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::views::{image_info, image_points};
use crate::apple::services::file_kinds;
use crate::apple::shared::counted;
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
            ("description", description as usize),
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
object_property!(image, set_image, "attachmentImage");

extern "C" fn set_contents(this: Id, _: Sel, value: Id) {
    property_set_object(this, "attachmentContents", value);
}

extern "C" fn contents(this: Id, _: Sel) -> Id {
    stored(this, "attachmentContents")
}

/// The data set on the attachment, else that of its file.
fn any_contents(this: Id) -> Id {
    match (contents(this, 0), stored(this, "attachmentWrapper")) {
        (0, 0) => 0,
        (0, wrapper) if file_wrapper::is_folder(wrapper, 0) => 0,
        (0, wrapper) => file_wrapper::file_contents(wrapper, 0),
        (contents, _) => contents,
    }
}

extern "C" fn set_file_type(this: Id, _: Sel, value: Id) {
    property_set_object(this, "attachmentType", value);
}

/// The type set on the attachment, else that of files with its file's ending.
extern "C" fn file_type(this: Id, _: Sel) -> Id {
    let (kind, wrapper) = (stored(this, "attachmentType"), stored(this, "attachmentWrapper"));
    if kind != 0 || wrapper == 0 {
        return kind;
    }
    let name = file_wrapper::preferred_name(wrapper, 0);
    let name = if name == 0 { String::new() } else { string::get(name) };
    let kind = name
        .rsplit_once('.')
        .and_then(|(_, ending)| file_kinds::kind_of_ending(ending));
    kind.map_or(0, string::hand_out)
}

extern "C" fn set_file_wrapper(this: Id, _: Sel, value: Id) {
    property_set_object(this, "attachmentWrapper", value);
}

/// The file set on the attachment, else one made of its data or its picture.
extern "C" fn file_wrapper(this: Id, _: Sel) -> Id {
    let set = stored(this, "attachmentWrapper");
    if set != 0 {
        return set;
    }
    let kind = stored(this, "attachmentType");
    let kind = if kind == 0 { String::new() } else { string::get(kind) };
    let (contents, ending) = match (stored(this, "attachmentContents"), image(this, 0)) {
        (0, 0) => return 0,
        (0, picture) => (ui_image_png_representation(picture), "png"),
        (contents, _) => (contents, file_kinds::ending_of_kind(&kind).unwrap_or("")),
    };
    let name = match ending {
        "" => "Attachment".to_string(),
        ending => format!("Attachment.{ending}"),
    };
    let made = file_wrapper::make_file(contents, Some(&name));
    property_set_object(this, "attachmentWrapper", made);
    counted::release(made);
    made
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let wrapper = file_wrapper(this, 0);
    let name = if wrapper == 0 {
        0
    } else {
        file_wrapper::preferred_name(wrapper, 0)
    };
    let name = if name == 0 {
        String::new()
    } else {
        format!(" \"{}\"", string::get(name))
    };
    string::hand_out(&format!("<NSTextAttachment: {this:#x}>{name}"))
}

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
        0 => match any_contents(this) {
            0 => 0,
            data => runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[data]),
        },
        picture => picture,
    }
}

/// The picture an attachment shows when it has the room `bounds`, or 0.
pub(super) fn asked_picture(attachment: Id, bounds: Rect) -> Id {
    type Method = extern "C" fn(Id, Sel, Rect, Id, usize) -> Id;
    let selector = runtime::sel("imageForBounds:textContainer:characterIndex:");
    runtime::imp_for(attachment, selector).map_or(0, |imp| {
        let method: Method = unsafe { std::mem::transmute(imp) };
        method(attachment, selector, bounds, 0, 0)
    })
}

/// The room an attachment asks for in a line, its lower edge measured from the line the letters stand on.
pub(super) fn asked_bounds(attachment: Id) -> Rect {
    type Method = extern "C" fn(Id, Sel, Id, Rect, Point, usize) -> Rect;
    let selector = runtime::sel("attachmentBoundsForTextContainer:proposedLineFragment:glyphPosition:characterIndex:");
    match runtime::imp_for(attachment, selector) {
        Some(imp) => {
            let method: Method = unsafe { std::mem::transmute(imp) };
            method(attachment, selector, 0, Rect::default(), Point::default(), 0)
        }
        None => Rect::default(),
    }
}

/// Whether `attachment` leaves sizing to `NSTextAttachment`'s default bounds calculation with no explicit `bounds`.
pub(super) fn uses_default_bounds(attachment: Id) -> bool {
    let selector = runtime::sel("attachmentBoundsForTextContainer:proposedLineFragment:glyphPosition:characterIndex:");
    runtime::imp_for(attachment, selector) == Some(bounds_for as usize)
        && crate::apple::shared::asking::ask::<Rect>(attachment, "bounds") == Rect::default()
}

/// The bounds set on the attachment, else its picture's size on the baseline.
extern "C" fn bounds_for(this: Id, selector: Sel, _container: Id, _line: Rect, _glyph: Point, _index: usize) -> Rect {
    let own = bounds(this, selector);
    if own != Rect::default() {
        return own;
    }
    match image_for(this, selector, own, 0, 0) {
        0 => own,
        picture => {
            let baseline = image_info(picture).and_then(|info| info.baseline).unwrap_or(0.0);
            Rect {
                origin: Point { x: 0.0, y: -baseline },
                size: image_points(picture),
            }
        }
    }
}
