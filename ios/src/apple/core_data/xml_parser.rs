//! `NSXMLParser`: tells its delegate what an XML document holds, piece by piece.
//!
//! Used by `crate::apple::register` to expose `NSXMLParser` to iPhone apps (such as cocos2d tile-map
//! loaders). Uses `super::xml` for the reading, siblings `collections`, `data` and `string`,
//! `apple::services::extras` and `apple::shared::{counted, held, object, properties, stored_settings}`.
//!
//! Main parts, in order: `register`, the methods, `tell`, `NameSpaces` (which prefix stands for
//! what), `parser_parse` and telling one event, and unit tests.

use super::xml::{document_text, read, Event, Fault};
use super::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_setting, stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const MAX_DIRECT_SEND_ARGUMENTS: usize = 4;
/// Fewer bytes than this are no document at all.
const SHORTEST_DOCUMENT: usize = 4;
const STREAM_PIECE: usize = 4096;
/// What `-parserError` says of any fault; the delegate hears the exact one.
const PARSING_FAILED: isize = 111;
const INTERNAL_ERROR: isize = 1;
const STOPPED_BY_DELEGATE: isize = 512;
/// How a document names the prefixes it uses.
const PREFIX_ATTRIBUTE: &str = "xmlns";

/// Registers the `NSXMLParser` class and its parsing, delegate, and error-reporting methods.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSXMLParser", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithData:", parser_init_with_data as usize),
            ("initWithContentsOfURL:", parser_init_with_url as usize),
            ("initWithStream:", parser_init_with_stream as usize),
            ("parse", parser_parse as usize),
            ("abortParsing", parser_abort as usize),
            ("parserError", parser_error as usize),
            ("lineNumber", parser_line as usize),
            ("columnNumber", parser_column as usize),
        ],
    );
    stored_settings(
        class,
        &[
            ("delegate", Setting::Weak),
            ("shouldProcessNamespaces", Setting::Flag(false)),
            ("shouldReportNamespacePrefixes", Setting::Flag(false)),
            ("shouldResolveExternalEntities", Setting::Flag(false)),
            ("externalEntityResolvingPolicy", Setting::Integer(0)),
            ("publicID", Setting::Copied),
            ("systemID", Setting::Copied),
        ],
    );
}

fn get_id(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

fn is_set(this: Id, setting: &str) -> bool {
    stored_setting(this, setting).is_some_and(|value| value != 0)
}

fn keep_document(this: Id, bytes: &[u8]) -> Id {
    let copy = data::make(bytes);
    property_set_object(this, "data", copy);
    counted::release(copy);
    this
}

extern "C" fn parser_init_with_data(this: Id, _: Sel, source: Id) -> Id {
    if source == 0 {
        return 0;
    }
    keep_document(this, &data::bytes(source))
}

extern "C" fn parser_init_with_url(this: Id, selector: Sel, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let source = runtime::send(runtime::class_named("NSData"), "dataWithContentsOfURL:", &[url]);
    parser_init_with_data(this, selector, source)
}

extern "C" fn parser_init_with_stream(this: Id, _: Sel, stream: Id) -> Id {
    if stream == 0 {
        return 0;
    }
    runtime::send(stream, "open", &[]);
    let mut document = Vec::new();
    let mut piece = [0u8; STREAM_PIECE];
    loop {
        let count = runtime::send(stream, "read:maxLength:", &[piece.as_mut_ptr() as usize, STREAM_PIECE]) as isize;
        let Some(read) = usize::try_from(count).ok().filter(|&count| count > 0) else {
            break;
        };
        document.extend_from_slice(&piece[..read.min(STREAM_PIECE)]);
    }
    runtime::send(stream, "close", &[]);
    keep_document(this, &document)
}

extern "C" fn parser_error(this: Id, _: Sel) -> Id {
    get_id(this, "error")
}

extern "C" fn parser_line(this: Id, _: Sel) -> isize {
    property_get(this, "line").unwrap_or(0) as isize
}

/// Only the line is known; games show both in a message at most.
extern "C" fn parser_column(this: Id, _: Sel) -> isize {
    isize::from(property_get(this, "line").is_some())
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
    if let Some(implementation) = runtime::imp_to_tell(delegate, selector) {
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

/// A text for the delegate, which goes with the pool unless it is kept.
fn text_object(text: &str) -> Id {
    counted::autorelease(string::make(text))
}

/// Which prefix stands for which address, for the elements that are open.
#[derive(Default)]
struct NameSpaces {
    /// Per open element, the prefixes it names itself.
    open: Vec<Vec<(String, String)>>,
}

impl NameSpaces {
    fn enter(&mut self, attributes: &[(String, String)]) {
        let named = attributes.iter().filter_map(|(key, address)| {
            let prefix = key.strip_prefix(PREFIX_ATTRIBUTE)?;
            let prefix = if prefix.is_empty() {
                prefix
            } else {
                prefix.strip_prefix(':')?
            };
            Some((prefix.to_string(), address.clone()))
        });
        self.open.push(named.collect());
    }

    /// An element's own name and the address its prefix stands for; empty for none.
    fn split<'name>(&self, name: &'name str) -> (&'name str, &str) {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        let mut known = self.open.iter().rev().flatten();
        let address = known.find(|(named, _)| named == prefix);
        (local, address.map_or("", |(_, address)| address))
    }
}

/// Whether an attribute only names a prefix.
fn names_prefix(key: &str) -> bool {
    key.strip_prefix(PREFIX_ATTRIBUTE)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

/// One parse: the parser, whom it tells, and what the game asked for.
struct Telling {
    parser: Id,
    delegate: Id,
    splits_names: bool,
    tells_prefixes: bool,
    spaces: NameSpaces,
}

impl Telling {
    /// The three names both element messages give: own name, address, and the full name.
    fn names(&self, name: &str) -> [Id; 3] {
        if !self.splits_names {
            return [text_object(name), 0, 0];
        }
        let (local, address) = self.spaces.split(name);
        [text_object(local), text_object(address), text_object(name)]
    }

    fn start(&mut self, name: &str, attributes: &[(String, String)]) {
        if self.splits_names || self.tells_prefixes {
            self.spaces.enter(attributes);
        }
        if self.tells_prefixes {
            for (prefix, address) in self.spaces.open.last().into_iter().flatten() {
                let message = "parser:didStartMappingPrefix:toURI:";
                tell(
                    self.delegate,
                    message,
                    &[self.parser, text_object(prefix), text_object(address)],
                );
            }
        }
        let shown = attributes
            .iter()
            .filter(|(key, _)| !self.splits_names || !names_prefix(key));
        let pairs: Vec<(Id, Id)> = shown
            .map(|(key, value)| (text_object(key), text_object(value)))
            .collect();
        let table = counted::autorelease(collections::dictionary_from(&pairs));
        let [local, address, full] = self.names(name);
        tell(
            self.delegate,
            "parser:didStartElement:namespaceURI:qualifiedName:attributes:",
            &[self.parser, local, address, full, table],
        );
    }

    fn end(&mut self, name: &str) {
        let [local, address, full] = self.names(name);
        tell(
            self.delegate,
            "parser:didEndElement:namespaceURI:qualifiedName:",
            &[self.parser, local, address, full],
        );
        for (prefix, _) in self.spaces.open.pop().into_iter().flatten() {
            if self.tells_prefixes {
                let message = "parser:didEndMappingPrefix:";
                tell(self.delegate, message, &[self.parser, text_object(&prefix)]);
            }
        }
    }

    fn event(&mut self, event: &Event) {
        let (parser, delegate) = (self.parser, self.delegate);
        match event {
            Event::Start { name, attributes } => self.start(name, attributes),
            Event::End(name) => self.end(name),
            Event::Text(text) => tell(delegate, "parser:foundCharacters:", &[parser, text_object(text)]),
            // A delegate that does not want such data gets it as text.
            Event::Data(text) if runtime::responds(delegate, "parser:foundCDATA:") => {
                let bytes = counted::autorelease(data::make(text.as_bytes()));
                tell(delegate, "parser:foundCDATA:", &[parser, bytes]);
            }
            Event::Data(text) => tell(delegate, "parser:foundCharacters:", &[parser, text_object(text)]),
            Event::Comment(text) => tell(delegate, "parser:foundComment:", &[parser, text_object(text)]),
            Event::Instruction { target, data } => tell(
                delegate,
                "parser:foundProcessingInstructionWithTarget:data:",
                &[parser, text_object(target), text_object(data)],
            ),
        }
    }
}

fn set_error(this: Id, code: isize, reason: &str) -> Id {
    let error = extras::error("NSXMLParserErrorDomain", code, reason);
    property_set_object(this, "error", error);
    counted::release(error);
    error
}

/// Tells the delegate what the document holds; `false` when it is broken or `-abortParsing` was called.
extern "C" fn parser_parse(this: Id, _: Sel) -> bool {
    let source = data::bytes(get_id(this, "data"));
    if source.len() < SHORTEST_DOCUMENT {
        set_error(this, INTERNAL_ERROR, "There is no document.");
        return false;
    }
    let text = document_text(&source);
    let mut telling = Telling {
        parser: this,
        delegate: get_id(this, "delegate"),
        splits_names: is_set(this, "shouldProcessNamespaces"),
        tells_prefixes: is_set(this, "shouldReportNamespacePrefixes"),
        spaces: NameSpaces::default(),
    };
    property_set(this, "aborted", 0);
    property_set(this, "line", 1);
    let is_stopped = || {
        let stopped = property_get(this, "aborted") == Some(1);
        if stopped {
            set_error(this, STOPPED_BY_DELEGATE, "The delegate stopped it.");
        }
        stopped
    };
    // What was met before a fault is still told, as by a parser that reads on while it tells.
    let mut document = Vec::new();
    let broken = read(&text, &mut document).err();
    tell(telling.delegate, "parserDidStartDocument:", &[this]);
    for met in document {
        if is_stopped() {
            return false;
        }
        property_set(this, "line", met.line as u64);
        telling.event(&met.event);
    }
    if is_stopped() {
        return false;
    }
    if let Some(Fault { line, code, reason }) = broken {
        crate::log!("NSXMLParser: the XML is broken at line {line}: {reason}");
        property_set(this, "line", line as u64);
        let exact = counted::autorelease(extras::error("NSXMLParserErrorDomain", code, &reason));
        set_error(this, PARSING_FAILED, &reason);
        tell(telling.delegate, "parser:parseErrorOccurred:", &[this, exact]);
        return false;
    }
    tell(telling.delegate, "parserDidEndDocument:", &[this]);
    true
}

#[cfg(feature = "own_tests")]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::apple_objects::runtime::lock;
    use crate::loader::run;

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// The parser tells its delegate each event (attributes as a
    /// dictionary), and parse answers whether the XML was whole; the
    /// delegate may stop it with abortParsing.
    #[own_test]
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
