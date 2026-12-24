//! Cuts XML text into pieces (tags, text, references, comments and so on) as far as it is whole.
//!
//! Used by `super::document`, and `Fault` also by `super::input` and `super::callbacks`. A piece
//! that is not finished yet waits for more text; with no more to come it is a fault, with the
//! error number and message libxml2 gives.
//!
//! Main parts, in order: error numbers, `Fault`, `Token`, `next`, the readers of each kind of
//! piece, and names.

/// `xmlParserErrors` numbers.
const GREATER_THAN_REQUIRED: i32 = 73;
const NAME_REQUIRED: i32 = 68;
const SEMICOLON_MISSING: i32 = 23;
const ATTRIBUTE_NOT_STARTED: i32 = 39;
const ATTRIBUTE_NOT_FINISHED: i32 = 40;
const ATTRIBUTE_WITHOUT_VALUE: i32 = 41;
pub(super) const LESS_THAN_IN_ATTRIBUTE: i32 = 38;
const COMMENT_NOT_FINISHED: i32 = 45;
const INSTRUCTION_NOT_FINISHED: i32 = 47;
const DOCTYPE_NOT_FINISHED: i32 = 61;
const RAW_SECTION_NOT_FINISHED: i32 = 63;
const SPACE_REQUIRED: i32 = 65;
const HYPHEN_IN_COMMENT: i32 = 80;

/// The code points a name may start with (XML 1.0, fifth edition).
const NAME_START: [(u32, u32); 16] = [
    (0x3A, 0x3A),
    (0x41, 0x5A),
    (0x5F, 0x5F),
    (0x61, 0x7A),
    (0xC0, 0xD6),
    (0xD8, 0xF6),
    (0xF8, 0x2FF),
    (0x370, 0x37D),
    (0x37F, 0x1FFF),
    (0x200C, 0x200D),
    (0x2070, 0x218F),
    (0x2C00, 0x2FEF),
    (0x3001, 0xD7FF),
    (0xF900, 0xFDCF),
    (0xFDF0, 0xFFFD),
    (0x10000, 0xEFFFF),
];
/// What a name may also hold after its first character.
const NAME_REST: [(u32, u32); 6] = [
    (0x2D, 0x2E),
    (0x30, 0x39),
    (0xB7, 0xB7),
    (0x300, 0x36F),
    (0x203F, 0x2040),
    (0x200C, 0x200D),
];

/// A break of XML's rules.
#[derive(Clone)]
pub(super) struct Fault {
    pub code: i32,
    pub message: String,
    /// libxml2 gives up at once and still says the document ended.
    pub ends_document: bool,
}

pub(super) enum Token {
    Declaration {
        version: Option<String>,
        encoding: Option<String>,
        standalone: Option<bool>,
    },
    Doctype {
        name: String,
        public_id: Option<String>,
        system_id: Option<String>,
        entities: Vec<(String, String)>,
    },
    Comment(String),
    Instruction {
        target: String,
        data: Option<String>,
    },
    RawSection(String),
    /// Attribute values are as written, references and all.
    StartTag {
        name: String,
        attributes: Vec<(String, String)>,
        empty: bool,
    },
    EndTag(String),
    Text(String),
    /// What stands between `&` and `;`.
    Reference(String),
}

/// A token and how many bytes it took, or nothing while it is unfinished.
type Cut = Result<Option<(Token, usize)>, Fault>;

impl Fault {
    pub(super) fn new(code: i32, message: String) -> Fault {
        Fault {
            code,
            message,
            ends_document: false,
        }
    }

    pub(super) fn ending(code: i32, message: String) -> Fault {
        Fault {
            code,
            message,
            ends_document: true,
        }
    }
}

/// The piece at the start of `text` (not empty); `complete` means no more text will come.
pub(super) fn next(text: &str, complete: bool) -> Cut {
    if let Some(rest) = text.strip_prefix('&') {
        return reference(rest, complete);
    }
    if !text.starts_with('<') {
        return Ok(match text.find(['<', '&']) {
            Some(end) => Some((Token::Text(text[..end].into()), end)),
            None => complete.then(|| (Token::Text(text.into()), text.len())),
        });
    }
    if text.starts_with("<!--") {
        return comment(text, complete);
    }
    if text.starts_with("<![CDATA[") {
        return raw_section(text, complete);
    }
    if text.starts_with("<!DOCTYPE") {
        return doctype(text, complete);
    }
    if ["<!--", "<![CDATA[", "<!DOCTYPE"]
        .iter()
        .any(|opening| opening.starts_with(text))
        && !complete
    {
        return Ok(None);
    }
    if text.starts_with("<?") {
        return instruction(text, complete);
    }
    if text.starts_with("</") {
        return end_tag(text, complete);
    }
    match text[1..].chars().next() {
        Some(first) if is_name_start(first) => start_tag(text, complete),
        None if !complete => Ok(None),
        _ => Err(Fault::ending(NAME_REQUIRED, "StartTag: invalid element name\n".into())),
    }
}

/// An unfinished piece: waited for, or a fault when nothing more will come.
fn unfinished(complete: bool, code: i32, message: &str) -> Cut {
    if complete {
        Err(Fault::new(code, message.into()))
    } else {
        Ok(None)
    }
}

/// How many bytes of `text` are a name.
pub(super) fn name_length(text: &str) -> usize {
    if !text.starts_with(is_name_start) {
        return 0;
    }
    text.find(|character| !is_name_character(character))
        .unwrap_or(text.len())
}

fn is_name_start(character: char) -> bool {
    in_ranges(&NAME_START, character)
}

fn is_name_character(character: char) -> bool {
    is_name_start(character) || in_ranges(&NAME_REST, character)
}

fn in_ranges(ranges: &[(u32, u32)], character: char) -> bool {
    let code = u32::from(character);
    ranges.iter().any(|&(first, last)| (first..=last).contains(&code))
}

/// XML's white space.
pub(super) fn is_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r')
}

/// `rest` is what follows the `&`.
fn reference(rest: &str, complete: bool) -> Cut {
    let number = rest.starts_with('#');
    let length = if number {
        1 + rest[1..]
            .find(|character: char| !character.is_ascii_alphanumeric())
            .unwrap_or(rest.len() - 1)
    } else {
        name_length(rest)
    };
    let missing_name = || Fault::new(NAME_REQUIRED, "xmlParseEntityRef: no name\n".into());
    match rest[length..].chars().next() {
        Some(';') if length > usize::from(number) => Ok(Some((Token::Reference(rest[..length].into()), length + 2))),
        None if !complete => Ok(None),
        _ if length == 0 => Err(missing_name()),
        _ => Err(Fault::new(SEMICOLON_MISSING, "EntityRef: expecting ';'\n".into())),
    }
}

fn comment(text: &str, complete: bool) -> Cut {
    let Some(end) = text[4..].find("--").map(|end| end + 4) else {
        return unfinished(complete, COMMENT_NOT_FINISHED, "Comment not terminated\n");
    };
    match text.as_bytes().get(end + 2) {
        Some(b'>') => Ok(Some((Token::Comment(text[4..end].into()), end + 3))),
        None => unfinished(complete, COMMENT_NOT_FINISHED, "Comment not terminated\n"),
        Some(_) => Err(Fault::new(HYPHEN_IN_COMMENT, "Double hyphen within comment\n".into())),
    }
}

fn raw_section(text: &str, complete: bool) -> Cut {
    const OPENING: usize = "<![CDATA[".len();
    match text.find("]]>") {
        Some(end) => Ok(Some((Token::RawSection(text[OPENING..end].into()), end + 3))),
        None => unfinished(complete, RAW_SECTION_NOT_FINISHED, "CData section not finished\n"),
    }
}

/// `<?target data?>`, of which `<?xml ...?>` is the XML declaration.
fn instruction(text: &str, complete: bool) -> Cut {
    let Some(end) = text[2..].find("?>").map(|end| end + 2) else {
        return unfinished(complete, INSTRUCTION_NOT_FINISHED, "PI not terminated\n");
    };
    let inner = &text[2..end];
    let length = name_length(inner);
    let after = &inner[length..];
    if length == 0 || (!after.is_empty() && !after.starts_with(is_space)) {
        return Err(Fault::new(NAME_REQUIRED, "xmlParsePI : no target name\n".into()));
    }
    let data = after.trim_start_matches(is_space);
    let token = if inner[..length].eq_ignore_ascii_case("xml") {
        let pairs = attributes(data)?;
        let value = |key: &str| {
            pairs
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };
        Token::Declaration {
            version: value("version"),
            encoding: value("encoding"),
            standalone: value("standalone").map(|answer| answer == "yes"),
        }
    } else {
        Token::Instruction {
            target: inner[..length].into(),
            data: (!data.is_empty()).then(|| data.into()),
        }
    };
    Ok(Some((token, end + 2)))
}

/// `<!DOCTYPE name SYSTEM "..." [subset]>`: collects internal general entities from `subset`.
fn doctype(text: &str, complete: bool) -> Cut {
    const OPENING: usize = "<!DOCTYPE".len();
    let mut quote = None;
    let mut depth = 0usize;
    let mut comment = false;
    let mut subset_start = None;
    let mut subset_end = None;
    for (index, character) in text.char_indices().skip(OPENING) {
        if comment {
            comment = !(character == '>' && text[..index].ends_with("--"));
        } else if let Some(mark) = quote {
            if character == mark {
                quote = None;
            }
        } else {
            match character {
                '"' | '\'' => quote = Some(character),
                '<' if text[index..].starts_with("<!--") => comment = true,
                '[' => {
                    depth += 1;
                    subset_start.get_or_insert(index);
                }
                ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && subset_start.is_some() && subset_end.is_none() {
                        subset_end = Some(index);
                    }
                }
                '>' if depth == 0 => {
                    let header = &text[OPENING..subset_start.unwrap_or(index)];
                    let entities = match (subset_start, subset_end) {
                        (Some(start), Some(end)) if end > start => internal_entities(&text[start + 1..end]),
                        _ => Vec::new(),
                    };
                    return Ok(Some((doctype_header(header, entities)?, index + 1)));
                }
                _ => {}
            }
        }
    }
    unfinished(complete, DOCTYPE_NOT_FINISHED, "DOCTYPE improperly terminated\n")
}

/// Extracts internal `<!ENTITY name "value">` declarations from a DOCTYPE subset.
fn internal_entities(subset: &str) -> Vec<(String, String)> {
    let mut entities = Vec::new();
    let mut rest = subset;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        if rest.starts_with("<!--") {
            match rest[4..].find("-->") {
                Some(end) => rest = &rest[4 + end + 3..],
                None => break,
            }
            continue;
        }
        if rest.starts_with("<?") {
            match rest[2..].find("?>") {
                Some(end) => rest = &rest[2 + end + 2..],
                None => break,
            }
            continue;
        }
        let after_declaration = rest.strip_prefix("<!ENTITY").filter(|tail| tail.starts_with(is_space));
        if let Some(tail) = after_declaration {
            let Some((declaration, remainder)) = split_declaration(tail) else {
                break;
            };
            if let Some(pair) = parse_internal_entity(declaration) {
                entities.push(pair);
            }
            rest = remainder;
            continue;
        }
        match split_declaration(&rest[1..]) {
            Some((_, remainder)) => rest = remainder,
            None => break,
        }
    }
    entities
}

/// Splits a markup declaration body up to its unquoted closing `>`.
fn split_declaration(text: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    for (index, character) in text.char_indices() {
        if let Some(mark) = quote {
            if character == mark {
                quote = None;
            }
        } else if character == '"' || character == '\'' {
            quote = Some(character);
        } else if character == '>' {
            return Some((&text[..index], &text[index + 1..]));
        }
    }
    None
}

/// Parses `name "value"` from inside `<!ENTITY ...>`, skipping `%` and external declarations.
fn parse_internal_entity(body: &str) -> Option<(String, String)> {
    let rest = body.trim_start_matches(is_space);
    if rest.starts_with('%') {
        return None;
    }
    let length = name_length(rest);
    if length == 0 {
        return None;
    }
    let name = &rest[..length];
    let after_name = &rest[length..];
    if !after_name.starts_with(is_space) {
        return None;
    }
    let value_part = after_name.trim_start_matches(is_space);
    let mark = value_part.chars().next().filter(|&mark| mark == '"' || mark == '\'')?;
    let (value, trailing) = value_part[1..].split_once(mark)?;
    if !trailing.trim_matches(is_space).is_empty() {
        return None;
    }
    Some((name.to_string(), value.to_string()))
}

fn doctype_header(header: &str, entities: Vec<(String, String)>) -> Result<Token, Fault> {
    let header = header.trim_matches(is_space);
    let length = name_length(header);
    if length == 0 {
        return Err(Fault::new(
            NAME_REQUIRED,
            "xmlParseDocTypeDecl : no DOCTYPE name !\n".into(),
        ));
    }
    let rest = header[length..].trim_start_matches(is_space);
    let quoted = |rest: &str| {
        let rest = rest.trim_start_matches(is_space);
        let mark = rest.chars().next().filter(|&mark| mark == '"' || mark == '\'')?;
        let (value, after) = rest[1..].split_once(mark)?;
        Some((value.to_string(), after.to_string()))
    };
    let (public_id, system_id) = if let Some(rest) = rest.strip_prefix("PUBLIC") {
        match quoted(rest) {
            Some((public_id, after)) => (Some(public_id), quoted(&after).map(|(value, _)| value)),
            None => (None, None),
        }
    } else {
        (
            None,
            rest.strip_prefix("SYSTEM").and_then(quoted).map(|(value, _)| value),
        )
    };
    Ok(Token::Doctype {
        name: header[..length].into(),
        public_id,
        system_id,
        entities,
    })
}

fn end_tag(text: &str, complete: bool) -> Cut {
    let unclosed = "expected '>'\n";
    let Some(end) = text.find('>') else {
        return unfinished(complete, GREATER_THAN_REQUIRED, unclosed);
    };
    let name = text[2..end].trim_end_matches(is_space);
    if name.is_empty() || name_length(name) != name.len() {
        return Err(Fault::new(GREATER_THAN_REQUIRED, unclosed.into()));
    }
    Ok(Some((Token::EndTag(name.into()), end + 1)))
}

fn start_tag(text: &str, complete: bool) -> Cut {
    let unclosed = || {
        let name = &text[1..1 + name_length(&text[1..])];
        Fault::new(
            GREATER_THAN_REQUIRED,
            format!("Couldn't find end of Start Tag {name}\n"),
        )
    };
    let mut quote = None;
    for (index, character) in text.char_indices().skip(1) {
        match (quote, character) {
            (Some(_), '<') => {
                return Err(Fault::new(
                    LESS_THAN_IN_ATTRIBUTE,
                    "Unescaped '<' not allowed in attributes values\n".into(),
                ))
            }
            (Some(mark), _) if character == mark => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(character),
            (None, '<') => return Err(unclosed()),
            (None, '>') => {
                let inner = &text[1..index];
                let (inner, empty) = match inner.strip_suffix('/') {
                    Some(inner) => (inner, true),
                    None => (inner, false),
                };
                let length = name_length(inner);
                let after = &inner[length..];
                if !after.is_empty() && !after.starts_with(is_space) {
                    return Err(unclosed());
                }
                let token = Token::StartTag {
                    name: inner[..length].into(),
                    attributes: attributes(after)?,
                    empty,
                };
                return Ok(Some((token, index + 1)));
            }
            _ => {}
        }
    }
    if complete {
        Err(unclosed())
    } else {
        Ok(None)
    }
}

/// The `name="value"` pairs of a tag, each after white space.
fn attributes(text: &str) -> Result<Vec<(String, String)>, Fault> {
    let mut pairs = Vec::new();
    let mut rest = text.trim_start_matches(is_space);
    while !rest.is_empty() {
        let length = name_length(rest);
        if length == 0 {
            return Err(Fault::new(NAME_REQUIRED, "error parsing attribute name\n".into()));
        }
        let name = &rest[..length];
        let Some(value) = rest[length..].trim_start_matches(is_space).strip_prefix('=') else {
            return Err(Fault::new(
                ATTRIBUTE_WITHOUT_VALUE,
                format!("Specification mandates value for attribute {name}\n"),
            ));
        };
        let value = value.trim_start_matches(is_space);
        let Some(mark) = value.chars().next().filter(|&mark| mark == '"' || mark == '\'') else {
            return Err(Fault::new(ATTRIBUTE_NOT_STARTED, "AttValue: \" or ' expected\n".into()));
        };
        let Some((value, after)) = value[1..].split_once(mark) else {
            return Err(Fault::new(ATTRIBUTE_NOT_FINISHED, "AttValue: ' expected\n".into()));
        };
        pairs.push((name.to_string(), value.to_string()));
        rest = after.trim_start_matches(is_space);
        if !rest.is_empty() && rest.len() == after.len() {
            return Err(Fault::new(SPACE_REQUIRED, "attributes construct error\n".into()));
        }
    }
    Ok(pairs)
}
