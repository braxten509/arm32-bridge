//! Reading a property list as Apple's public readers do, with Apple's words for what can't be read.
//!
//! Used by `super::serialization` and `core_data::core_foundation::property_lists`. Uses
//! `super::{binary, openstep, xml_format}` and `super::refusals`.
//!
//! Unlike `super::parse`, which keeps a stray word from passing for a settings file, this takes every
//! form Apple's takes: binary, then XML, then old-style text, which may be a single bare word.
//!
//! Main parts, in order: `value_read` and the reasons it gives for text that is none of the forms.

use super::refusals::Refusal;
use super::serialization::{BINARY_FORMAT, OPENSTEP_FORMAT, XML_FORMAT};
use super::xml_format::line_of;
use super::{binary, decode_text, openstep, xml_format, Value};

const NO_DATA: &str = "Cannot parse a NULL or zero-length data";
const NO_XML: &str = "No XML content found";
const NO_ENCODING: &str = "End of buffer while looking for encoding name";

/// The property list in `bytes` and the format it is written in.
pub(crate) fn value_read(bytes: &[u8]) -> Result<(Value, usize), Refusal> {
    if bytes.is_empty() {
        return Err(Refusal::reading(Some(NO_DATA.into())));
    }
    if bytes.starts_with(b"bplist00") {
        if let Some(value) = binary::parse_binary(bytes) {
            return Ok((value, BINARY_FORMAT));
        }
    }
    // What is no sound binary list is read as text.
    let text = decode_text(bytes);
    let head = text.trim_start();
    if ends_in_declaration(head) {
        return Err(Refusal::reading(Some(NO_ENCODING.into())));
    }
    let mut markup_failure = None;
    if is_markup(head) {
        match xml_format::read_xml(&text) {
            Ok(value) => return Ok((value, XML_FORMAT)),
            Err(failure) => markup_failure = Some(failure),
        }
    }
    if let Some(value) = openstep::parse_document(&text) {
        return Ok((value, OPENSTEP_FORMAT));
    }
    let line = line_of(&text, text.len() - head.len());
    Err(Refusal::reading(
        markup_failure.unwrap_or_else(|| old_style_failure(head, line)),
    ))
}

/// Whether the text is nothing but an XML declaration that names no encoding.
fn ends_in_declaration(head: &str) -> bool {
    let Some(rest) = head.strip_prefix("<?xml") else {
        return false;
    };
    let end = rest.find("?>").map_or(rest.len(), |at| at + 2);
    let (declaration, after) = rest.split_at(end);
    !declaration.contains("encoding") && after.trim().is_empty()
}

/// Whether the text opens a tag and closes one, so it is tried as XML before old-style data.
fn is_markup(head: &str) -> bool {
    head.starts_with('<') && head.contains('>')
}

/// Why `head`, which starts on `line` and is no XML, is no old-style property list either.
fn old_style_failure(head: &str, line: usize) -> Option<String> {
    if let Some(data) = head.strip_prefix('<') {
        if data.trim().is_empty() {
            return Some(NO_XML.into());
        }
        let line_at = |at| line + line_of(data, at) - 1;
        let wrong = data
            .char_indices()
            .take_while(|&(_, sign)| sign != '>')
            .find(|&(_, sign)| !sign.is_ascii_hexdigit() && !sign.is_whitespace());
        return match wrong {
            Some((at, _)) => Some(format!(
                "Malformed data byte group at line {}; invalid hex",
                line_at(at)
            )),
            None if !data.contains('>') => {
                let line = line_at(data.len());
                Some(format!("Expected terminating '>' for data at line {line}"))
            }
            None => None,
        };
    }
    let first = head.chars().next()?;
    Some(format!("Unexpected character {first} at line {line}"))
}
