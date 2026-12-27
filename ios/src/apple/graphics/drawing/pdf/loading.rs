//! Reading all the objects of a PDF file: protected ones and those packed in object streams.
//!
//! Used by `document`. Uses `parser`, `filters` and `encryption`.
//!
//! Main parts, in order: `Loaded`, `load`, the trailer of files with a cross-reference stream,
//! and unpacking object streams.

use std::collections::HashMap;

use super::encryption::Security;
use super::filters::decode;
use super::parser::{
    dict_lookup, follow, parse_indirect_objects, parse_pdf_value, parse_trailer_dictionary, PdfObjectKey, PdfValue,
};

pub(super) struct Loaded {
    pub(super) objects: HashMap<PdfObjectKey, PdfValue>,
    pub(super) trailer: Vec<(String, PdfValue)>,
    pub(super) encrypted: bool,
    /// A protected file that the password did not open.
    pub(super) locked: bool,
    /// The `P` flags of a protected file, all set for others.
    pub(super) permissions: i32,
}

/// The objects of `bytes`, opened with `password` when the file is protected.
pub(super) fn load(bytes: &[u8], password: &[u8]) -> Loaded {
    let objects = parse_indirect_objects(bytes);
    let trailer = trailer_of(bytes, &objects);
    let mut loaded = Loaded {
        objects,
        trailer,
        encrypted: false,
        locked: false,
        permissions: -1,
    };
    let guard = dict_lookup(&loaded.trailer, "Encrypt").cloned();
    if let Some(guard) = guard {
        loaded.encrypted = true;
        let identifier = match dict_lookup(&loaded.trailer, "ID").map(|id| follow(id, &loaded.objects)) {
            Some(PdfValue::Array(items)) => match items.first().map(|item| follow(item, &loaded.objects)) {
                Some(PdfValue::String(bytes)) => bytes.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let security = match follow(&guard, &loaded.objects) {
            PdfValue::Dictionary(entries) => Security::read(entries, identifier, &loaded.objects),
            _ => None,
        };
        if let Some(security) = &security {
            loaded.permissions = security.permissions;
        }
        let Some(key) = security.and_then(|security| security.open(password)) else {
            loaded.locked = true;
            return loaded;
        };
        for (number, value) in &mut loaded.objects {
            // The dictionary that says how to decrypt is itself in the clear.
            if !matches!(guard, PdfValue::Reference(own, _) if own == number.0) {
                key.open_value(*number, value);
            }
        }
    }
    unpack(&mut loaded.objects);
    loaded
}

/// The `trailer`, or what the cross-reference streams of newer files say in its place.
fn trailer_of(bytes: &[u8], objects: &HashMap<PdfObjectKey, PdfValue>) -> Vec<(String, PdfValue)> {
    let mut trailer = parse_trailer_dictionary(bytes).unwrap_or_default();
    for value in objects.values() {
        let PdfValue::Stream { dictionary, .. } = value else {
            continue;
        };
        if !matches!(dict_lookup(dictionary, "Type"), Some(PdfValue::Name(name)) if name == "XRef") {
            continue;
        }
        for key in ["Root", "Info", "ID", "Encrypt"] {
            if dict_lookup(&trailer, key).is_none() {
                if let Some(value) = dict_lookup(dictionary, key) {
                    trailer.push((key.to_string(), value.clone()));
                }
            }
        }
    }
    trailer
}

/// Adds the objects that object streams hold; an object written on its own wins over them.
fn unpack(objects: &mut HashMap<PdfObjectKey, PdfValue>) {
    let mut packed = Vec::new();
    for value in objects.values() {
        let PdfValue::Stream { dictionary, bytes } = value else {
            continue;
        };
        if !matches!(dict_lookup(dictionary, "Type"), Some(PdfValue::Name(name)) if name == "ObjStm") {
            continue;
        }
        let number = |name: &str| match dict_lookup(dictionary, name).map(|value| follow(value, objects)) {
            Some(PdfValue::Integer(number)) => usize::try_from(*number).unwrap_or(0),
            _ => 0,
        };
        let (count, first) = (number("N"), number("First"));
        let plain = decode(dictionary, bytes, objects).bytes;
        let mut cursor = 0;
        let mut places = Vec::new();
        for _ in 0..count.min(plain.len()) {
            let mut next = || match parse_pdf_value(&plain, &mut cursor) {
                Some(PdfValue::Integer(number)) => u32::try_from(number).ok(),
                _ => None,
            };
            let (Some(object), Some(offset)) = (next(), next()) else {
                break;
            };
            places.push((object, offset as usize));
        }
        for (object, offset) in places {
            let mut at = first.saturating_add(offset);
            if at < plain.len() {
                if let Some(value) = parse_pdf_value(&plain, &mut at) {
                    packed.push(((object, 0), value));
                }
            }
        }
    }
    for (key, value) in packed {
        objects.entry(key).or_insert(value);
    }
}
