//! `+[NSHTTPURLResponse localizedStringForStatusCode:]`: a few plain words for each HTTP answer.
//!
//! Used by `super::response::register`. Uses `crate::apple::core_data::string` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table of texts, and the method.

use crate::apple::core_data::string;
use crate::apple_objects::runtime::{Class, Id, Sel};

const TEXTS: &[(isize, &str)] = &[
    (200, "no error"),
    (201, "created"),
    (202, "accepted"),
    (203, "non-authoritative information"),
    (204, "no content"),
    (205, "reset content"),
    (206, "partial content"),
    (300, "multiple choices"),
    (301, "moved permanently"),
    (302, "found"),
    (303, "see other"),
    (304, "not modified"),
    (305, "needs proxy"),
    (307, "temporarily redirected"),
    (400, "bad request"),
    (401, "unauthorized"),
    (402, "payment required"),
    (403, "forbidden"),
    (404, "not found"),
    (405, "method not allowed"),
    (406, "unacceptable"),
    (407, "proxy authentication required"),
    (408, "request timed out"),
    (409, "conflict"),
    (410, "no longer exists"),
    (411, "length required"),
    (412, "precondition failed"),
    (413, "request too large"),
    (414, "requested URL too long"),
    (415, "unsupported media type"),
    (416, "requested range not satisfiable"),
    (417, "expectation failed"),
    (500, "internal server error"),
    (501, "unimplemented"),
    (502, "bad gateway"),
    (503, "service unavailable"),
    (504, "gateway timed out"),
    (505, "unsupported version"),
];

/// A code that is not in the table is described by its group.
pub(super) extern "C" fn text_for_status(_: Class, _: Sel, code: isize) -> Id {
    let known = TEXTS.iter().find(|(known, _)| *known == code).map(|&(_, text)| text);
    string::make(known.unwrap_or(match code {
        100..=199 => "informational",
        200..=299 => "success",
        300..=399 => "redirected",
        400..=499 => "client error",
        _ => "server error",
    }))
}
