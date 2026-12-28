//! Reading an XML document into a list of what is met in it: elements, text, comments.
//!
//! Used by `super::xml_parser` (`NSXMLParser`). Uses nothing else of this
//! project.
//!
//! Main parts, in order: `Event`, `Met` and `Fault`, `read`, entities, `document_text` (the
//! encodings), and unit tests.

const MAX_ENTITY_LENGTH: usize = 12;
const DECLARATION_SCAN_LIMIT: usize = 200;

// Codes of `NSXMLParserErrorDomain`, which are libxml2's.
const NO_DOCUMENT: isize = 4;
const AFTER_THE_END: isize = 5;
const UNDECLARED_ENTITY: isize = 26;
const VALUE_WITHOUT_QUOTES: isize = 39;
const ATTRIBUTE_WITHOUT_VALUE: isize = 41;
const ATTRIBUTE_REDEFINED: isize = 42;
const COMMENT_NOT_FINISHED: isize = 45;
const INSTRUCTION_NOT_FINISHED: isize = 47;
const DATA_NOT_FINISHED: isize = 63;
const RESERVED_XML_NAME: isize = 64;
const NAME_MISSING: isize = 68;
const MARK_NOT_FINISHED: isize = 73;
const WRONG_END_TAG: isize = 76;
const ELEMENT_NOT_CLOSED: isize = 77;

/// Windows-1252 mappings for bytes `0x80..=0x9F` (unused slots stay their own code points).
const WINDOWS_1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D,
    0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0x009D, 0x017E, 0x0178,
];

/// One thing met in the XML, in order.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Event {
    Start {
        name: String,
        attributes: Vec<(String, String)>,
    },
    Text(String),
    /// `<![CDATA[...]]>`, which is text too.
    Data(String),
    Comment(String),
    Instruction {
        target: String,
        data: String,
    },
    End(String),
}

/// An event and the line it stands in, counted from 1.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Met {
    pub(super) line: usize,
    pub(super) event: Event,
}

/// Where and why a document is broken.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fault {
    pub(super) line: usize,
    pub(super) code: isize,
    pub(super) reason: String,
}

/// Text with XML's entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#n;`, `&#xn;`) decoded.
///
/// Rejects bare `&` (code 68) and undeclared named entities (code 26), returning any text decoded
/// before the fault so callers can emit it first.
fn decode_strict(text: &str) -> Result<String, (String, isize, String)> {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(offset) = rest.find('&') {
        output.push_str(&rest[..offset]);
        rest = &rest[offset..];
        let after_amp = &rest[1..];
        let Some(end) = after_amp.find(';') else {
            return Err((output, NAME_MISSING, "unterminated entity reference".to_string()));
        };
        let entity = &after_amp[..end];
        if entity.is_empty() || entity.contains(char::is_whitespace) || entity.len() >= MAX_ENTITY_LENGTH {
            return Err((output, NAME_MISSING, "invalid entity reference".to_string()));
        }
        match reference_character(entity) {
            Some(letter) => {
                output.push(letter);
                rest = &after_amp[end + 1..];
            }
            None => {
                let code = if entity.starts_with('#') {
                    NAME_MISSING
                } else {
                    UNDECLARED_ENTITY
                };
                return Err((output, code, format!("undeclared entity &{entity};")));
            }
        }
    }
    output.push_str(rest);
    Ok(output)
}

/// The character of `&name;`: one of XML's five names, or `#n` or `#xn`.
fn reference_character(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => name
            .strip_prefix("#x")
            .or_else(|| name.strip_prefix("#X"))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .or_else(|| name.strip_prefix('#').and_then(|decimal| decimal.parse().ok()))
            .and_then(char::from_u32),
    }
}

/// Reads `text` into `output`; on a fault `output` keeps what was met before it.
pub(super) fn read(text: &str, output: &mut Vec<Met>) -> Result<(), Fault> {
    let mut reader = Reader {
        text,
        position: 0,
        line: 1,
        open: Vec::new(),
        seen_root: false,
        output,
    };
    while reader.position < text.len() {
        reader.step()?;
    }
    if let Some(name) = reader.open.last() {
        return reader.fail(ELEMENT_NOT_CLOSED, &format!("<{name}> is not closed"));
    }
    if !reader.seen_root {
        return reader.fail(NO_DOCUMENT, "no element");
    }
    Ok(())
}

/// How far a document is read.
struct Reader<'all> {
    text: &'all str,
    position: usize,
    line: usize,
    /// The names of the elements that are not closed yet.
    open: Vec<String>,
    seen_root: bool,
    output: &'all mut Vec<Met>,
}

impl<'all> Reader<'all> {
    fn fail<T>(&self, code: isize, reason: &str) -> Result<T, Fault> {
        Err(Fault {
            line: self.line,
            code,
            reason: reason.to_string(),
        })
    }

    /// Goes on by `length` bytes.
    fn pass(&mut self, length: usize) {
        let passed = &self.text[self.position..self.position + length];
        self.line += passed.bytes().filter(|&byte| byte == b'\n').count();
        self.position += length;
    }

    fn met(&mut self, event: Event) {
        let line = self.line;
        self.output.push(Met { line, event });
    }

    /// Passes a piece that starts with `start` and ends with `end`, and gives what stands between.
    fn between(&mut self, start: &str, end: &str, code: isize) -> Result<&'all str, Fault> {
        let inner = &self.text[self.position + start.len()..];
        let Some(length) = inner.find(end) else {
            return self.fail(code, &format!("unclosed {start}"));
        };
        self.pass(start.len() + length + end.len());
        Ok(&inner[..length])
    }

    fn step(&mut self) -> Result<(), Fault> {
        let rest = &self.text[self.position..];
        if !rest.starts_with('<') {
            return self.text_piece(&rest[..rest.find('<').unwrap_or(rest.len())]);
        }
        if rest.starts_with("<?") {
            let start = self.position;
            let inner = self.between("<?", "?>", INSTRUCTION_NOT_FINISHED)?;
            let (target, data) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
            // The declaration is no instruction, and must sit at byte 0 of the document.
            if target.eq_ignore_ascii_case("xml") {
                if start != 0 {
                    return self.fail(
                        RESERVED_XML_NAME,
                        "XML declaration allowed only at the start of the document",
                    );
                }
                return Ok(());
            }
            self.met(Event::Instruction {
                target: target.to_string(),
                data: data.trim_start().to_string(),
            });
            return Ok(());
        }
        if rest.starts_with("<!--") {
            let inner = self.between("<!--", "-->", COMMENT_NOT_FINISHED)?;
            self.met(Event::Comment(inner.to_string()));
            return Ok(());
        }
        if rest.starts_with("<![CDATA[") {
            if self.open.is_empty() {
                return self.fail(self.outside(), "CDATA outside the root element");
            }
            let inner = self.between("<![CDATA[", "]]>", DATA_NOT_FINISHED)?;
            self.met(Event::Data(inner.to_string()));
            return Ok(());
        }
        if rest.starts_with("<!") {
            return self.document_type(rest);
        }
        if rest.starts_with("</") {
            let name = self.between("</", ">", MARK_NOT_FINISHED)?.trim();
            if self.open.pop().as_deref() != Some(name) {
                return self.fail(WRONG_END_TAG, &format!("end tag </{name}> doesn't match"));
            }
            self.met(Event::End(name.to_string()));
            return Ok(());
        }
        self.start_tag(rest)
    }

    /// The code for something that stands outside the root element.
    fn outside(&self) -> isize {
        if self.seen_root {
            AFTER_THE_END
        } else {
            NO_DOCUMENT
        }
    }

    fn text_piece(&mut self, piece: &str) -> Result<(), Fault> {
        if self.open.is_empty() && !piece.trim().is_empty() {
            return self.fail(self.outside(), "text outside the root element");
        }
        self.pass(piece.len());
        if !self.open.is_empty() {
            match decode_strict(piece) {
                Ok(decoded) => self.met(Event::Text(decoded)),
                Err((prefix, code, reason)) => {
                    if !prefix.is_empty() {
                        self.met(Event::Text(prefix));
                    }
                    return self.fail(code, &reason);
                }
            }
        }
        Ok(())
    }

    /// Passes `<!DOCTYPE ...>`, which may have a part in brackets.
    fn document_type(&mut self, rest: &str) -> Result<(), Fault> {
        let length = match (rest.find('['), rest.find('>')) {
            (Some(bracket), Some(close)) if bracket < close => rest[bracket..].find("]>").map(|end| bracket + end + 2),
            (_, Some(close)) => Some(close + 1),
            _ => None,
        };
        match length {
            Some(length) => self.pass(length),
            None => return self.fail(MARK_NOT_FINISHED, "unclosed <!"),
        }
        Ok(())
    }

    /// `<name attribute="value" ...>` or `<name ... />`.
    fn start_tag(&mut self, rest: &str) -> Result<(), Fault> {
        let Some(end) = tag_end(rest) else {
            return self.fail(MARK_NOT_FINISHED, "unclosed tag");
        };
        let inner = &rest[1..end];
        let (inner, is_empty) = inner.strip_suffix('/').map_or((inner, false), |inner| (inner, true));
        let name_end = inner.find(char::is_whitespace).unwrap_or(inner.len());
        let name = &inner[..name_end];
        if name.is_empty() {
            return self.fail(NAME_MISSING, "a tag without a name");
        }
        if self.open.is_empty() && self.seen_root {
            return self.fail(AFTER_THE_END, "a second root element");
        }
        let attributes = self.attributes(&inner[name_end..])?;
        self.pass(end + 1);
        self.seen_root = true;
        self.met(Event::Start {
            name: name.to_string(),
            attributes,
        });
        if is_empty {
            self.met(Event::End(name.to_string()));
        } else {
            self.open.push(name.to_string());
        }
        Ok(())
    }

    fn attributes(&self, text: &str) -> Result<Vec<(String, String)>, Fault> {
        let mut attributes = Vec::new();
        let mut rest = text.trim_start();
        while !rest.is_empty() {
            let Some((key, value)) = rest.split_once('=') else {
                return self.fail(ATTRIBUTE_WITHOUT_VALUE, "an attribute without a value");
            };
            let value = value.trim_start();
            let Some(quote) = value.chars().next().filter(|&letter| letter == '"' || letter == '\'') else {
                return self.fail(VALUE_WITHOUT_QUOTES, "an attribute value without quotes");
            };
            let Some((value, after)) = value[1..].split_once(quote) else {
                return self.fail(VALUE_WITHOUT_QUOTES, "an unclosed attribute value");
            };
            let key = key.trim().to_string();
            if attributes.iter().any(|(existing, _)| existing == &key) {
                return self.fail(ATTRIBUTE_REDEFINED, &format!("duplicate attribute {key}"));
            }
            let decoded = match decode_strict(value) {
                Ok(decoded) => decoded,
                Err((_, code, reason)) => return self.fail(code, &reason),
            };
            attributes.push((key, decoded));
            rest = after.trim_start();
        }
        Ok(attributes)
    }
}

/// Where the `>` of a start tag is; one inside quotes does not count.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    let found = rest.char_indices().skip(1).find(|&(_, letter)| match quote {
        Some(open) => {
            if letter == open {
                quote = None;
            }
            false
        }
        None if letter == '"' || letter == '\'' => {
            quote = Some(letter);
            false
        }
        None => letter == '>',
    });
    found.map(|(place, _)| place)
}

/// Decodes raw XML bytes using a byte order mark, UTF-16 prefix, or XML encoding declaration.
pub(super) fn document_text(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], big_endian: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| {
                if big_endian {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => return String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => return utf16(rest, false),
        [0xFE, 0xFF, rest @ ..] => return utf16(rest, true),
        [b'<', 0, b'?', 0, ..] => return utf16(bytes, false),
        [0, b'<', 0, b'?', ..] => return utf16(bytes, true),
        _ => {}
    }
    // The declaration is ASCII: <?xml version="1.0" encoding="..."?>
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(DECLARATION_SCAN_LIMIT)]).into_owned();
    let declared = head
        .strip_prefix("<?xml")
        .and_then(|rest| rest.split("?>").next())
        .and_then(|declaration| declaration.split("encoding").nth(1))
        .and_then(|after| after.trim_start().strip_prefix('=').map(str::trim_start))
        .and_then(|value| {
            let quote = value
                .chars()
                .next()
                .filter(|&quote_mark| quote_mark == '"' || quote_mark == '\'')?;
            value[1..].split(quote).next().map(str::to_ascii_lowercase)
        });
    match declared.as_deref() {
        None | Some("utf-8" | "utf8" | "us-ascii" | "ascii") => String::from_utf8_lossy(bytes).into_owned(),
        // Each byte is the character with its number.
        Some("iso-8859-1" | "latin1" | "iso_8859-1" | "iso-latin-1") => {
            bytes.iter().map(|&byte| byte as char).collect()
        }
        // The same, but 0x80-0x9F are letters and signs (euro, curly quotes, ...).
        Some("windows-1252" | "cp1252") => bytes.iter().map(|&byte| windows_1252(byte)).collect(),
        Some(other) => {
            crate::log!("XML: encoding {other} not known, read as UTF-8");
            String::from_utf8_lossy(bytes).into_owned()
        }
    }
}

/// Converts one Windows-1252 byte to its Unicode scalar value.
fn windows_1252(byte: u8) -> char {
    match byte {
        0x80..=0x9F => char::from_u32(WINDOWS_1252_HIGH[(byte - 0x80) as usize] as u32).unwrap_or('\u{FFFD}'),
        _ => byte as char,
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    fn events(text: &str) -> Result<Vec<Event>, Fault> {
        let mut output = Vec::new();
        read(text, &mut output)?;
        Ok(output.into_iter().map(|met| met.event).collect())
    }

    fn start(name: &str, attributes: &[(&str, &str)]) -> Event {
        Event::Start {
            name: name.into(),
            attributes: attributes
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        }
    }

    /// Elements, attributes (either quote, entities decoded), text and
    /// CDATA in order; empty elements start and end; the declaration and
    /// the DOCTYPE are skipped; broken XML says where.
    #[own_test]
    fn xml_is_read_into_events_in_order() {
        let text = "<?xml version=\"1.0\"?>\n<!DOCTYPE map>\n<!-- a map -->\n<map w='2' name=\"a &amp; b\">\n <tile gid=\"1\"/>\n <data>AB&lt;C<![CDATA[x<y]]></data>\n</map>\n";
        assert_eq!(
            events(text).unwrap(),
            [
                Event::Comment(" a map ".into()),
                start("map", &[("w", "2"), ("name", "a & b")]),
                Event::Text("\n ".into()),
                start("tile", &[("gid", "1")]),
                Event::End("tile".into()),
                Event::Text("\n ".into()),
                start("data", &[]),
                Event::Text("AB<C".into()),
                Event::Data("x<y".into()),
                Event::End("data".into()),
                Event::Text("\n".into()),
                Event::End("map".into()),
            ]
        );
        assert_eq!(events("<a>&#65;&#x42;</a>").unwrap()[1], Event::Text("AB".into()));
        assert_eq!(
            events("<a>\n<b></a>").unwrap_err().line,
            2,
            "a wrong end tag, on line 2"
        );
        assert!(events("<a>").is_err(), "not closed");
        assert!(events("").is_err(), "no element");
    }
}
