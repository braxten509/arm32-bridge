//! A PDF's outline as the dictionaries Core Graphics takes and gives.
//!
//! Used by `context` (`CGPDFContextSetOutline`) and `document` (`CGPDFDocumentGetOutline`). Uses
//! `writer` for the lines, `parser` for the file's values and Foundation's collections.
//!
//! Main parts, in order: `bookmark_of` for writing, then `read_outline` with its destinations.

use std::collections::HashMap;

use super::parser::{dict_lookup, follow, PdfObjectKey, PdfValue};
use super::writer::Bookmark;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// Outlines nest no deeper than this, and hold no more lines than this at one level.
const MOST_DEPTH: usize = 32;
const MOST_LINES: usize = 10_000;

fn entry(dictionary: Id, key: &str) -> Id {
    match dictionary != 0 && collections::is_dictionary(dictionary) {
        true => collections::dictionary_named(dictionary, key),
        false => 0,
    }
}

/// One number of the dictionary form of a rectangle.
fn number_entry(dictionary: Id, key: &str) -> Option<f64> {
    let value = entry(dictionary, key);
    (value != 0 && collections::is_number(value)).then(|| collections::number_as_f64(value))
}

/// The line, with the lines under it, that an outline dictionary describes.
pub(super) fn bookmark_of(dictionary: Id, depth: usize) -> Bookmark {
    let title = entry(dictionary, "Title");
    let destination = entry(dictionary, "Destination");
    let area = entry(dictionary, "DestinationRect");
    let area = match (number_entry(area, "X"), number_entry(area, "Y")) {
        (Some(x), Some(y)) => {
            let width = number_entry(area, "Width").unwrap_or(0.0);
            Some(Rect::new(x, y, width, number_entry(area, "Height").unwrap_or(0.0)))
        }
        _ => None,
    };
    let mut url = destination;
    if url != 0 && !collections::is_number(url) && !string::is_string(url) && runtime::responds(url, "absoluteString") {
        url = runtime::send(url, "absoluteString", &[]);
    }
    let page = (destination != 0 && collections::is_number(destination))
        .then(|| collections::number_as_f64(destination) as usize);
    let children = entry(dictionary, "Children");
    let count = match children != 0 && collections::is_array(children) && depth < MOST_DEPTH {
        true => runtime::send(children, "count", &[]).min(MOST_LINES),
        false => 0,
    };
    Bookmark {
        title: if title != 0 && string::is_string(title) {
            string::get(title)
        } else {
            String::new()
        },
        page,
        url: (url != 0 && string::is_string(url)).then(|| string::get(url)),
        area,
        children: (0..count)
            .map(|place| bookmark_of(runtime::send(children, "objectAtIndex:", &[place]), depth + 1))
            .collect(),
    }
}

/// A PDF text string: UTF-16 after its mark, else one byte a character.
fn text_of(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xFE, 0xFF]) {
        Some(units) => {
            let units: Vec<u16> = units
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        None => bytes.iter().map(|&byte| char::from(byte)).collect(),
    }
}

struct Reader<'a> {
    objects: &'a HashMap<PdfObjectKey, PdfValue>,
    catalog: &'a [(String, PdfValue)],
    /// The objects of the pages, in page order.
    pages: &'a [Option<PdfObjectKey>],
}

impl<'a> Reader<'a> {
    fn get(&self, entries: &'a [(String, PdfValue)], key: &str) -> &'a PdfValue {
        dict_lookup(entries, key).map_or(&PdfValue::Null, |value| follow(value, self.objects))
    }

    fn entries(&self, value: &'a PdfValue) -> &'a [(String, PdfValue)] {
        match follow(value, self.objects) {
            PdfValue::Dictionary(entries) => entries,
            _ => &[],
        }
    }

    /// The destination a name stands for, in `Dests` or the `Dests` name tree.
    fn named(&self, wanted: &[u8]) -> Option<&'a PdfValue> {
        let plain = self.entries(self.get(self.catalog, "Dests"));
        if let Some((_, value)) = plain.iter().find(|(key, _)| key.as_bytes() == wanted) {
            return Some(follow(value, self.objects));
        }
        let names = self.entries(self.get(self.catalog, "Names"));
        let mut nodes = vec![self.entries(self.get(names, "Dests"))];
        let mut seen = 0;
        while let Some(node) = nodes.pop() {
            seen += 1;
            if seen > MOST_LINES {
                break;
            }
            if let PdfValue::Array(pairs) = self.get(node, "Names") {
                let found = pairs
                    .chunks_exact(2)
                    .find(|pair| matches!(follow(&pair[0], self.objects), PdfValue::String(name) if name == wanted));
                if let Some(pair) = found {
                    return Some(follow(&pair[1], self.objects));
                }
            }
            if let PdfValue::Array(kids) = self.get(node, "Kids") {
                nodes.extend(kids.iter().map(|kid| self.entries(kid)));
            }
        }
        None
    }

    /// The page number (from 1) that a destination shows.
    fn page_of(&self, destination: &'a PdfValue) -> Option<usize> {
        let mut destination = follow(destination, self.objects);
        for _ in 0..2 {
            destination = match destination {
                PdfValue::Name(name) => self.named(name.as_bytes())?,
                PdfValue::String(name) => self.named(name)?,
                PdfValue::Dictionary(entries) => self.get(entries, "D"),
                _ => break,
            };
        }
        let PdfValue::Array(parts) = destination else {
            return None;
        };
        let PdfValue::Reference(number, generation) = parts.first()? else {
            return None;
        };
        let place = self
            .pages
            .iter()
            .position(|page| *page == Some((*number, *generation)))?;
        Some(place + 1)
    }

    /// The dictionaries of the lines from `first` on, as an array the caller owns; 0 for none.
    fn lines(&self, first: Option<&'a PdfValue>, depth: usize) -> Id {
        let mut made = Vec::new();
        let mut next = first;
        while let Some(value) = next.filter(|_| depth < MOST_DEPTH && made.len() < MOST_LINES) {
            let entries = self.entries(value);
            if entries.is_empty() {
                break;
            }
            made.push(self.line(entries, depth));
            next = dict_lookup(entries, "Next");
        }
        if made.is_empty() {
            return 0;
        }
        let array = collections::array_from(&made);
        made.into_iter().for_each(counted::release);
        array
    }

    fn line(&self, entries: &'a [(String, PdfValue)], depth: usize) -> Id {
        let mut pairs: Vec<(Id, Id)> = Vec::new();
        let mut put = |key: &str, value: Id| {
            if value != 0 {
                pairs.push((string::make(key), value));
            }
        };
        if let PdfValue::String(title) = self.get(entries, "Title") {
            put("Title", string::make(&text_of(title)));
        }
        let action = self.entries(self.get(entries, "A"));
        let destination = dict_lookup(entries, "Dest").or_else(|| dict_lookup(action, "D"));
        if let Some(page) = destination.and_then(|destination| self.page_of(destination)) {
            put("Destination", collections::number_int(page as i64));
        } else if let PdfValue::String(url) = self.get(action, "URI") {
            let text = string::make(&text_of(url));
            let made = runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text]);
            counted::release(text);
            put("Destination", counted::retain(made));
        }
        let children = self.lines(dict_lookup(entries, "First"), depth + 1);
        put("Children", children);
        let dictionary = collections::dictionary_from(&pairs);
        for (key, value) in pairs {
            counted::release(key);
            counted::release(value);
        }
        dictionary
    }
}

/// The outline of a file as `CGPDFDocumentGetOutline` gives it, owned by the caller; 0 if none.
pub(super) fn read_outline(
    catalog: &[(String, PdfValue)],
    objects: &HashMap<PdfObjectKey, PdfValue>,
    pages: &[Option<PdfObjectKey>],
) -> Id {
    let reader = Reader {
        objects,
        catalog,
        pages,
    };
    let root = reader.entries(reader.get(catalog, "Outlines"));
    let children = reader.lines(dict_lookup(root, "First"), 0);
    if children == 0 {
        return 0;
    }
    let key = string::make("Children");
    let outline = collections::dictionary_from(&[(key, children)]);
    counted::release(key);
    counted::release(children);
    outline
}
