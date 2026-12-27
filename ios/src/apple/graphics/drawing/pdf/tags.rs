//! The structure tags of `CGPDFContextBeginTag`.
//!
//! Used by `context`. Uses Foundation's dictionaries and strings.
//!
//! Main parts, in order: the tag types by number, their names in a file, and their properties.

use std::ffi::{c_char, CStr};

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;

/// `CGPDFTagType` values and the structure types they are written as.
const KINDS: [(i32, &CStr); 54] = [
    (100, c"Document"),
    (101, c"Part"),
    (102, c"Art"),
    (103, c"Sect"),
    (104, c"Div"),
    (105, c"BlockQuote"),
    (106, c"Caption"),
    (107, c"TOC"),
    (108, c"TOCI"),
    (109, c"Index"),
    (110, c"NonStruct"),
    (111, c"Private"),
    (200, c"P"),
    (201, c"H"),
    (202, c"H1"),
    (203, c"H2"),
    (204, c"H3"),
    (205, c"H4"),
    (206, c"H5"),
    (207, c"H6"),
    (300, c"L"),
    (301, c"LI"),
    (302, c"Lbl"),
    (303, c"LBody"),
    (400, c"Table"),
    (401, c"TR"),
    (402, c"TH"),
    (403, c"TD"),
    (404, c"THead"),
    (405, c"TBody"),
    (406, c"TFoot"),
    (500, c"Span"),
    (501, c"Quote"),
    (502, c"Note"),
    (503, c"Reference"),
    (504, c"BibEntry"),
    (505, c"Code"),
    (506, c"Link"),
    (507, c"Annot"),
    (600, c"Ruby"),
    (601, c"RB"),
    (602, c"RT"),
    (603, c"RP"),
    (604, c"Warichu"),
    (605, c"WT"),
    (606, c"WP"),
    (700, c"Figure"),
    (701, c"Formula"),
    (702, c"Form"),
    (800, c"Object"),
    (801, c"Sub"),
    (802, c"Em"),
    (803, c"Strong"),
    (804, c"Aside"),
];

fn kind(tag_type: i32) -> &'static CStr {
    let found = KINDS.iter().find(|(value, _)| *value == tag_type);
    found.map_or(c"NonStruct", |(_, name)| name)
}

pub(super) fn kind_name(tag_type: i32) -> &'static str {
    kind(tag_type).to_str().unwrap_or("NonStruct")
}

/// `CGPDFTagTypeGetName`.
pub(super) extern "C" fn tag_name(tag_type: i32) -> *const c_char {
    kind(tag_type).as_ptr()
}

/// The text entries of a tag's properties, by their keys in the file.
pub(super) fn texts_of(properties: Id) -> Vec<(&'static str, String)> {
    if properties == 0 || !collections::is_dictionary(properties) {
        return Vec::new();
    }
    ["T", "Alt", "ActualText", "Lang"]
        .into_iter()
        .filter_map(|key| {
            let value = collections::dictionary_named(properties, key);
            (value != 0 && string::is_string(value)).then(|| (key, string::get(value)))
        })
        .collect()
}
