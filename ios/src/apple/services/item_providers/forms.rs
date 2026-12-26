//! The forms Apple's own objects take when they are handed over: text, links, pictures, colors and activities.
//!
//! Used by `super::register`; a provider asks these calls, and a game may too.
//! Uses `core_data::{plist, string, data}`, and the pictures of `graphics::drawing`.
//!
//! Main parts, in order: the lists of forms, `register`, writing, reading, and the parts both share.

use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{ui_image_jpeg_representation, ui_image_png_representation};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const UTF8_TEXT: &str = "public.utf8-plain-text";
const UTF16_TEXT: &str = "public.utf16-plain-text";
const UTF16_OUTSIDE_TEXT: &str = "public.utf16-external-plain-text";
const PLAIN_TEXT: &str = "public.plain-text";
const LINK: &str = "public.url";
const PNG: &str = "public.png";
const JPEG: &str = "public.jpeg";
const PACKED_DOCUMENT: &str = "com.apple.flat-rtfd";
const DOCUMENT_FOLDER: &str = "com.apple.rtfd";
const RICH_TEXT: &str = "public.rtf";
const WEB_PAGE: &str = "public.html";
const OWN_TEXT: &str = "com.apple.uikit.attributedstring";
const OWN_PICTURE: &str = "com.apple.uikit.image";
const OWN_COLOR: &str = "com.apple.uikit.color";
const OWN_ACTIVITY: &str = "com.apple.uikit.useractivity";
const JPEG_QUALITY: f64 = 1.0;
/// `NSUTF8StringEncoding`, `NSUnicodeStringEncoding`.
const UTF8: usize = 4;
const UTF16: usize = 10;

/// A class, the forms it writes, and the forms it reads, best first.
const FORMS: [(&str, &[&str], &[&str]); 6] = [
    (
        "NSString",
        &[UTF8_TEXT],
        &[UTF8_TEXT, UTF16_OUTSIDE_TEXT, UTF16_TEXT, PLAIN_TEXT, LINK],
    ),
    (
        "NSAttributedString",
        &[OWN_TEXT, DOCUMENT_FOLDER, PACKED_DOCUMENT, UTF8_TEXT],
        &[
            OWN_TEXT,
            DOCUMENT_FOLDER,
            PACKED_DOCUMENT,
            RICH_TEXT,
            WEB_PAGE,
            UTF8_TEXT,
            PLAIN_TEXT,
        ],
    ),
    ("NSURL", &[LINK], &[LINK]),
    (
        "UIImage",
        &[OWN_PICTURE, PNG, JPEG],
        &[
            OWN_PICTURE,
            "public.heic",
            PNG,
            "public.tiff",
            JPEG,
            "com.compuserve.gif",
            "com.microsoft.bmp",
            "com.microsoft.ico",
            "org.webmproject.webp",
        ],
    ),
    ("UIColor", &[OWN_COLOR], &[OWN_COLOR]),
    ("NSUserActivity", &[OWN_ACTIVITY], &[OWN_ACTIVITY]),
];

pub(super) fn register() {
    for (name, _, _) in FORMS {
        let class = runtime::class_named(name);
        class_methods(
            class,
            &[
                ("writableTypeIdentifiersForItemProvider", writable as usize),
                ("readableTypeIdentifiersForItemProvider", readable as usize),
                ("objectWithItemProviderData:typeIdentifier:error:", read as usize),
            ],
        );
        methods(
            class,
            &[(
                "loadDataWithTypeIdentifier:forItemProviderCompletionHandler:",
                write as usize,
            )],
        );
    }
}

/// The line of the list for a class or for the nearest class above it.
fn forms_of(class: Class) -> &'static (&'static str, &'static [&'static str], &'static [&'static str]) {
    let is_under = |name: &str| {
        let parent = runtime::class_named(name);
        runtime::send(class, "isSubclassOfClass:", &[parent]) & 0xFF != 0
    };
    FORMS.iter().find(|(name, _, _)| is_under(name)).unwrap_or(&FORMS[0])
}

fn text_list(texts: &[&str]) -> Id {
    let texts: Vec<Id> = texts.iter().map(|text| string::hand_out(text)).collect();
    collections::array_autoreleased(&texts)
}

extern "C" fn writable(class: Class, _: Sel) -> Id {
    text_list(forms_of(class).1)
}

extern "C" fn readable(class: Class, _: Sel) -> Id {
    text_list(forms_of(class).2)
}

// ----- Writing -----

/// Gives the block the object's data in one form, or nothing; there is no progress to follow.
extern "C" fn write(this: Id, _: Sel, kind: Id, block: usize) -> Id {
    let written = written(this, &string::get(kind));
    if let Some(done) = DoneBlock::new(block, &[]) {
        done.give(&[written, 0]);
    }
    0
}

fn written(object: Id, kind: &str) -> Id {
    match (forms_of(runtime::send(object, "class", &[])).0, kind) {
        ("NSString", _) => text_data(object),
        ("NSAttributedString", UTF8_TEXT) => text_data(runtime::send(object, "string", &[])),
        ("NSAttributedString", DOCUMENT_FOLDER | PACKED_DOCUMENT) => document_data(object),
        ("NSURL", _) => link_data(object),
        ("UIImage", PNG) => ui_image_png_representation(object),
        ("UIImage", JPEG) => ui_image_jpeg_representation(object, JPEG_QUALITY),
        ("NSUserActivity", _) => archived(activity_facts(object)),
        _ => archived(object),
    }
}

fn text_data(text: Id) -> Id {
    counted::autorelease(data::make(string::get(text).as_bytes()))
}

fn archived(object: Id) -> Id {
    let writer = runtime::class_named("NSKeyedArchiver");
    runtime::send(writer, "archivedDataWithRootObject:", &[object])
}

/// A link is saved as a short list: its text, the text of its base, and more facts.
fn link_data(link: Id) -> Id {
    let base = runtime::send(link, "baseURL", &[]);
    let base = match base {
        0 => String::new(),
        base => string::get(runtime::send(base, "absoluteString", &[])),
    };
    let text = string::get(runtime::send(link, "relativeString", &[]));
    let list = Value::Array(vec![Value::String(text), Value::String(base), Value::Dict(Vec::new())]);
    counted::autorelease(data::make(&plist::to_binary(&list)))
}

/// The styled text with its files, in one piece.
fn document_data(text: Id) -> Id {
    let length = runtime::send(text, "length", &[]);
    let facts = document_kind("NSRTFD");
    runtime::send(text, "dataFromRange:documentAttributes:error:", &[0, length, facts, 0])
}

fn document_kind(kind: &str) -> Id {
    let pair = (string::hand_out("DocumentType"), string::hand_out(kind));
    counted::autorelease(collections::dictionary_from(&[pair]))
}

const ACTIVITY_PARTS: [(&str, &str); 4] = [
    ("activityType", "setActivityType:"),
    ("title", "setTitle:"),
    ("userInfo", "setUserInfo:"),
    ("webpageURL", "setWebpageURL:"),
];

fn activity_facts(activity: Id) -> Id {
    let pairs: Vec<(Id, Id)> = ACTIVITY_PARTS
        .iter()
        .map(|(part, _)| (string::hand_out(part), runtime::send(activity, part, &[])))
        .filter(|&(_, value)| value != 0)
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

// ----- Reading -----

/// Makes an object from data in one form; nil and a reason when it can't be read.
extern "C" fn read(class: Class, _: Sel, bytes: Id, kind: Id, error: *mut Id) -> Id {
    let made = if bytes == 0 {
        0
    } else {
        made_from(class, bytes, &string::get(kind))
    };
    if made == 0 && !error.is_null() {
        let domain = string::hand_out("NSCocoaErrorDomain");
        // `NSCoderReadCorruptError`, as for an archive that can't be read.
        let arguments = [domain, 4864, 0];
        let made = runtime::send(
            runtime::class_named("NSError"),
            "errorWithDomain:code:userInfo:",
            &arguments,
        );
        unsafe { *error = made };
    }
    made
}

fn made_from(class: Class, bytes: Id, kind: &str) -> Id {
    match forms_of(class).0 {
        "NSString" if kind == LINK || kind == "public.file-url" => match link_from(bytes) {
            0 => 0,
            link => runtime::send(link, "absoluteString", &[]),
        },
        "NSString" => text_from(class, bytes, kind),
        "NSURL" => link_from(bytes),
        "NSAttributedString" => styled_text_from(class, bytes, kind),
        "UIImage" if kind != OWN_PICTURE => runtime::send(class, "imageWithData:", &[bytes]),
        "NSUserActivity" => activity_from(bytes),
        name => unarchived(name, bytes),
    }
}

/// Text in the encoding its kind says, or in the first one that fits.
fn text_from(class: Class, bytes: Id, kind: &str) -> Id {
    let encodings: &[usize] = match kind {
        UTF16_TEXT | UTF16_OUTSIDE_TEXT => &[UTF16],
        UTF8_TEXT => &[UTF8],
        _ if data::bytes(bytes).starts_with(b"bplist") => &[],
        _ => &[UTF8, UTF16],
    };
    encodings
        .iter()
        .map(|&encoding| {
            let made = runtime::send(class, "alloc", &[]);
            runtime::send(made, "initWithData:encoding:", &[bytes, encoding])
        })
        .find(|&made| made != 0)
        .map_or(0, counted::autorelease)
}

fn link_from(bytes: Id) -> Id {
    let class = runtime::class_named("NSURL");
    let raw = data::bytes(bytes);
    let with_text = |text: &str| match text {
        "" => 0,
        text => runtime::send(class, "URLWithString:", &[string::hand_out(text)]),
    };
    let Some(Value::Array(parts)) = raw.starts_with(b"bplist").then(|| plist::parse(&raw)).flatten() else {
        return with_text(String::from_utf8_lossy(&raw).trim());
    };
    let text = |place: usize| match parts.get(place) {
        Some(Value::String(text)) => text.as_str(),
        _ => "",
    };
    match with_text(text(1)) {
        0 => with_text(text(0)),
        base => runtime::send(
            class,
            "URLWithString:relativeToURL:",
            &[string::hand_out(text(0)), base],
        ),
    }
}

fn styled_text_from(class: Class, bytes: Id, kind: &str) -> Id {
    let document = match kind {
        OWN_TEXT => return unarchived("NSAttributedString", bytes),
        DOCUMENT_FOLDER | PACKED_DOCUMENT => "NSRTFD",
        RICH_TEXT => "NSRTF",
        WEB_PAGE => "NSHTML",
        _ => "NSPlainText",
    };
    let made = runtime::send(class, "alloc", &[]);
    let made = runtime::send(
        made,
        "initWithData:options:documentAttributes:error:",
        &[bytes, document_kind(document), 0, 0],
    );
    match made {
        0 => 0,
        made => counted::autorelease(made),
    }
}

fn unarchived(class: &str, bytes: Id) -> Id {
    let reader = runtime::class_named("NSKeyedUnarchiver");
    let arguments = [runtime::class_named(class), bytes, 0];
    runtime::send(reader, "unarchivedObjectOfClass:fromData:error:", &arguments)
}

fn activity_from(bytes: Id) -> Id {
    let reader = runtime::class_named("NSKeyedUnarchiver");
    let facts = runtime::send(reader, "unarchiveObjectWithData:", &[bytes]);
    if !collections::is_dictionary(facts) {
        return 0;
    }
    let kind = collections::dictionary_named(facts, "activityType");
    let made = runtime::send(runtime::class_named("NSUserActivity"), "alloc", &[]);
    let made = runtime::send(made, "initWithActivityType:", &[kind]);
    for (part, setter) in &ACTIVITY_PARTS[1..] {
        match collections::dictionary_named(facts, part) {
            0 => {}
            value => {
                runtime::send(made, setter, &[value]);
            }
        }
    }
    counted::autorelease(made)
}
