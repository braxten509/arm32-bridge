//! Handing a game's texts, links, pictures and files to the phone's own apps.
//!
//! Used by `activities` (the share sheet's "More…"), `document_interaction`, `phone_documents` and MessageUI's
//! screens (`services::unavailable::compose_phone`). Uses the phone service "share" (`IosSharing.kt`).
//!
//! The app copies the files it is given into a folder of its own that other apps may read from, so pictures and
//! data are first written to the game's `tmp`.
//!
//! Main parts, in order: whether there is a phone for it, what can be handed over, and the files made for it.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::{data, string};
use crate::apple::services::phone_services;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols;

pub const SERVICE: &str = "share";

/// Whether the phone's apps can be handed things; not on the PC.
pub fn on_phone() -> bool {
    phone_services::offers(SERVICE)
}

/// What a share consists of.
#[derive(Default)]
pub struct Parts {
    pub texts: Vec<String>,
    pub files: Vec<String>,
}

fn is_kind(object: Id, class: &str) -> bool {
    runtime::is_kind_of(object, runtime::class_named(class))
}

fn text(object: Id, message: &str) -> String {
    match runtime::send(object, message, &[]) {
        0 => String::new(),
        text => string::get(text),
    }
}

/// Writes bytes into a file the app can copy from, named `name`; `None` if it can't be written.
pub fn kept_file(name: &str, bytes: &[u8]) -> Option<String> {
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let folder = format!("{}/tmp/gamebridge-share/{number}", bundle::home());
    std::fs::create_dir_all(&folder).ok()?;
    let name = name.replace('/', "_");
    let file = format!("{folder}/{}", if name.is_empty() { "file" } else { &name });
    std::fs::write(&file, bytes).ok()?;
    Some(file)
}

/// A `UIImage` as the bytes of a PNG file.
pub fn picture_bytes(image: Id) -> Option<Vec<u8>> {
    let (address, _) = symbols::lookup("_UIImagePNGRepresentation")?;
    // SAFETY: `NSData *UIImagePNGRepresentation(UIImage *)`.
    let pack: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(address) };
    match pack(image) {
        0 => None,
        bytes => Some(data::bytes(bytes)),
    }
}

/// Sorts what a game shares into texts and files; what is neither is left out.
pub fn parts(items: &[Id]) -> Parts {
    let mut parts = Parts::default();
    for &item in items.iter().filter(|&&item| item != 0) {
        if string::is_string(item) {
            parts.texts.push(string::get(item));
        } else if is_kind(item, "NSAttributedString") {
            parts.texts.push(text(item, "string"));
        } else if is_kind(item, "NSURL") {
            if runtime::send(item, "isFileURL", &[]) & 0xFF != 0 {
                parts.files.push(text(item, "path"));
            } else {
                parts.texts.push(text(item, "absoluteString"));
            }
        } else if is_kind(item, "UIImage") {
            parts
                .files
                .extend(picture_bytes(item).and_then(|bytes| kept_file("image.png", &bytes)));
        } else if data::is_data(item) {
            parts.files.extend(kept_file("data", &data::bytes(item)));
        }
    }
    parts
}

/// The words of the "share" command: how many texts, the texts, then the files.
pub fn words(parts: &Parts) -> Vec<String> {
    let mut words = vec![parts.texts.len().to_string()];
    words.extend(parts.texts.iter().cloned());
    words.extend(parts.files.iter().cloned());
    words
}
