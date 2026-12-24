//! XML's rules over the pieces of a document: nesting, namespaces, references and the end.
//!
//! Used by `super`. Takes text from `super::input`, cuts it with `super::tokens` and tells
//! `super::callbacks` what it meets, one piece at a time. The name expansion rules, and which
//! faults still end the document, follow libxml2 2.9.
//!
//! Main parts, in order: error numbers, `Document`, its parsing loop, the end of the document,
//! tags, references and attribute values.

use std::collections::HashMap;

use super::callbacks::{Attribute, Listener, ERROR_LEVEL, NAMESPACE_DOMAIN, PARSER_DOMAIN, WARNING_LEVEL};
use super::input::{is_xml_character, Input};
use super::layout::{STATE_CONTENT, STATE_EPILOG, STATE_PROLOG};
use super::tokens::{self, is_space, Fault, Token};
use crate::apple::core_data::xml::reference_character;

/// `xmlParserErrors` numbers.
const DOCUMENT_EMPTY: i32 = 4;
const DOCUMENT_END: i32 = 5;
const INVALID_CHARACTER: i32 = 9;
const UNDECLARED_ENTITY: i32 = 26;
const UNDECLARED_ENTITY_WARNING: i32 = 27;
const ATTRIBUTE_REDEFINED: i32 = 42;
const MISPLACED_SECTION_END: i32 = 62;
const RESERVED_NAME: i32 = 64;
const NAME_REQUIRED: i32 = 68;
const TAG_MISMATCH: i32 = 76;
const UNDEFINED_NAMESPACE: i32 = 201;

/// The namespace the `xml:` prefix always has.
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
/// What libxml2 puts for `&` in a value while entities are not replaced.
const KEPT_AMPERSAND: &str = "&#38;";

struct Element {
    name: String,
    line: i32,
    /// How many namespace declarations were in force before this element.
    outer_bindings: usize,
}

pub(super) struct Document {
    input: Input,
    open: Vec<Element>,
    /// `(prefix, address)`, the default namespace with an empty prefix.
    bindings: Vec<(String, String)>,
    line: i32,
    column: i32,
    started: bool,
    /// Nothing has been read, so an XML declaration may come.
    at_start: bool,
    had_root: bool,
    external_subset: bool,
    entities: HashMap<String, String>,
}

impl Document {
    pub(super) fn new() -> Document {
        Document {
            input: Input::default(),
            open: Vec::new(),
            bindings: Vec::new(),
            line: 1,
            column: 1,
            started: false,
            at_start: true,
            had_root: false,
            external_subset: false,
            entities: HashMap::new(),
        }
    }

    pub(super) fn add_bytes(&mut self, bytes: &[u8]) {
        self.input.add_bytes(bytes);
    }

    /// Reads all that is whole; `complete` is `xmlParseChunk`'s `terminate`.
    pub(super) fn parse(&mut self, listener: &mut Listener, complete: bool) {
        self.input.decode(complete);
        let text = std::mem::take(&mut self.input.text);
        let mut position = 0;
        let mut fault = None;
        while position < text.len() && !listener.stopped() {
            match self.step(listener, &text[position..], complete) {
                Ok(Some(length)) => {
                    position += length;
                    self.at_start = false;
                }
                Ok(None) => break,
                Err(found) => {
                    fault = Some(found);
                    break;
                }
            }
        }
        self.input.text = text[position..].to_string();
        if !listener.stopped() {
            // The decoder's fault counts once the text before it has been read.
            let found = fault.or_else(|| {
                self.input.fault.clone().map(|decoder_fault| {
                    if self.had_root && self.open.is_empty() {
                        self.stray_content()
                    } else {
                        decoder_fault
                    }
                })
            });
            if let Some(found) = found {
                self.fail(listener, &found, complete);
            }
        }
        if complete && !listener.stopped() {
            self.finish(listener);
        }
    }

    /// `startDocument`, once.
    fn start(&mut self, listener: &Listener) {
        if !self.started {
            self.started = true;
            listener.start_document();
        }
    }

    fn fail(&mut self, listener: &mut Listener, fault: &Fault, complete: bool) {
        listener.fatal(fault);
        if fault.ends_document || complete {
            listener.end_document();
        }
    }

    /// The document is whole only with its root element closed and nothing left over.
    fn finish(&mut self, listener: &mut Listener) {
        let leftover = !self.input.text.is_empty() || self.input.holds_bytes();
        if !self.had_root && self.open.is_empty() {
            let (code, message) = if self.started {
                (DOCUMENT_EMPTY, "Start tag expected, '<' not found\n")
            } else {
                (DOCUMENT_EMPTY, "Document is empty\n")
            };
            listener.fatal(&Fault::new(code, message.into()));
        } else if !self.open.is_empty() || leftover {
            listener.fatal(&Fault::new(
                DOCUMENT_END,
                "Extra content at the end of the document\n".into(),
            ));
        }
        listener.end_document();
    }

    /// Handles the piece at the start of `rest`; gives its length, or nothing if unfinished.
    fn step(&mut self, listener: &mut Listener, rest: &str, complete: bool) -> Result<Option<usize>, Fault> {
        let outside = self.open.is_empty();
        if outside {
            let spaces = rest.len() - rest.trim_start_matches(is_space).len();
            if spaces > 0 {
                self.start(listener);
                self.advance(listener, &rest[..spaces]);
                return Ok(Some(spaces));
            }
            if !rest.starts_with('<') {
                self.start(listener);
                return Err(self.stray_content());
            }
        }
        let cut = tokens::next(rest, complete);
        if cut.is_err() {
            self.start(listener);
        }
        let Some((token, length)) = cut? else {
            return Ok(None);
        };
        // `startDocument` waits for the XML declaration, so that the game can ask about it.
        if !matches!(token, Token::Declaration { .. }) {
            self.start(listener);
        }
        // A start tag is told before its closing `>` or `/>` is passed.
        let closing = match &token {
            Token::StartTag { empty: true, .. } => 2,
            Token::StartTag { .. } => 1,
            _ => 0,
        };
        self.advance(listener, &rest[..length - closing]);
        match token {
            Token::Declaration {
                version,
                encoding,
                standalone,
            } => {
                if !self.at_start {
                    return Err(Fault::new(
                        RESERVED_NAME,
                        "XML declaration allowed only at the start of the document\n".into(),
                    ));
                }
                listener.declaration(version.as_deref(), encoding.as_deref(), standalone);
                listener.set_state(STATE_PROLOG);
                self.start(listener);
            }
            Token::Doctype {
                name,
                public_id,
                system_id,
                entities,
            } => {
                if !outside || self.had_root {
                    return Err(Fault::ending(NAME_REQUIRED, "StartTag: invalid element name\n".into()));
                }
                self.external_subset = public_id.is_some() || system_id.is_some();
                for (entity_name, raw_value) in entities {
                    let expanded = self.expand_entity_value(&raw_value)?;
                    self.entities.entry(entity_name).or_insert(expanded);
                }
                listener.doctype(&name, public_id.as_deref(), system_id.as_deref());
            }
            Token::Comment(value) => listener.comment(&value),
            Token::Instruction { target, data } => listener.instruction(&target, data.as_deref()),
            Token::RawSection(value) => {
                if outside {
                    return Err(self.stray_content());
                }
                listener.raw_section(&value);
            }
            Token::StartTag {
                name,
                attributes,
                empty,
            } => {
                if outside && self.had_root {
                    return Err(self.stray_content());
                }
                self.start_element(listener, &name, attributes)?;
                self.advance(listener, &rest[length - closing..length]);
                if empty {
                    self.end_element(listener);
                }
            }
            Token::EndTag(name) => {
                let Some(element) = self.open.last() else {
                    return Err(self.stray_content());
                };
                if element.name != name {
                    let message = format!(
                        "Opening and ending tag mismatch: {} line {} and {name}\n",
                        element.name, element.line
                    );
                    return Err(Fault::new(TAG_MISMATCH, message));
                }
                self.end_element(listener);
            }
            Token::Text(value) => {
                if value.contains("]]>") {
                    return Err(Fault::new(
                        MISPLACED_SECTION_END,
                        "Sequence ']]>' not allowed in content\n".into(),
                    ));
                }
                listener.characters(&value);
            }
            Token::Reference(name) => self.content_reference(listener, &name)?,
        }
        Ok(Some(length))
    }

    /// Something that may not stand outside the root element.
    fn stray_content(&self) -> Fault {
        if self.had_root {
            Fault::ending(DOCUMENT_END, "Extra content at the end of the document\n".into())
        } else {
            Fault::ending(DOCUMENT_EMPTY, "Start tag expected, '<' not found\n".into())
        }
    }

    fn advance(&mut self, listener: &Listener, passed: &str) {
        for character in passed.chars() {
            if character == '\n' {
                self.line += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
        }
        listener.set_position(self.line, self.column);
    }

    fn start_element(
        &mut self,
        listener: &mut Listener,
        name: &str,
        written: Vec<(String, String)>,
    ) -> Result<(), Fault> {
        let mut values: Vec<(String, String)> = Vec::with_capacity(written.len());
        for (key, value) in written {
            if values.iter().any(|(earlier, _)| *earlier == key) {
                return Err(redefined(&key));
            }
            let value = self.attribute_value(listener, &value)?;
            values.push((key, value));
        }
        let outer_bindings = self.bindings.len();
        for (key, value) in &values {
            let prefix = match key.as_str() {
                "xmlns" => "",
                _ => match key.strip_prefix("xmlns:") {
                    Some(prefix) => prefix,
                    None => continue,
                },
            };
            self.bindings.push((prefix.to_string(), value.clone()));
        }
        self.open.push(Element {
            name: name.to_string(),
            line: self.line,
            outer_bindings,
        });
        self.had_root = true;
        listener.set_state(STATE_CONTENT);
        if !listener.namespaced() {
            listener.start_element(name, &values);
            return Ok(());
        }
        let mut attributes: Vec<Attribute> = Vec::new();
        for (key, value) in &values {
            if key == "xmlns" || key.starts_with("xmlns:") {
                continue;
            }
            let (prefix, local_name) = split_name(key);
            let namespace = match prefix {
                Some(prefix) => self.namespace_of(listener, prefix, local_name, Some(name)),
                None => None,
            };
            if attributes.iter().any(|earlier| {
                earlier.local_name == local_name && earlier.namespace == namespace && namespace.is_some()
            }) {
                return Err(redefined(key));
            }
            attributes.push(Attribute {
                local_name: local_name.to_string(),
                prefix: prefix.map(str::to_string),
                namespace,
                value: value.clone(),
            });
        }
        let (prefix, local_name) = split_name(name);
        let namespace = self.element_namespace(prefix);
        if let (Some(prefix), None) = (prefix, &namespace) {
            self.namespace_of(listener, prefix, local_name, None);
        }
        let declared = self.bindings[outer_bindings..].to_vec();
        listener.start_element_namespace(local_name, prefix, namespace.as_deref(), &declared, &attributes);
        Ok(())
    }

    fn end_element(&mut self, listener: &mut Listener) {
        let Some(element) = self.open.pop() else { return };
        if listener.namespaced() {
            let (prefix, local_name) = split_name(&element.name);
            let namespace = self.element_namespace(prefix);
            listener.end_element_namespace(local_name, prefix, namespace.as_deref());
        } else {
            listener.end_element(&element.name);
        }
        self.bindings.truncate(element.outer_bindings);
        if self.open.is_empty() {
            listener.set_state(STATE_EPILOG);
        }
    }

    /// The address a prefix (none: the default) stands for here.
    fn element_namespace(&self, prefix: Option<&str>) -> Option<String> {
        if prefix == Some("xml") {
            return Some(XML_NAMESPACE.into());
        }
        let prefix = prefix.unwrap_or("");
        self.bindings
            .iter()
            .rev()
            .find(|(bound, _)| bound == prefix)
            .map(|(_, address)| address.clone())
            .filter(|address| !address.is_empty())
    }

    /// As `element_namespace`, reporting an unknown prefix (the parse goes on).
    fn namespace_of(
        &self,
        listener: &mut Listener,
        prefix: &str,
        local_name: &str,
        element: Option<&str>,
    ) -> Option<String> {
        let found = self.element_namespace(Some(prefix));
        if found.is_none() {
            let message = match element {
                Some(element) => {
                    format!("Namespace prefix {prefix} for {local_name} on {element} is not defined\n")
                }
                None => format!("Namespace prefix {prefix} on {local_name} is not defined\n"),
            };
            listener.report(NAMESPACE_DOMAIN, ERROR_LEVEL, UNDEFINED_NAMESPACE, &message);
        }
        found
    }

    /// A reference between tags, told as characters.
    fn content_reference(&mut self, listener: &mut Listener, name: &str) -> Result<(), Fault> {
        if let Some(character) = self.character_of(name)? {
            listener.characters(character.encode_utf8(&mut [0; 4]));
            return Ok(());
        }
        match listener.entity(name) {
            Some((content, predefined)) => {
                if predefined || listener.replaces_entities() || !listener.has_reference_callback() {
                    listener.characters(&content);
                } else {
                    listener.reference(name);
                }
            }
            None => match self.entities.get(name).cloned() {
                Some(content) => {
                    if listener.replaces_entities() || !listener.has_reference_callback() {
                        listener.characters(&content);
                    } else {
                        listener.reference(name);
                    }
                }
                None => {
                    self.undeclared(listener, name)?;
                    listener.reference(name);
                }
            },
        }
        Ok(())
    }

    /// Expands character references and predefined XML entities in an internal DOCTYPE entity value.
    fn expand_entity_value(&self, written: &str) -> Result<String, Fault> {
        let mut value = String::with_capacity(written.len());
        let mut rest = written;
        while let Some(start) = rest.find('&') {
            value.push_str(&rest[..start]);
            rest = &rest[start..];
            let Some((Token::Reference(name), length)) = tokens::next(rest, true)? else {
                break;
            };
            rest = &rest[length..];
            if let Some(character) = self.character_of(&name)? {
                value.push(character);
            } else if let Some(existing) = self.entities.get(&name) {
                value.push_str(existing);
            } else {
                value.push('&');
                value.push_str(&name);
                value.push(';');
            }
        }
        value.push_str(rest);
        Ok(value)
    }

    /// The character of `&#...;` or of XML's five names; nothing for another entity.
    fn character_of(&self, name: &str) -> Result<Option<char>, Fault> {
        let character = reference_character(name).filter(|&character| is_xml_character(character));
        if character.is_none() && name.starts_with('#') {
            return Err(Fault::new(
                INVALID_CHARACTER,
                "xmlParseCharRef: invalid xmlChar value\n".into(),
            ));
        }
        Ok(character)
    }

    /// An unknown entity: only a warning if an outside DTD might declare it.
    fn undeclared(&self, listener: &mut Listener, name: &str) -> Result<(), Fault> {
        let message = format!("Entity '{name}' not defined\n");
        if !self.external_subset {
            return Err(Fault::new(UNDECLARED_ENTITY, message));
        }
        listener.report(PARSER_DOMAIN, WARNING_LEVEL, UNDECLARED_ENTITY_WARNING, &message);
        Ok(())
    }

    /// A value as libxml2 gives it: white space becomes spaces and references are read.
    fn attribute_value(&self, listener: &mut Listener, written: &str) -> Result<String, Fault> {
        let mut value = String::with_capacity(written.len());
        let mut rest = written;
        while let Some(start) = rest.find('&') {
            value.extend(rest[..start].chars().map(spaced));
            rest = &rest[start..];
            let Some((Token::Reference(name), length)) = tokens::next(rest, true)? else {
                break;
            };
            rest = &rest[length..];
            let text = match self.character_of(&name)? {
                Some(character) => character.to_string(),
                None => match listener.entity(&name) {
                    Some((content, predefined)) if predefined || listener.replaces_entities() => content,
                    Some(_) => format!("&{name};"),
                    None => match self.entities.get(&name) {
                        Some(content) if listener.replaces_entities() => content.clone(),
                        Some(_) => format!("&{name};"),
                        None => {
                            self.undeclared(listener, &name)?;
                            String::new()
                        }
                    },
                },
            };
            if text == "&" && !listener.replaces_entities() {
                value.push_str(KEPT_AMPERSAND);
            } else {
                value.push_str(&text);
            }
        }
        value.extend(rest.chars().map(spaced));
        Ok(value)
    }
}

fn spaced(character: char) -> char {
    if is_space(character) {
        ' '
    } else {
        character
    }
}

/// `prefix:local`, as namespaces read a name.
fn split_name(name: &str) -> (Option<&str>, &str) {
    match name.split_once(':') {
        Some((prefix, local_name)) if !prefix.is_empty() && !local_name.is_empty() => (Some(prefix), local_name),
        _ => (None, name),
    }
}

fn redefined(name: &str) -> Fault {
    Fault::new(ATTRIBUTE_REDEFINED, format!("Attribute {name} redefined\n"))
}
