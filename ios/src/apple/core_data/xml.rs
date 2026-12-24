//! `NSXMLParser`: event-driven XML parser delivering elements, attributes, and text to a delegate.
//!
//! Used by `crate::apple::register` to expose `NSXMLParser` to iPhone apps (such as cocos2d tile-map
//! loaders) and by callers needing parsed XML `Event` streams. Uses sibling `collections`, `data`,
//! and `string`, plus `apple::services::extras`, `apple::shared::{counted, object, properties}`,
//! `apple_objects::runtime`, and `loader::symbols`.
//!
//! The sibling `xml_push` (libxml2's push parser) uses `reference_character` and `windows_1252`.
//!
//! Main parts, in order: parser constants, `Event`, public `events` and `register`, entity/encoding
//! helpers, `NSXMLParser` Objective-C methods, and unit tests.

use super::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const MAX_ENTITY_LENGTH: usize = 12;
const DECLARATION_SCAN_LIMIT: usize = 200;
const XML_PARSE_ERROR_CODE: isize = 111;
const MAX_DIRECT_SEND_ARGUMENTS: usize = 4;

/// Windows-1252 mappings for bytes `0x80..=0x9F` (unused slots stay their own code points).
const WINDOWS_1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D,
    0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0x009D, 0x017E, 0x0178,
];

/// One thing met in the XML, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Start {
        name: String,
        attributes: Vec<(String, String)>,
    },
    Text(String),
    End(String),
}

/// The events of a whole document, or where (line) and why it is broken.
pub fn events(text: &str) -> Result<Vec<Event>, (usize, String)> {
    let mut output = Vec::new();
    read(text, &mut output).map(|()| output)
}

/// Registers the `NSXMLParser` class and its parsing, delegate, and error-reporting methods.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSXMLParser", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithData:", parser_init_with_data as usize),
            ("initWithContentsOfURL:", parser_init_with_url as usize),
            ("delegate", parser_delegate as usize),
            ("setDelegate:", parser_set_delegate as usize),
            ("setShouldProcessNamespaces:", parser_set_flag as usize),
            ("setShouldReportNamespacePrefixes:", parser_set_flag as usize),
            ("setShouldResolveExternalEntities:", parser_set_flag as usize),
            ("parse", parser_parse as usize),
            ("abortParsing", parser_abort as usize),
            ("parserError", parser_error as usize),
            ("lineNumber", parser_line as usize),
        ],
    );
}

/// Text with XML's entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#n;`, `&#xn;`) decoded.
fn decode(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(offset) = rest.find('&') {
        output.push_str(&rest[..offset]);
        rest = &rest[offset..];
        let Some(end) = rest.find(';').filter(|&end| end < MAX_ENTITY_LENGTH) else {
            output.push('&');
            rest = &rest[1..];
            continue;
        };
        match reference_character(&rest[1..end]) {
            Some(letter) => {
                output.push(letter);
                rest = &rest[end + 1..];
            }
            None => {
                output.push('&');
                rest = &rest[1..];
            }
        }
    }
    output.push_str(rest);
    output
}

/// The character of `&name;`: one of XML's five names, or `#n` or `#xn`.
pub(super) fn reference_character(name: &str) -> Option<char> {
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

/// Reads `text` into `output`; on a fault `output` keeps the events before it.
fn read(text: &str, output: &mut Vec<Event>) -> Result<(), (usize, String)> {
    let line_at = |position: usize| text[..position].matches('\n').count() + 1;
    let fail = |position: usize, reason: &str| Err((line_at(position), reason.to_string()));
    let mut open: Vec<String> = Vec::new();
    let mut seen_root = false;
    let mut position = 0;
    while position < text.len() {
        let rest = &text[position..];
        if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            let piece = &rest[..end];
            if !open.is_empty() {
                output.push(Event::Text(decode(piece)));
            } else if !piece.trim().is_empty() {
                return fail(position, "text outside the root element");
            }
            position += end;
            continue;
        }
        let skip_to = |marker: &str, from: usize| rest[from..].find(marker).map(|end| from + end + marker.len());
        if rest.starts_with("<?") {
            position += skip_to("?>", 2).ok_or((line_at(position), "unclosed <?".to_string()))?;
        } else if rest.starts_with("<!--") {
            position += skip_to("-->", 4).ok_or((line_at(position), "unclosed comment".to_string()))?;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest
                .find("]]>")
                .ok_or((line_at(position), "unclosed CDATA".to_string()))?;
            if open.is_empty() {
                return fail(position, "CDATA outside the root element");
            }
            output.push(Event::Text(rest[9..end].to_string()));
            position += end + 3;
        } else if rest.starts_with("<!") {
            // <!DOCTYPE ...> (with an internal subset in brackets).
            let end = match (rest.find('['), rest.find('>')) {
                (Some(open_bracket), Some(close)) if open_bracket < close => skip_to("]>", open_bracket),
                (_, Some(close)) => Some(close + 1),
                _ => None,
            };
            position += end.ok_or((line_at(position), "unclosed <!".to_string()))?;
        } else if let Some(closing) = rest.strip_prefix("</") {
            let end = closing
                .find('>')
                .ok_or((line_at(position), "unclosed end tag".to_string()))?;
            let name = closing[..end].trim();
            if open.pop().as_deref() != Some(name) {
                return fail(position, &format!("end tag </{name}> doesn't match"));
            }
            output.push(Event::End(name.to_string()));
            position += 2 + end + 1;
        } else {
            // <name attr="value" ...> or <name ... />
            let tag_end = {
                let mut quote = None;
                rest.char_indices().skip(1).find(|&(_, character)| match quote {
                    Some(open_quote) => {
                        if character == open_quote {
                            quote = None;
                        }
                        false
                    }
                    None if character == '"' || character == '\'' => {
                        quote = Some(character);
                        false
                    }
                    None => character == '>',
                })
            };
            let Some((end, _)) = tag_end else {
                return fail(position, "unclosed tag");
            };
            let inner = &rest[1..end];
            let (inner, empty) = match inner.strip_suffix('/') {
                Some(inner) => (inner, true),
                None => (inner, false),
            };
            let name_end = inner
                .find(|character: char| character.is_whitespace())
                .unwrap_or(inner.len());
            let name = &inner[..name_end];
            if name.is_empty() {
                return fail(position, "a tag without a name");
            }
            if open.is_empty() && seen_root {
                return fail(position, "a second root element");
            }
            let mut attributes = Vec::new();
            let mut remaining_attributes = inner[name_end..].trim_start();
            while !remaining_attributes.is_empty() {
                let Some(equals) = remaining_attributes.find('=') else {
                    return fail(position, "an attribute without a value");
                };
                let key = remaining_attributes[..equals].trim().to_string();
                let value_part = remaining_attributes[equals + 1..].trim_start();
                let Some(quote) = value_part
                    .chars()
                    .next()
                    .filter(|&character| character == '"' || character == '\'')
                else {
                    return fail(position, "an attribute value without quotes");
                };
                let Some(close) = value_part[1..].find(quote) else {
                    return fail(position, "an unclosed attribute value");
                };
                attributes.push((key, decode(&value_part[1..1 + close])));
                remaining_attributes = value_part[close + 2..].trim_start();
            }
            output.push(Event::Start {
                name: name.to_string(),
                attributes,
            });
            seen_root = true;
            if empty {
                output.push(Event::End(name.to_string()));
            } else {
                open.push(name.to_string());
            }
            position += end + 1;
        }
    }
    if let Some(name) = open.last() {
        return fail(text.len(), &format!("<{name}> is not closed"));
    }
    if !seen_root {
        return fail(text.len(), "no element");
    }
    Ok(())
}

/// Decodes raw XML bytes using a byte order mark, UTF-16 prefix, or XML encoding declaration.
fn document_text(bytes: &[u8]) -> String {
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
            crate::log!("NSXMLParser: encoding {other} not known, read as UTF-8");
            String::from_utf8_lossy(bytes).into_owned()
        }
    }
}

/// Converts one Windows-1252 byte to its Unicode scalar value.
pub(super) fn windows_1252(byte: u8) -> char {
    match byte {
        0x80..=0x9F => char::from_u32(WINDOWS_1252_HIGH[(byte - 0x80) as usize] as u32).unwrap_or('\u{FFFD}'),
        _ => byte as char,
    }
}

// ----- NSXMLParser { isa, ... }: the data and delegate kept as properties -----

fn get_id(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

extern "C" fn parser_init_with_data(this: Id, _: Sel, source_data: Id) -> Id {
    if source_data == 0 {
        return 0;
    }
    // The parser's own copy (+1, held for good: parsers are never freed).
    let copy = data::make(&data::bytes(source_data));
    property_set(this, "data", copy as u64);
    this
}

extern "C" fn parser_init_with_url(this: Id, selector: Sel, url: Id) -> Id {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    match (path != 0)
        .then(|| std::fs::read(string::get(path)))
        .and_then(Result::ok)
    {
        Some(file_bytes) => {
            let source_data = data::make(&file_bytes);
            let parser = parser_init_with_data(this, selector, source_data);
            counted::release(source_data);
            parser
        }
        None => 0,
    }
}

extern "C" fn parser_delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn parser_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn parser_set_flag(_this: Id, _: Sel, _value: u8) {}

extern "C" fn parser_error(this: Id, _: Sel) -> Id {
    get_id(this, "error")
}

extern "C" fn parser_line(this: Id, _: Sel) -> isize {
    property_get(this, "line").unwrap_or(0) as isize
}

extern "C" fn parser_abort(this: Id, _: Sel) {
    property_set(this, "aborted", 1);
}

fn tell(delegate: Id, name: &str, arguments: &[usize]) {
    if delegate == 0 || !runtime::responds(delegate, name) {
        return;
    }
    if arguments.len() <= MAX_DIRECT_SEND_ARGUMENTS {
        runtime::send(delegate, name, arguments);
        return;
    }
    // parser:didStartElement:namespaceURI:qualifiedName:attributes: takes five.
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(delegate, selector) {
        let handler: extern "C" fn(Id, Sel, usize, usize, usize, usize, usize) =
            unsafe { std::mem::transmute(implementation) };
        handler(
            delegate,
            selector,
            arguments[0],
            arguments[1],
            arguments[2],
            arguments[3],
            arguments[4],
        );
    }
}

/// Delivers parsed XML events to the delegate, returning `false` on error or `abortParsing`.
extern "C" fn parser_parse(this: Id, _: Sel) -> bool {
    let text = document_text(&data::bytes(get_id(this, "data")));
    let text = text.as_str();
    let delegate = get_id(this, "delegate");
    property_set(this, "aborted", 0);
    let stopped = |parser: Id| property_get(parser, "aborted") == Some(1);
    // The events before a fault are still told, as a streaming parser would.
    let mut parsed_events = Vec::new();
    let broken = read(text, &mut parsed_events).err();
    tell(delegate, "parserDidStartDocument:", &[this]);
    for event in parsed_events {
        if stopped(this) {
            return false;
        }
        match event {
            Event::Start { name, attributes } => {
                let pairs: Vec<(Id, Id)> = attributes
                    .iter()
                    .map(|(key, value)| (string::make(key), string::make(value)))
                    .collect();
                let attribute_dictionary = collections::dictionary_from(&pairs);
                tell(
                    delegate,
                    "parser:didStartElement:namespaceURI:qualifiedName:attributes:",
                    &[this, string::make(&name), 0, 0, attribute_dictionary],
                );
            }
            Event::Text(text) => tell(delegate, "parser:foundCharacters:", &[this, string::make(&text)]),
            Event::End(name) => tell(
                delegate,
                "parser:didEndElement:namespaceURI:qualifiedName:",
                &[this, string::make(&name), 0, 0],
            ),
        }
    }
    if stopped(this) {
        return false;
    }
    if let Some((line, reason)) = broken {
        crate::log!("NSXMLParser: the XML is broken at line {line}: {reason}");
        property_set(this, "line", line as u64);
        let error = extras::error("NSXMLParserErrorDomain", XML_PARSE_ERROR_CODE, &reason);
        counted::retain(error);
        property_set(this, "error", error as u64);
        tell(delegate, "parser:parseErrorOccurred:", &[this, error]);
        return false;
    }
    tell(delegate, "parserDidEndDocument:", &[this]);
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::apple_objects::runtime::lock;
    use crate::loader::run;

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
    /// CDATA in order; empty elements start and end; the declaration,
    /// comments and the DOCTYPE are skipped; broken XML says where.
    #[test]
    fn xml_is_read_into_events_in_order() {
        let text = "<?xml version=\"1.0\"?>\n<!DOCTYPE map>\n<!-- a map -->\n<map w='2' name=\"a &amp; b\">\n <tile gid=\"1\"/>\n <data>AB&lt;C<![CDATA[x<y]]></data>\n</map>\n";
        assert_eq!(
            events(text).unwrap(),
            [
                start("map", &[("w", "2"), ("name", "a & b")]),
                Event::Text("\n ".into()),
                start("tile", &[("gid", "1")]),
                Event::End("tile".into()),
                Event::Text("\n ".into()),
                start("data", &[]),
                Event::Text("AB<C".into()),
                Event::Text("x<y".into()),
                Event::End("data".into()),
                Event::Text("\n".into()),
                Event::End("map".into()),
            ]
        );
        assert_eq!(events("<a>&#65;&#x42;</a>").unwrap()[1], Event::Text("AB".into()));
        assert_eq!(events("<a>\n<b></a>").unwrap_err().0, 2, "a wrong end tag, on line 2");
        assert!(events("<a>").is_err(), "not closed");
        assert!(events("").is_err(), "no element");
    }

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// The parser tells its delegate each event (attributes as a
    /// dictionary), and parse answers whether the XML was whole; the
    /// delegate may stop it with abortParsing.
    #[test]
    fn the_parser_tells_its_delegate_what_it_reads() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        extern "C" fn started_document(_this: Id, selector: Sel, _parser: Id) {
            HEARD.lock().unwrap().push(lock().sel_name(selector));
        }
        extern "C" fn started(_this: Id, _: Sel, parser: Id, name: Id, _uri: Id, _qualified: Id, attributes: Id) {
            let pairs: Vec<String> = collections::dictionary_pairs(attributes)
                .into_iter()
                .map(|(key, value)| format!("{}={}", string::get(key), string::get(value)))
                .collect();
            let name = string::get(name);
            HEARD.lock().unwrap().push(format!("start {name} {}", pairs.join(",")));
            if name == "stop" {
                runtime::send(parser, "abortParsing", &[]);
            }
        }
        extern "C" fn found(_this: Id, _: Sel, _parser: Id, text: Id) {
            HEARD.lock().unwrap().push(format!("text {:?}", string::get(text)));
        }
        extern "C" fn ended(_this: Id, _: Sel, _parser: Id, name: Id, _uri: Id, _qualified: Id) {
            HEARD.lock().unwrap().push(format!("end {}", string::get(name)));
        }
        extern "C" fn failed(_this: Id, selector: Sel, _parser: Id, _error: Id) {
            HEARD.lock().unwrap().push(lock().sel_name(selector));
        }
        let class = define_class("XmlTestDelegate", "NSObject", OBJECT_INSTANCE_SIZE);
        methods(
            class,
            &[
                ("parserDidStartDocument:", started_document as usize),
                ("parserDidEndDocument:", started_document as usize),
                (
                    "parser:didStartElement:namespaceURI:qualifiedName:attributes:",
                    started as usize,
                ),
                ("parser:foundCharacters:", found as usize),
                ("parser:didEndElement:namespaceURI:qualifiedName:", ended as usize),
                ("parser:parseErrorOccurred:", failed as usize),
            ],
        );
        let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        let parse_bytes = |bytes: &[u8]| {
            let source_data = data::make(bytes);
            let parser = runtime::send(
                runtime::send(runtime::class_named("NSXMLParser"), "alloc", &[]),
                "initWithData:",
                &[source_data],
            );
            runtime::send(parser, "setDelegate:", &[delegate]);
            let whole = runtime::send(parser, "parse", &[]) & 0xFF != 0;
            (
                whole,
                std::mem::take(&mut *HEARD.lock().unwrap()),
                runtime::send(parser, "parserError", &[]),
            )
        };
        let parse = |text: &str| parse_bytes(text.as_bytes());
        let (whole, heard, error) = parse("<map w=\"2\"><tile gid=\"1\"/>hi</map>");
        assert!(whole && error == 0);
        assert_eq!(
            heard,
            [
                "parserDidStartDocument:",
                "start map w=2",
                "start tile gid=1",
                "end tile",
                "text \"hi\"",
                "end map",
                "parserDidEndDocument:"
            ]
        );
        let (whole, heard, error) = parse("<map><b></map>");
        assert!(!whole && error != 0);
        assert_eq!(heard.last().map(String::as_str), Some("parser:parseErrorOccurred:"));
        let (whole, heard, _) = parse("<map><stop/><after/></map>");
        assert!(!whole, "stopped by the delegate");
        assert_eq!(heard, ["parserDidStartDocument:", "start map ", "start stop "]);
        // Other encodings: UTF-16 by its byte order mark (either order), or
        // what the declaration names.
        let text = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><map name=\"café 🗺\">hi</map>";
        let little: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let big: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        let expected = [
            "parserDidStartDocument:",
            "start map name=café 🗺",
            "text \"hi\"",
            "end map",
            "parserDidEndDocument:",
        ];
        for bytes in [little, big] {
            let (whole, heard, _) = parse_bytes(&bytes);
            assert!(whole);
            assert_eq!(heard, expected);
        }
        let latin = b"<?xml version='1.0' encoding='ISO-8859-1'?><map name='caf\xe9'/>";
        let (whole, heard, _) = parse_bytes(latin);
        assert!(whole);
        assert_eq!(heard[1], "start map name=café");
        // Windows-1252 has its own letters where Latin-1 has control codes.
        let windows = b"<?xml version='1.0' encoding='windows-1252'?><map name='\x80\x91x\x92'/>";
        let (whole, heard, _) = parse_bytes(windows);
        assert!(whole);
        assert_eq!(heard[1], "start map name=€‘x’");
    }
}
